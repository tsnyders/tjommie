//! The Mac's GitHub Releases update check (plan 0.7.U1, owner decision Q4). The Mac app is ad-hoc signed and doesn't
//! install updates itself: it only notices a newer release that carries a `.dmg`, verifies that `.dmg` belongs to our
//! repository, and hands its download address to the browser from the settings screen. Nothing here reaches the network
//! in tests: `ReleaseHttp` is a trait, parsing and the ETag/rate-limit state machine are pure, and the real
//! `ReqwestReleaseHttp` is exercised only by the running app.

use std::time::Duration;

use futures_util::future::BoxFuture;
use semver::Version;
use serde::Deserialize;
use url::{Host, Url};

use super::http::build_client;

/// GitHub's answer to `releases/latest`. The `etag` is sent back as `If-None-Match` next time; a 304 means nothing
/// changed and doesn't count against the 60/hour unauthenticated limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseResponse {
    pub status: u16,
    pub etag: Option<String>,
    pub body: String,
}

/// The one request the release check makes, behind a trait so the state machine is tested with a fake and never needs
/// a server.
pub trait ReleaseHttp: Send + Sync {
    fn latest<'a>(
        &'a self,
        url: &'a Url,
        etag: Option<&'a str>,
    ) -> BoxFuture<'a, Result<ReleaseResponse, String>>;
}

/// GitHub asks every API caller for a descriptive `User-Agent`; this names the app and its version (plan 0.7.U1).
pub fn user_agent() -> String {
    format!("Tjommie/{}", env!("CARGO_PKG_VERSION"))
}

/// The GitHub REST media type for releases.
const ACCEPT: &str = "application/vnd.github+json";
/// A release's JSON is a few kB; anything near a megabyte is not one.
const MAX_RELEASE_BYTES: usize = 1024 * 1024;
/// A stalled request must not hold an update check up for ever.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const CHUNK_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_REDIRECTS: usize = 5;

/// The release API is asked only over HTTPS at api.github.com: no other host, no odd port, no credentials.
fn is_release_api(url: &Url) -> bool {
    matches!(url.host(), Some(Host::Domain(name)) if name.eq_ignore_ascii_case("api.github.com"))
        && url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none_or(|port| port == 443)
}

/// Resolves a redirect hop and requires the target to stay on GitHub's release API.
fn redirect_target(current: &Url, location: &str) -> Result<Url, String> {
    let next = current
        .join(location)
        .map_err(|_| "GitHub sent a bad redirect.".to_string())?;
    if !is_release_api(&next) {
        return Err("The release check may only ask GitHub's API.".into());
    }
    Ok(next)
}

/// The real client. It talks only to `api.github.com`, follows redirects only while they stay on `api.github.com`,
/// and caps the body. Built with the updater's shared TLS/client setup; the `User-Agent`, `Accept` and `If-None-Match`
/// are the headers GitHub requires (plan 0.7.U1).
pub struct ReqwestReleaseHttp {
    client: reqwest::Client,
}

impl ReqwestReleaseHttp {
    pub fn new() -> Result<ReqwestReleaseHttp, String> {
        Ok(ReqwestReleaseHttp {
            client: build_client(&user_agent())?,
        })
    }
}

impl ReleaseHttp for ReqwestReleaseHttp {
    fn latest<'a>(
        &'a self,
        url: &'a Url,
        etag: Option<&'a str>,
    ) -> BoxFuture<'a, Result<ReleaseResponse, String>> {
        Box::pin(async move {
            let mut current = url.clone();
            let etag = etag.map(String::from);
            for _ in 0..=MAX_REDIRECTS {
                if !is_release_api(&current) {
                    return Err("The release check may only ask GitHub's API.".into());
                }
                let mut request = self
                    .client
                    .get(current.clone())
                    .header(reqwest::header::ACCEPT, ACCEPT)
                    .timeout(REQUEST_TIMEOUT);
                if let Some(ref tag) = etag {
                    request = request.header(reqwest::header::IF_NONE_MATCH, tag);
                }
                let response = request
                    .send()
                    .await
                    .map_err(|_| "GitHub could not be reached for the update check.".to_string())?;
                let status = response.status().as_u16();
                // 304 (Not Modified) is not a redirect to follow; it is the answer we want.
                if (300..400).contains(&status) && status != 304 {
                    let location = response
                        .headers()
                        .get(reqwest::header::LOCATION)
                        .and_then(|value| value.to_str().ok())
                        .ok_or("GitHub sent a bad redirect.")?;
                    current = redirect_target(&current, location)?;
                    continue;
                }
                let tag = response
                    .headers()
                    .get(reqwest::header::ETAG)
                    .and_then(|value| value.to_str().ok())
                    .map(String::from);
                let mut body = Vec::new();
                let mut stream = response;
                while let Some(chunk) = tokio::time::timeout(CHUNK_TIMEOUT, stream.chunk())
                    .await
                    .map_err(|_| "GitHub stopped answering during the update check.".to_string())?
                    .map_err(|_| {
                        "GitHub dropped the connection during the update check.".to_string()
                    })?
                {
                    if body.len() + chunk.len() > MAX_RELEASE_BYTES {
                        return Err("GitHub's answer is too large.".into());
                    }
                    body.extend_from_slice(&chunk);
                }
                let body = String::from_utf8(body)
                    .map_err(|_| "GitHub's answer isn't text.".to_string())?;
                return Ok(ReleaseResponse {
                    status,
                    etag: tag,
                    body,
                });
            }
            Err("GitHub redirected too many times.".into())
        })
    }
}

#[derive(Deserialize)]
struct Asset {
    #[serde(default)]
    name: String,
    #[serde(default)]
    browser_download_url: String,
}

#[derive(Deserialize)]
struct Latest {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

/// Reads GitHub's `releases/latest` JSON and returns the version and `.dmg` address of a strictly newer release, or
/// `Ok(None)` when there is nothing to offer. A leading `v` on the tag is stripped and the version parsed with
/// `semver`. `.exe`, `.yml` and other assets are ignored; a draft, a prerelease, a same/older tag, or a release with no
/// `.dmg` is `Ok(None)`. A `.dmg` whose `browser_download_url` doesn't start with `download_prefix` or whose path does
/// not end in `.dmg` (case-insensitive) is refused with an error: it isn't our repository's `.dmg` download and must
/// never be opened (plan 0.7.U1, Q4).
pub fn parse_latest(
    body: &str,
    current: &Version,
    download_prefix: &str,
) -> Result<Option<(String, String)>, String> {
    let latest: Latest = serde_json::from_str(body)
        .map_err(|_| "GitHub's release answer couldn't be read.".to_string())?;
    if latest.draft || latest.prerelease {
        return Ok(None);
    }
    let tag = match latest
        .tag_name
        .strip_prefix('v')
        .or_else(|| latest.tag_name.strip_prefix('V'))
    {
        Some(stripped) => stripped,
        None => latest.tag_name.as_str(),
    };
    let version = Version::parse(tag)
        .map_err(|_| "The release's version isn't a version number.".to_string())?;
    if version <= *current {
        return Ok(None);
    }
    let Some(asset) = latest
        .assets
        .iter()
        .find(|asset| asset.name.to_ascii_lowercase().ends_with(".dmg"))
    else {
        return Ok(None);
    };
    // Checked as the browser will open it (`links::open_external` opens the parsed address): `..` and `%2e%2e` are
    // resolved first, so they can't climb out of this repository's downloads (Truthsayer finding 3).
    let foreign = || "The release's download isn't from this app's repository.".to_string();
    let url = Url::parse(&asset.browser_download_url).map_err(|_| foreign())?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || !url.as_str().starts_with(download_prefix)
        || !url.path().to_ascii_lowercase().ends_with(".dmg")
    {
        return Err(foreign());
    }
    Ok(Some((version.to_string(), url.into())))
}

/// Remembers the last `ETag` and the last parsed result across checks. A 304 (answered to `If-None-Match`) therefore
/// re-applies the remembered result without re-parsing, and 403/429 rate limits become a plain error. Never panics.
#[derive(Default)]
pub struct ReleaseChecker {
    etag: Option<String>,
    last: Option<(String, String)>,
}

impl ReleaseChecker {
    pub fn new() -> ReleaseChecker {
        ReleaseChecker::default()
    }

    /// The `ETag` to send as `If-None-Match`, if we have one.
    pub fn etag(&self) -> Option<&str> {
        self.etag.as_deref()
    }

    /// Turns one HTTP answer into the result to show, updating the remembered `ETag`/result.
    /// - 200: parse; store the new `ETag` and result.
    /// - 304: re-apply the remembered result (the prior state).
    /// - 403/429: a plain rate-limit error.
    /// - anything else: an error naming the status.
    pub fn process(
        &mut self,
        response: ReleaseResponse,
        current: &Version,
        download_prefix: &str,
    ) -> Result<Option<(String, String)>, String> {
        match response.status {
            200 => {
                let result = parse_latest(&response.body, current, download_prefix)?;
                self.etag = response.etag;
                self.last = result.clone();
                Ok(result)
            }
            304 => Ok(self.last.clone()),
            403 | 429 => Err("GitHub is limiting update checks; try again later.".into()),
            other => Err(format!("GitHub answered {other} to the update check.")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PREFIX: &str = "https://github.com/example/app/releases/download/";

    fn dmg(tag: &str) -> String {
        format!("{PREFIX}{tag}/Tjommie.dmg")
    }

    fn body(tag: &str, draft: bool, prerelease: bool, assets: &[(&str, &str)]) -> String {
        let list: Vec<serde_json::Value> = assets
            .iter()
            .map(|(name, url)| serde_json::json!({ "name": name, "browser_download_url": url }))
            .collect();
        serde_json::json!({
            "tag_name": tag,
            "draft": draft,
            "prerelease": prerelease,
            "assets": list,
        })
        .to_string()
    }

    fn version() -> Version {
        Version::new(0, 7, 0)
    }

    #[test]
    fn a_newer_tag_with_a_dmg_is_parsed_and_other_assets_ignored() {
        let url = dmg("v0.7.1");
        let text = body(
            "v0.7.1",
            false,
            false,
            &[
                ("Tjommie-Setup.exe", &format!("{PREFIX}v0.7.1/Setup.exe")),
                ("Tjommie.dmg", &url),
                ("latest.yml", &format!("{PREFIX}v0.7.1/latest.yml")),
            ],
        );
        assert_eq!(
            parse_latest(&text, &version(), PREFIX),
            Ok(Some(("0.7.1".to_string(), url)))
        );
        // A tag without a leading `v` works too.
        let bare = body("0.7.2", false, false, &[("Tjommie.dmg", &dmg("0.7.2"))]);
        assert!(matches!(
            parse_latest(&bare, &version(), PREFIX),
            Ok(Some(_))
        ));
    }

    #[test]
    fn same_older_draft_and_prerelease_are_none() {
        for (tag, draft, prerelease) in [
            ("v0.7.0", false, false),
            ("v0.6.9", false, false),
            ("v0.7.1", true, false),
            ("v0.7.1", false, true),
        ] {
            let url = dmg(tag);
            let text = body(tag, draft, prerelease, &[("Tjommie.dmg", &url)]);
            assert_eq!(
                parse_latest(&text, &version(), PREFIX),
                Ok(None),
                "{tag} draft={draft} prerelease={prerelease}"
            );
        }
    }

    #[test]
    fn a_newer_tag_with_no_dmg_is_none() {
        let text = body(
            "v0.7.1",
            false,
            false,
            &[("Setup.exe", &format!("{PREFIX}v0.7.1/Setup.exe"))],
        );
        assert_eq!(parse_latest(&text, &version(), PREFIX), Ok(None));
        let empty = body("v0.7.1", false, false, &[]);
        assert_eq!(parse_latest(&empty, &version(), PREFIX), Ok(None));
    }

    #[test]
    fn a_foreign_download_url_is_refused() {
        let text = body(
            "v0.7.1",
            false,
            false,
            &[("Tjommie.dmg", "https://evil.example/Tjommie.dmg")],
        );
        assert!(parse_latest(&text, &version(), PREFIX).is_err());
    }

    /// Truthsayer finding 3: the address is checked as the browser will open it, so `..` can't climb out of this
    /// repository's downloads, and neither can a user name, a port, or plain http.
    #[test]
    fn a_download_url_that_climbs_out_of_the_repository_is_refused() {
        for url in [
            format!("{PREFIX}../../../other/repo/releases/download/v0.7.1/Tjommie.dmg"),
            format!("{PREFIX}%2e%2e/%2e%2e/%2e%2e/other/repo/releases/download/v0.7.1/Tjommie.dmg"),
            PREFIX.replacen("https://", "https://someone@", 1) + "v0.7.1/Tjommie.dmg",
            PREFIX.replacen("github.com", "github.com:8443", 1) + "v0.7.1/Tjommie.dmg",
            PREFIX.replacen("https://", "http://", 1) + "v0.7.1/Tjommie.dmg",
        ] {
            let text = body("v0.7.1", false, false, &[("Tjommie.dmg", &url)]);
            assert!(parse_latest(&text, &version(), PREFIX).is_err(), "{url}");
        }
        let good = body("v0.7.1", false, false, &[("Tjommie.dmg", &dmg("v0.7.1"))]);
        assert_eq!(
            parse_latest(&good, &version(), PREFIX),
            Ok(Some(("0.7.1".into(), dmg("v0.7.1"))))
        );
    }

    #[test]
    fn malformed_json_or_a_bad_tag_is_an_error() {
        assert!(parse_latest("not json", &version(), PREFIX).is_err());
        let bad_tag = body("nightly", false, false, &[("Tjommie.dmg", &dmg("nightly"))]);
        assert!(parse_latest(&bad_tag, &version(), PREFIX).is_err());
    }

    #[test]
    fn the_checker_remembers_the_etag_and_re_applies_on_304() {
        let url = dmg("v0.7.1");
        let text = body("v0.7.1", false, false, &[("Tjommie.dmg", &url)]);
        let mut checker = ReleaseChecker::new();
        assert_eq!(checker.etag(), None);
        let first = checker
            .process(
                ReleaseResponse {
                    status: 200,
                    etag: Some("etag-1".into()),
                    body: text,
                },
                &version(),
                PREFIX,
            )
            .unwrap();
        assert_eq!(first, Some(("0.7.1".into(), url.clone())));
        assert_eq!(checker.etag(), Some("etag-1"));
        // A 304 re-applies the remembered result: the prior state is kept.
        let second = checker
            .process(
                ReleaseResponse {
                    status: 304,
                    etag: Some("etag-1".into()),
                    body: String::new(),
                },
                &version(),
                PREFIX,
            )
            .unwrap();
        assert_eq!(second, first);
        // A 304 before any 200 is simply "no update".
        assert_eq!(
            ReleaseChecker::new()
                .process(
                    ReleaseResponse {
                        status: 304,
                        etag: None,
                        body: String::new(),
                    },
                    &version(),
                    PREFIX,
                )
                .unwrap(),
            None
        );
    }

    #[test]
    fn rate_limits_and_other_statuses_are_errors() {
        for status in [403u16, 429] {
            let mut checker = ReleaseChecker::new();
            let err = checker
                .process(
                    ReleaseResponse {
                        status,
                        etag: None,
                        body: String::new(),
                    },
                    &version(),
                    PREFIX,
                )
                .unwrap_err();
            assert_eq!(err, "GitHub is limiting update checks; try again later.");
        }
        let err = ReleaseChecker::new()
            .process(
                ReleaseResponse {
                    status: 500,
                    etag: None,
                    body: String::new(),
                },
                &version(),
                PREFIX,
            )
            .unwrap_err();
        assert!(err.contains("500"), "{err}");
    }

    #[test]
    fn the_api_is_github_only() {
        assert!(is_release_api(
            &Url::parse("https://api.github.com/repos/a/b/releases/latest").unwrap()
        ));
        for bad in [
            "http://api.github.com/repos/a/b",
            "https://github.com/repos/a/b",
            "https://api.github.com:8443/repos/a/b",
            "https://user:pw@api.github.com/repos/a/b",
            "https://evil.example/repos/a/b",
        ] {
            assert!(
                !is_release_api(&Url::parse(bad).unwrap()),
                "{bad} must not be the API"
            );
        }
    }

    #[test]
    fn a_redirect_to_another_github_host_is_refused() {
        let base = Url::parse("https://api.github.com/repos/a/b/releases/latest").unwrap();
        assert_eq!(
            redirect_target(&base, "/repositories/1/releases/latest"),
            Ok(Url::parse("https://api.github.com/repositories/1/releases/latest").unwrap())
        );
        assert_eq!(
            redirect_target(&base, "https://api.github.com/repos/a/b/releases/1"),
            Ok(Url::parse("https://api.github.com/repos/a/b/releases/1").unwrap())
        );
        for other_host in [
            "https://github.com/a/b",
            "//github.com/a/b",
            "https://gist.github.com/a/b",
            "https://uploads.github.com/a/b",
            "https://sub.api.github.com/a/b",
            "https://api.github.com:8443/a/b",
            "http://api.github.com/a/b",
            "https://user:pw{AT}api.github.com/a/b",
            "https://api.github.com.evil.example/a/b",
        ] {
            let location = other_host.replace("{AT}", "@");
            assert!(
                redirect_target(&base, &location).is_err(),
                "{location} must not be followed"
            );
        }
    }

    #[test]
    fn a_download_url_must_end_in_dmg_case_insensitively() {
        for bad in [
            format!("{PREFIX}v0.7.1/Tjommie-Setup.exe"),
            format!("{PREFIX}v0.7.1/Tjommie.dmg.exe"),
            format!("{PREFIX}v0.7.1/Tjommie.exe?file=Tjommie.dmg"),
            format!("{PREFIX}v0.7.1/Tjommie.exe#Tjommie.dmg"),
            format!("{PREFIX}v0.7.1/Tjommie.dmg/"),
        ] {
            let text = body("v0.7.1", false, false, &[("Tjommie.dmg", &bad)]);
            assert!(parse_latest(&text, &version(), PREFIX).is_err(), "{bad}");
        }
        let upper = format!("{PREFIX}v0.7.1/Tjommie.DMG");
        let ok = body("v0.7.1", false, false, &[("Tjommie.dmg", &upper)]);
        assert_eq!(
            parse_latest(&ok, &version(), PREFIX),
            Ok(Some(("0.7.1".into(), upper)))
        );
    }
}
