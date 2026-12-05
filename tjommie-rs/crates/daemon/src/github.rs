//! GitHub accounts for projects (the owner's 0.7.x experiment): sign in with GitHub's own CLI (`gh`), list an account's
//! repositories, and clone one into `~/Tjommie Projects/<owner>/<repo>`, which then becomes a project repository.
//!
//! Each login keeps its own `gh` folder, `<data root>/github/<login>` (`GH_CONFIG_DIR`), and its token in that folder
//! (`--insecure-storage`, in the owner-only data root): `gh`'s keyring has one entry per host and user, so a login saved
//! there would replace the one the owner's own terminal `gh` uses, and be read by any `gh` without a login of its own. The logins only list and clone: nothing
//! here passes a login to an agent, and a clone gets no credential helper of its own. That is not isolation: an agent
//! that runs as the same user (as on a Mac) could reach what that user can, as it could the user's own `gh` login.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use protocol::ErrorCode;
use protocol::github::{
    GithubAccount, GithubRepo, GithubSignIn, GithubSignInState, GithubSignInStatus,
};
use regex::Regex;
use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, BufReader};

use crate::cli::{Env, cli_env, process_env};
use crate::server::RpcError;

const DEVICE_URL: &str = "https://github.com/login/device";
/// How long `gh` gets to print its one-time code, and the owner to approve it.
const CODE_WAIT: Duration = Duration::from_secs(20);
const SIGN_IN_WAIT: Duration = Duration::from_secs(15 * 60);
const LIST_WAIT: Duration = Duration::from_secs(60);
const CLONE_WAIT: Duration = Duration::from_secs(20 * 60);
const MAX_REPOS: usize = 1000;
const MAX_DESCRIPTION: usize = 400;
/// Sign-ins waiting for the owner at once; more is refused rather than kept.
const MAX_WAITING: usize = 10;

static CODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b([A-Z0-9]{4}-[A-Z0-9]{4})\b").unwrap());
static LOGIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9-]{0,38}$").unwrap());
static REPO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Za-z0-9_.-]{1,100})/([A-Za-z0-9_.-]{1,100})$").unwrap());

#[derive(Clone)]
enum Attempt {
    Pending,
    Done(String),
    Failed(String),
}

pub struct GitHub {
    /// `<data root>/github`: one folder per login, and `.pending/<id>` while a sign-in waits.
    root: PathBuf,
    /// `~/Tjommie Projects`: clones, as `<owner>/<repo>`.
    clones: PathBuf,
    attempts: Mutex<HashMap<String, Attempt>>,
    /// GitHub's CLI: `gh` on PATH, a stand-in in tests.
    program: PathBuf,
}

fn failed(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::BadState, message.into())
}

fn bad_params(message: impl Into<String>) -> RpcError {
    RpcError::new(ErrorCode::BadParams, message.into())
}

/// `gh`'s one-time code in a line it printed, if the line has one.
pub fn device_code(line: &str) -> Option<String> {
    CODE.captures(line).map(|found| found[1].to_owned())
}

/// `owner/name`, checked: GitHub's own characters, never `.` or `..`, so it can only name a folder under the clones.
pub fn repo_parts(repo: &str) -> Option<(&str, &str)> {
    let found = REPO.captures(repo)?;
    let (owner, name) = (found.get(1)?.as_str(), found.get(2)?.as_str());
    let plain = |part: &str| part != "." && part != "..";
    (plain(owner) && plain(name)).then_some((owner, name))
}

/// Whether a remote URL is `owner/name` on GitHub, over HTTPS or SSH, with or without `.git`. GitHub ignores case.
pub fn same_github_repo(url: &str, owner: &str, name: &str) -> bool {
    let url = url.trim().to_lowercase();
    let url = url.strip_suffix(".git").unwrap_or(&url);
    let wanted = format!("{owner}/{name}").to_lowercase();
    [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
    ]
    .iter()
    .any(|start| url.strip_prefix(start) == Some(wanted.as_str()))
}

pub fn valid_login(login: &str) -> bool {
    LOGIN.is_match(login)
}

#[derive(Deserialize)]
struct Listed {
    full_name: String,
    private: bool,
    description: Option<String>,
    updated_at: Option<String>,
}

/// `gh api --jq` output, one repository per line. Lines that aren't a repository with a valid name are skipped.
pub fn parse_repos(output: &str) -> Vec<GithubRepo> {
    output
        .lines()
        .filter_map(|line| serde_json::from_str::<Listed>(line).ok())
        .filter(|listed| repo_parts(&listed.full_name).is_some())
        .take(MAX_REPOS)
        .map(|listed| GithubRepo {
            full_name: listed.full_name,
            private: listed.private,
            description: listed
                .description
                .map(|text| text.chars().take(MAX_DESCRIPTION).collect()),
            updated_at: listed
                .updated_at
                .unwrap_or_default()
                .chars()
                .take(40)
                .collect(),
        })
        .collect()
}

/// The first line `gh` printed that says something, without any address or code in it, for the owner to read.
fn first_words(stderr: &str) -> String {
    let line = stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("GitHub's CLI stopped without saying why.");
    let line = CODE.replace_all(line, "the code");
    line.chars().take(300).collect()
}

fn private_folder(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

impl GitHub {
    /// `data_root` holds the logins; `home` (the user's home folder) holds the clones.
    pub fn new(data_root: &Path, home: &Path) -> Arc<Self> {
        Arc::new(GitHub {
            root: data_root.join("github"),
            clones: home.join("Tjommie Projects"),
            attempts: Mutex::default(),
            program: PathBuf::from("gh"),
        })
    }

    fn attempts(&self) -> std::sync::MutexGuard<'_, HashMap<String, Attempt>> {
        self.attempts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What `gh` runs with: this login's own folder, no prompts, no browser of its own (the daemon opens the page), and
    /// none of the daemon's secrets (`cli_env` drops `GH_TOKEN` and the like, which would override the folder's login).
    fn env(&self, folder: &Path) -> Env {
        let mut extra = Env::new();
        for (key, value) in [
            ("GH_CONFIG_DIR", folder.to_string_lossy().into_owned()),
            ("GH_PROMPT_DISABLED", "1".to_owned()),
            ("GH_NO_UPDATE_NOTIFIER", "1".to_owned()),
            ("GH_SPINNER_DISABLED", "1".to_owned()),
            ("BROWSER", "true".to_owned()),
            ("NO_COLOR", "1".to_owned()),
        ] {
            extra.insert(key.to_owned(), value);
        }
        let mut base = process_env();
        base.retain(|key, _| !matches!(key.to_ascii_uppercase().as_str(), "GH_HOST" | "GH_REPO"));
        cli_env(&extra, &base)
    }

    fn gh(&self, folder: &Path) -> tokio::process::Command {
        let mut command = crate::spawn::command(&self.program);
        command
            .env_clear()
            .envs(self.env(folder))
            .stdin(Stdio::null());
        let mut command = tokio::process::Command::from(std::process::Command::from(command));
        command.kill_on_drop(true);
        command
    }

    fn login_folder(&self, login: &str) -> Result<PathBuf, RpcError> {
        let folder = self.root.join(login);
        if valid_login(login) && folder.join("hosts.yml").is_file() {
            Ok(folder)
        } else {
            Err(bad_params("That GitHub account isn't signed in here."))
        }
    }

    /// The signed-in logins, by name.
    pub fn accounts(&self) -> Vec<GithubAccount> {
        let mut logins: Vec<String> = std::fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| valid_login(name) && self.root.join(name).join("hosts.yml").is_file())
            .collect();
        logins.sort_by_key(|login| login.to_lowercase());
        logins.truncate(100);
        logins
            .into_iter()
            .map(|login| GithubAccount { login })
            .collect()
    }

    /// Starts a sign-in: `gh auth login --web` in a folder of its own, which prints a one-time code. The code is
    /// returned, the device page opens in the browser, and the sign-in finishes in the background.
    pub async fn sign_in(self: &Arc<Self>) -> Result<GithubSignIn, RpcError> {
        let waiting = self
            .attempts()
            .values()
            .filter(|attempt| matches!(attempt, Attempt::Pending))
            .count();
        if waiting >= MAX_WAITING {
            return Err(failed(
                "Too many GitHub sign-ins are waiting. Finish or wait for one first.",
            ));
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        // No login starts with a dot, so a waiting sign-in never looks like one (the root is the owner's alone).
        let folder = self.root.join(".pending").join(&id);
        private_folder(&self.root)
            .and_then(|()| private_folder(&folder))
            .map_err(|error| {
                failed(format!(
                    "Tjommie couldn't make a folder for the GitHub login: {error}"
                ))
            })?;
        let mut child = self
            .gh(&folder)
            .args(["auth", "login", "--hostname", "github.com", "--git-protocol", "https", "--web"])
            .args(["--skip-ssh-key", "--insecure-storage"])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| {
                let _ = std::fs::remove_dir_all(&folder);
                failed("GitHub's CLI isn't installed. Install it with `brew install gh`, then try again.")
            })?;
        let Some(stderr) = child.stderr.take() else {
            return Err(failed("GitHub's CLI didn't start properly."));
        };
        let mut lines = BufReader::new(stderr).lines();
        let mut said = String::new();
        let code = tokio::time::timeout(CODE_WAIT, async {
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(code) = device_code(&line) {
                    return Some(code);
                }
                said.push_str(&line);
                said.push('\n');
            }
            None
        })
        .await
        .ok()
        .flatten();
        let Some(code) = code else {
            let _ = child.kill().await;
            let _ = std::fs::remove_dir_all(&folder);
            return Err(failed(format!(
                "GitHub's sign-in didn't start: {}",
                first_words(&said)
            )));
        };
        self.attempts().insert(id.clone(), Attempt::Pending);
        let _ = crate::cli::open_url(DEVICE_URL);
        let github = Arc::clone(self);
        let attempt = id.clone();
        tokio::spawn(async move {
            // Keep reading, so a full pipe never stops gh, and keep what it says for a failure.
            let reading = tokio::spawn(async move {
                let mut rest = String::new();
                while let Ok(Some(line)) = lines.next_line().await {
                    rest.push_str(&line);
                    rest.push('\n');
                }
                rest
            });
            let outcome = match tokio::time::timeout(SIGN_IN_WAIT, child.wait()).await {
                Ok(Ok(status)) if status.success() => github.finish(&folder).await,
                Ok(_) => Err(first_words(&reading.await.unwrap_or_default())),
                Err(_) => {
                    let _ = child.kill().await;
                    Err("The sign-in took too long. Start it again.".to_owned())
                }
            };
            if outcome.is_err() {
                let _ = std::fs::remove_dir_all(&folder);
            }
            github.attempts().insert(
                attempt,
                match outcome {
                    Ok(login) => Attempt::Done(login),
                    Err(message) => Attempt::Failed(message),
                },
            );
        });
        Ok(GithubSignIn {
            id,
            code,
            url: DEVICE_URL.to_owned(),
        })
    }

    /// After `gh auth login` succeeded: asks GitHub who signed in, and keeps the folder under that login's name (a
    /// login signed in again replaces its old folder).
    async fn finish(&self, folder: &Path) -> Result<String, String> {
        let output = tokio::time::timeout(
            LIST_WAIT,
            self.gh(folder)
                .args(["api", "user", "--jq", ".login"])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output(),
        )
        .await
        .map_err(|_| "GitHub didn't say who signed in.".to_owned())?
        .map_err(|_| "GitHub's CLI stopped.".to_owned())?;
        let login = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !output.status.success() || !valid_login(&login) {
            return Err(first_words(&String::from_utf8_lossy(&output.stderr)));
        }
        let kept = self.root.join(&login);
        if kept.exists() {
            std::fs::remove_dir_all(&kept).map_err(|error| error.to_string())?;
        }
        std::fs::rename(folder, &kept).map_err(|error| error.to_string())?;
        Ok(login)
    }

    pub fn status(&self, id: &str) -> Result<GithubSignInStatus, RpcError> {
        // A finished sign-in is said once and forgotten, so they never pile up.
        let attempt = {
            let mut attempts = self.attempts();
            let attempt = attempts
                .get(id)
                .cloned()
                .ok_or_else(|| RpcError::new(ErrorCode::NotFound, "No such GitHub sign-in."))?;
            if !matches!(attempt, Attempt::Pending) {
                attempts.remove(id);
            }
            attempt
        };
        Ok(match attempt {
            Attempt::Pending => GithubSignInStatus {
                state: GithubSignInState::Pending,
                login: None,
                message: None,
            },
            Attempt::Done(login) => GithubSignInStatus {
                state: GithubSignInState::Done,
                login: Some(login),
                message: None,
            },
            Attempt::Failed(message) => GithubSignInStatus {
                state: GithubSignInState::Failed,
                login: None,
                message: Some(message),
            },
        })
    }

    /// The account's repositories, most recently updated first: its own, its collaborations and its organizations'.
    pub async fn repos(&self, login: &str) -> Result<Vec<GithubRepo>, RpcError> {
        let folder = self.login_folder(login)?;
        let output = tokio::time::timeout(
            LIST_WAIT,
            self.gh(&folder)
                .args([
                    "api",
                    "--paginate",
                    "user/repos?per_page=100&sort=updated&affiliation=owner,collaborator,organization_member",
                    "--jq",
                    ".[] | {full_name, private, description, updated_at}",
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .output(),
        )
        .await
        .map_err(|_| failed("GitHub took too long to list the repositories."))?
        .map_err(|_| failed("GitHub's CLI isn't installed."))?;
        if !output.status.success() {
            return Err(failed(format!(
                "GitHub didn't list the repositories: {}",
                first_words(&String::from_utf8_lossy(&output.stderr))
            )));
        }
        Ok(parse_repos(&String::from_utf8_lossy(&output.stdout)))
    }

    /// Clones `repo` (`owner/name`) with `login`'s access into `~/Tjommie Projects/<owner>/<name>`. A clone of the same
    /// repository already there is used as it is; any other folder in the way is left alone and refused.
    pub async fn clone_repo(&self, login: &str, repo: &str) -> Result<PathBuf, RpcError> {
        let folder = self.login_folder(login)?;
        let (owner, name) =
            repo_parts(repo).ok_or_else(|| bad_params("That isn't a GitHub repository name."))?;
        let target = self.clones.join(owner).join(name);
        if target.exists() {
            return if self.same_repository(&target, owner, name).await {
                Ok(target)
            } else {
                Err(failed(format!(
                    "There's already a different folder at {}. Move it, then clone again.",
                    target.display()
                )))
            };
        }
        // The clone goes into a folder only this call made, then moves into place: a failure deletes only that folder,
        // never one something else put at the target meanwhile.
        let staging = self
            .clones
            .join(owner)
            .join(format!(".tjommie-clone-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(self.clones.join(owner))
            .and_then(|()| std::fs::create_dir(&staging))
            .map_err(|error| {
                failed(format!(
                    "Tjommie couldn't make {}: {error}",
                    self.clones.display()
                ))
            })?;
        let cloned = tokio::time::timeout(
            CLONE_WAIT,
            self.gh(&folder)
                .arg("repo")
                .arg("clone")
                .arg(format!("{owner}/{name}"))
                .arg(&staging)
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .output(),
        )
        .await;
        let outcome = match cloned {
            Ok(Ok(output)) if output.status.success() => std::fs::rename(&staging, &target)
                .map_err(|_| {
                    failed(format!(
                        "There's already a folder at {}. Move it, then clone again.",
                        target.display()
                    ))
                }),
            Ok(Ok(output)) => Err(failed(format!(
                "GitHub didn't clone {owner}/{name}: {}",
                first_words(&String::from_utf8_lossy(&output.stderr))
            ))),
            Ok(Err(_)) => Err(failed("GitHub's CLI isn't installed.")),
            Err(_) => Err(failed(format!("Cloning {owner}/{name} took too long."))),
        };
        if outcome.is_err() {
            let _ = std::fs::remove_dir_all(&staging);
        }
        outcome.map(|()| target)
    }

    /// Whether `target` is a clone of `owner/name` from GitHub (its `origin`).
    async fn same_repository(&self, target: &Path, owner: &str, name: &str) -> bool {
        let mut command = crate::spawn::command("git");
        command
            .args(["remote", "get-url", "origin"])
            .current_dir(target)
            .env_clear()
            .envs(cli_env(&Env::new(), &process_env()))
            .stdin(Stdio::null());
        let output = tokio::process::Command::from(std::process::Command::from(command))
            .output()
            .await;
        let Ok(output) = output else { return false };
        output.status.success()
            && same_github_repo(&String::from_utf8_lossy(&output.stdout), owner, name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_gh_s_one_time_code_and_nothing_else() {
        assert_eq!(
            device_code("! One-time code (AB12-CD34) copied to clipboard"),
            Some("AB12-CD34".to_owned())
        );
        assert_eq!(
            device_code("Open this URL to continue in your web browser"),
            None
        );
        assert_eq!(
            first_words("\n  error: AB12-CD34 expired\n"),
            "error: the code expired"
        );
        assert!(same_github_repo(
            "https://github.com/Me/App.git\n",
            "me",
            "app"
        ));
        assert!(same_github_repo("git@github.com:me/app", "me", "app"));
        assert!(!same_github_repo(
            "https://github.com/me/app-other",
            "me",
            "app"
        ));
        assert!(!same_github_repo(
            "https://evil.example/github.com/me/app",
            "me",
            "app"
        ));
    }

    #[test]
    fn a_repository_name_can_only_name_a_folder_under_the_clones() {
        assert_eq!(
            repo_parts("octo-org/hello.world"),
            Some(("octo-org", "hello.world"))
        );
        assert_eq!(repo_parts("me/.github"), Some(("me", ".github")));
        for bad in [
            "../x", "me/..", "me/.", "me", "me/x/y", "me/x y", "/x", "me/", "me\\x",
        ] {
            assert_eq!(repo_parts(bad), None, "{bad}");
        }
        assert!(valid_login("octo-cat"));
        assert!(!valid_login("-octo") && !valid_login("../x") && !valid_login("pending-1/2"));
    }

    #[test]
    fn lists_repositories_from_gh_s_lines_and_skips_anything_else() {
        let output = format!(
            "{}\nnot json\n{}\n{}\n",
            r#"{"full_name":"me/app","private":true,"description":null,"updated_at":"2026-12-01T10:00:00Z"}"#,
            r#"{"full_name":"../evil","private":false,"description":"x","updated_at":"x"}"#,
            serde_json::json!({ "full_name": "me/long", "private": false, "description": "d".repeat(900), "updated_at": null })
        );
        let repos = parse_repos(&output);
        assert_eq!(repos.len(), 2);
        assert_eq!(repos[0].full_name, "me/app");
        assert!(repos[0].private && repos[0].description.is_none());
        assert_eq!(
            repos[1].description.as_ref().map(String::len),
            Some(MAX_DESCRIPTION)
        );
        assert_eq!(repos[1].updated_at, "");
    }

    /// A stand-in for `gh repo clone <repo> <folder>`: runs `script` with the folder as $4.
    #[cfg(unix)]
    fn with_fake_gh(script: &str) -> (tempfile::TempDir, tempfile::TempDir, GitHub) {
        use std::os::unix::fs::PermissionsExt as _;
        let (data, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let login = data.path().join("github").join("sam");
        std::fs::create_dir_all(&login).unwrap();
        std::fs::write(login.join("hosts.yml"), "github.com: {}\n").unwrap();
        let program = data.path().join("fake-gh");
        std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let github = GitHub {
            root: data.path().join("github"),
            clones: home.path().join("Tjommie Projects"),
            attempts: Mutex::default(),
            program,
        };
        (data, home, github)
    }

    /// The security review's case: a failed clone deletes only its own folder, never one that appeared at the target
    /// meanwhile; a good clone moves into place and leaves nothing behind.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_clone_only_ever_deletes_its_own_folder() {
        let (_data, home, github) = with_fake_gh(
            r#"target="$(dirname "$4")/app"; mkdir -p "$target"; echo mine > "$target/keep.txt"; echo partial > "$4/x"; echo "fatal: no" >&2; exit 1"#,
        );
        let target = home.path().join("Tjommie Projects/sam/app");
        assert!(github.clone_repo("sam", "sam/app").await.is_err());
        assert_eq!(
            std::fs::read_to_string(target.join("keep.txt")).unwrap(),
            "mine\n"
        );
        let left: Vec<_> = std::fs::read_dir(target.parent().unwrap())
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(left.len(), 1, "only the folder that was already there");

        let (_data, home, github) = with_fake_gh(r#"echo cloned > "$4/README"; exit 0"#);
        let cloned = github.clone_repo("sam", "sam/app").await.unwrap();
        assert_eq!(cloned, home.path().join("Tjommie Projects/sam/app"));
        assert_eq!(
            std::fs::read_to_string(cloned.join("README")).unwrap(),
            "cloned\n"
        );
        let left: Vec<_> = std::fs::read_dir(cloned.parent().unwrap())
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(left.len(), 1, "no staging folder left");
    }

    #[test]
    fn lists_only_signed_in_logins_and_never_a_waiting_sign_in() {
        let data = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let github = GitHub::new(data.path(), home.path());
        for (folder, signed_in) in [
            ("zed", true),
            ("Amy", true),
            (".pending/abc", true),
            ("bob", false),
        ] {
            let path = data.path().join("github").join(folder);
            std::fs::create_dir_all(&path).unwrap();
            if signed_in {
                std::fs::write(path.join("hosts.yml"), "github.com: {}\n").unwrap();
            }
        }
        let logins: Vec<String> = github
            .accounts()
            .into_iter()
            .map(|account| account.login)
            .collect();
        assert_eq!(logins, ["Amy", "zed"]);
        assert!(github.login_folder("bob").is_err());
        assert!(github.login_folder("../x").is_err());
    }
}
