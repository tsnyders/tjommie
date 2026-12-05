//! Project setup (agent-led projects, stage 1): a project's extra repositories with their own refs and checks, the
//! accounts its agents may use, the setup-steps flag, and a task's repository, all beside the strict project object.

mod common;
mod project_support;

use std::fs;

use daemon::project_setup::{get, overlay, set, set_task_repository, task_repository};
use daemon::tasks::TasksOptions;
use project_support::{Fixture, fixture};
use protocol::ErrorCode;
use protocol::project_setup::{ProjectRepositorySettings, ProjectSetupInput};
use protocol::projects::ProjectCheck;

/// A second git repository beside the fixture's, on branch `trunk`, registered with the projects.
fn backend(f: &Fixture, name: &str) -> String {
    let path = f.root.0.join(name);
    fs::create_dir(&path).unwrap();
    f.git(&path, &["init", "-b", "trunk"]);
    f.git(&path, &["config", "commit.gpgsign", "false"]);
    fs::write(path.join("api.txt"), "API0\n").unwrap();
    f.git(&path, &["add", "."]);
    f.git(&path, &["commit", "-m", "Synthetic backend"]);
    let db = f.db.lock().unwrap();
    f.projects.register(&db, path.to_str().unwrap()).unwrap().id
}

fn check(id: &str) -> ProjectCheck {
    ProjectCheck {
        id: id.into(),
        label: "Backend tests".into(),
        command: "/bin/sh".into(),
        args: vec!["-c".into(), "true".into()],
        timeout_ms: 20_000,
    }
}

fn on_trunk(repository_id: &str, checks: Vec<ProjectCheck>) -> ProjectRepositorySettings {
    ProjectRepositorySettings {
        repository_id: repository_id.into(),
        base_ref: "refs/heads/trunk".into(),
        target_ref: "refs/heads/trunk".into(),
        checks,
    }
}

fn input(
    f: &Fixture,
    repositories: Vec<ProjectRepositorySettings>,
    account_ids: &[&str],
) -> ProjectSetupInput {
    ProjectSetupInput {
        project_id: f.project.id.clone(),
        repositories,
        account_ids: account_ids.iter().map(|id| (*id).to_owned()).collect(),
        lead_may_create: false,
    }
}

#[tokio::test]
async fn reads_an_empty_setup_for_an_old_project() {
    let f = fixture(TasksOptions::default());
    let setup = get(&f.db.lock().unwrap(), &f.project).unwrap();
    assert_eq!(setup.project_id, f.project.id);
    assert!(setup.repositories.is_empty());
    assert!(setup.account_ids.is_empty());
    assert!(!setup.lead_required && !setup.lead_may_create);
}

#[tokio::test]
async fn saves_extra_repositories_in_order_with_their_own_refs_and_checks() {
    let f = fixture(TasksOptions::default());
    let (api, web) = (backend(&f, "api"), backend(&f, "web"));
    let db = f.db.lock().unwrap();
    let mut wanted = input(
        &f,
        vec![
            on_trunk(&web, vec![]),
            on_trunk(&api, vec![check("api-tests")]),
        ],
        &["claude-main"],
    );
    wanted.lead_may_create = true;
    let saved = set(&db, &f.projects, &f.project, &wanted).unwrap();
    assert_eq!(saved.repositories, wanted.repositories);
    assert_eq!(saved.account_ids, ["claude-main"]);
    assert!(saved.lead_may_create && !saved.lead_required);
    assert_eq!(get(&db, &f.project).unwrap(), saved);
}

#[tokio::test]
async fn refuses_bad_repositories() {
    let f = fixture(TasksOptions::default());
    let api = backend(&f, "api");
    let extras: Vec<String> = (0..9)
        .map(|index| backend(&f, &format!("extra{index}")))
        .collect();
    let db = f.db.lock().unwrap();
    let main = f.project.input.repository_id.clone();
    let mut bad_ref = on_trunk(&api, vec![]);
    bad_ref.base_ref = "refs/heads/missing".into();
    let cases = [
        vec![on_trunk(&main, vec![])],
        vec![on_trunk(&api, vec![]), on_trunk(&api, vec![])],
        vec![on_trunk("no-such-repository", vec![])],
        std::iter::once(&api)
            .chain(&extras)
            .map(|id| on_trunk(id, vec![]))
            .collect(),
        vec![bad_ref],
        vec![on_trunk(&api, vec![check("same"), check("same")])],
    ];
    for repositories in cases {
        let count = repositories.len();
        let refused = set(&db, &f.projects, &f.project, &input(&f, repositories, &[])).unwrap_err();
        assert_eq!(
            refused.code,
            ErrorCode::BadParams,
            "{count}: {}",
            refused.message
        );
        assert!(
            get(&db, &f.project).unwrap().repositories.is_empty(),
            "nothing saved"
        );
    }
}

/// Review focus 2: an extra repository a task works in can't be dropped.
#[tokio::test]
async fn refuses_to_drop_a_repository_a_task_uses() {
    let f = fixture(TasksOptions::default());
    let api = backend(&f, "api");
    let task = f.new_task(0);
    let db = f.db.lock().unwrap();
    set(
        &db,
        &f.projects,
        &f.project,
        &input(&f, vec![on_trunk(&api, vec![])], &[]),
    )
    .unwrap();
    set_task_repository(&db, &f.project, &task, Some(&api)).unwrap();
    let refused = set(&db, &f.projects, &f.project, &input(&f, vec![], &[])).unwrap_err();
    assert_eq!(refused.code, ErrorCode::BadParams);
    assert_eq!(
        refused.message,
        "A task still works in api. Move or delete the task first."
    );
    assert_eq!(get(&db, &f.project).unwrap().repositories.len(), 1);
}

/// Review focus 3: an allowed account that was deleted is dropped on read.
#[tokio::test]
async fn drops_deleted_accounts_on_read() {
    let f = fixture(TasksOptions::default());
    let db = f.db.lock().unwrap();
    let folder = f.root.0.join("accounts").join("claude-work");
    fs::create_dir_all(&folder).unwrap();
    common::insert_account(&db, "claude-work", "claude", &folder);
    set(
        &db,
        &f.projects,
        &f.project,
        &input(&f, vec![], &["claude-main", "claude-work"]),
    )
    .unwrap();
    db.execute(
        "UPDATE accounts SET deleted_at = '2026-12-05T00:00:00.000Z' WHERE id = 'claude-work'",
        [],
    )
    .unwrap();
    assert_eq!(get(&db, &f.project).unwrap().account_ids, ["claude-main"]);
    let refused = set(
        &db,
        &f.projects,
        &f.project,
        &input(&f, vec![], &["claude-work"]),
    )
    .unwrap_err();
    assert_eq!(
        refused.code,
        ErrorCode::BadParams,
        "a missing account can't be chosen"
    );
}

#[tokio::test]
async fn overlays_a_tasks_repository() {
    let f = fixture(TasksOptions::default());
    let api = backend(&f, "api");
    let (in_api, in_main) = (f.new_task(0), f.new_task(1));
    let db = f.db.lock().unwrap();
    set(
        &db,
        &f.projects,
        &f.project,
        &input(&f, vec![on_trunk(&api, vec![check("api-tests")])], &[]),
    )
    .unwrap();
    set_task_repository(&db, &f.project, &in_api, Some(&api)).unwrap();
    assert_eq!(task_repository(&db, &in_api.id).unwrap(), Some(api.clone()));
    assert_eq!(task_repository(&db, &in_main.id).unwrap(), None);
    let overlaid = overlay(&db, f.project.clone(), &in_api.id).unwrap();
    assert_eq!(overlaid.input.repository_id, api);
    assert_eq!(overlaid.input.base_ref, "refs/heads/trunk");
    assert_eq!(overlaid.input.target_ref, "refs/heads/trunk");
    assert_eq!(overlaid.input.checks, [check("api-tests")]);
    assert_eq!(
        (overlaid.id.as_str(), overlaid.revision),
        (f.project.id.as_str(), f.project.revision)
    );
    assert_eq!(
        overlay(&db, f.project.clone(), &in_main.id).unwrap(),
        f.project
    );
    let main = f.project.input.repository_id.clone();
    set_task_repository(&db, &f.project, &in_main, Some(&main)).unwrap();
    assert_eq!(
        overlay(&db, f.project.clone(), &in_main.id).unwrap(),
        f.project
    );
}

// ---- a task works in its own repository (stage 1, task 3) ----

use std::sync::{Arc, Mutex};
use std::time::Duration;

use daemon::cli::BoxFuture;
use daemon::project_checks::{CheckError, CheckResult, CheckRuntime};
use daemon::project_handlers::{ProjectServices, register};
use daemon::project_review::{
    ReviewContext, ReviewResult, ReviewRuntime, ReviewSnapshot, review_coverage,
};
use daemon::server::{Handlers, Principal, RequestContext, Server, ServerOptions};
use daemon::task_integration::TaskIntegrations;
use project_support::eventually;
use protocol::projects::{
    CheckRun, EvaluationKind, EvaluationState, IntegrationState, TasksIntegrate,
};
use serde_json::json;
use tokio_util::sync::CancellationToken;

/// Passes every check and remembers which ran, and where.
#[derive(Default)]
struct Recording(Mutex<Vec<(String, String)>>);

impl CheckRuntime for Recording {
    fn run<'a>(
        &'a self,
        check: &'a ProjectCheck,
        cwd: &'a str,
        _signal: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<CheckResult, CheckError>> {
        self.0
            .lock()
            .unwrap()
            .push((check.id.clone(), cwd.to_owned()));
        Box::pin(async move {
            Ok(CheckRun {
                check_id: check.id.clone(),
                command: check.command.clone(),
                args: check.args.clone(),
                exit_code: Some(0),
                output: "synthetic pass".into(),
                truncated: false,
            })
        })
    }
}

struct Approves;

impl ReviewRuntime for Approves {
    fn review<'a>(
        &'a self,
        snapshot: &'a ReviewSnapshot,
        _signal: &'a CancellationToken,
        _context: &'a ReviewContext,
    ) -> BoxFuture<'a, Result<ReviewResult, CheckError>> {
        Box::pin(async move {
            Ok(ReviewResult {
                state: EvaluationState::Passed,
                reason: None,
                findings: Vec::new(),
                coverage: Some(review_coverage(snapshot).map_err(CheckError::Failed)?),
            })
        })
    }
}

async fn within<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(30), future)
        .await
        .expect("finished within 30 s")
}

/// The backend with a `delivery` branch to integrate into (the owner has `trunk` checked out), set up as the project's
/// extra repository with one check, and a task in it.
fn backend_task(f: &Fixture) -> (String, std::path::PathBuf, ProjectTask) {
    let api = backend(f, "api");
    let path = f.root.0.join("api");
    f.git(&path, &["branch", "delivery"]);
    let mut extra = on_trunk(&api, vec![check("api-tests")]);
    extra.target_ref = "refs/heads/delivery".into();
    let task = f.new_task(0);
    let db = f.db.lock().unwrap();
    set(&db, &f.projects, &f.project, &input(f, vec![extra], &[])).unwrap();
    set_task_repository(&db, &f.project, &task, Some(&api)).unwrap();
    drop(db);
    (api, path, f.task(&task.id))
}

use protocol::projects::ProjectTask;

#[tokio::test]
async fn a_task_in_another_repository_starts_there() {
    let f = fixture(TasksOptions::default());
    let (_, path, task) = backend_task(&f);
    let begun = f.tasks.start(&task.id, task.revision, "start-api").unwrap();
    let work = std::path::PathBuf::from(&begun.worktree_path);
    assert_eq!(
        f.git(&work, &["rev-parse", "HEAD"]),
        f.git(&path, &["rev-parse", "trunk"]),
        "the worktree starts at the backend's base branch"
    );
    assert!(work.join("api.txt").is_file() && !work.join("src").exists());
    assert_eq!(begun.base_sha, f.git(&path, &["rev-parse", "trunk"]));
}

#[tokio::test]
async fn checks_and_integration_follow_the_tasks_repository() {
    let checks = Arc::new(Recording::default());
    let f = fixture(TasksOptions {
        checks: Some(checks.clone()),
        review: Some(Arc::new(Approves)),
        ..TasksOptions::default()
    });
    let (_, path, task) = backend_task(&f);
    let begun = f.tasks.start(&task.id, task.revision, "start-api").unwrap();
    let attempt = f.complete(&begun, "api.txt", "API1\n").await;
    let sha = attempt.head_sha.clone().unwrap();
    for kind in [EvaluationKind::Review, EvaluationKind::Test] {
        let evaluated = within(f.tasks.evaluate(&attempt.id, attempt.revision, &sha, kind))
            .await
            .unwrap();
        assert_eq!(evaluated.state, EvaluationState::Passed, "{kind:?}");
    }
    let ran: Vec<String> = checks
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|(id, _)| id.clone())
        .collect();
    assert_eq!(
        ran,
        ["api-tests"],
        "the backend's checks, not the main repository's"
    );

    let attempt = f.attempt(&attempt.id);
    let service = TaskIntegrations::new(f.tasks.clone(), Some(checks.clone()), None);
    let target = f.git(&path, &["rev-parse", "delivery"]);
    let started = service
        .start(&TasksIntegrate {
            attempt_id: attempt.id.clone(),
            expected_revision: attempt.revision,
            source_sha: sha.clone(),
            expected_target_sha: target,
            request_id: "integrate-api".into(),
        })
        .unwrap();
    let integrated = eventually("the integration to finish", || {
        let record = service.get(&f.db.lock().unwrap(), &started.id).unwrap();
        matches!(
            record.state,
            IntegrationState::Integrated | IntegrationState::Blocked
        )
        .then_some(record)
    })
    .await;
    assert_eq!(
        integrated.state,
        IntegrationState::Integrated,
        "{:?}",
        integrated.reason
    );
    assert_eq!(
        f.git(&path, &["rev-parse", "delivery"]),
        integrated.candidate_sha.unwrap(),
        "the backend's target branch moved"
    );
    assert_eq!(
        f.git(&f.repo_path, &["rev-parse", "main"]),
        f.base,
        "the main repository is untouched"
    );
}

/// Review focus 1: a project with no setup rows starts as before.
#[tokio::test]
async fn an_old_project_reads_and_starts_as_before() {
    let f = fixture(TasksOptions::default());
    let task = f.new_task(0);
    let begun = f.tasks.start(&task.id, task.revision, "start-old").unwrap();
    let work = std::path::PathBuf::from(&begun.worktree_path);
    assert_eq!(f.git(&work, &["rev-parse", "HEAD"]), f.base);
    assert!(work.join("src").join("a.txt").is_file());
}

async fn serve(f: &Fixture) -> Server {
    let services = ProjectServices {
        projects: f.projects.clone(),
        tasks: f.tasks.clone(),
        integrations: TaskIntegrations::new(f.tasks.clone(), None, None),
    };
    Server::start(ServerOptions {
        port: 0,
        token: "token".into(),
        handlers: register(Handlers::default(), &services),
        allowed_origins: Vec::new(),
        defer_requests: false,
    })
    .await
    .unwrap()
}

fn here() -> Option<RequestContext> {
    Some(RequestContext {
        connection_id: "synthetic".into(),
        principal: Principal::Local,
        signal: CancellationToken::new(),
    })
}

#[tokio::test]
async fn tasks_repository_methods_check_the_project() {
    let f = fixture(TasksOptions::default());
    let api = backend(&f, "api");
    let stranger = backend(&f, "stranger");
    let server = serve(&f).await;
    let setup = server
        .dispatch(
            "projects.setSetup",
            json!({ "projectId": f.project.id, "repositories": [
                { "repositoryId": api, "baseRef": "refs/heads/trunk", "targetRef": "refs/heads/trunk", "checks": [] }
            ], "accountIds": [], "leadMayCreate": false }),
            here(),
        )
        .await
        .unwrap();
    assert_eq!(setup["repositories"][0]["repositoryId"], json!(api));
    assert_eq!(
        server
            .dispatch(
                "projects.setup",
                json!({ "projectId": f.project.id }),
                here()
            )
            .await
            .unwrap(),
        setup
    );
    let task = f.new_task(0);
    let refused = server
        .dispatch(
            "tasks.setRepository",
            json!({ "taskId": task.id, "repositoryId": stranger }),
            here(),
        )
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::BadParams);
    let chosen = server
        .dispatch(
            "tasks.setRepository",
            json!({ "taskId": task.id, "repositoryId": api }),
            here(),
        )
        .await
        .unwrap();
    assert_eq!(chosen, json!({ "taskId": task.id, "repositoryId": api }));
    assert_eq!(
        server
            .dispatch("tasks.repository", json!({ "id": task.id }), here())
            .await
            .unwrap(),
        chosen
    );
    f.tasks.start(&task.id, task.revision, "start-api").unwrap();
    let started = server
        .dispatch(
            "tasks.setRepository",
            json!({ "taskId": task.id, "repositoryId": null }),
            here(),
        )
        .await
        .unwrap_err();
    assert_eq!(started.code, ErrorCode::BadState);
    assert_eq!(started.message, "A started task keeps its repository.");
}

// ---- guided projects: one lead, the project's accounts (stage 1, task 4) ----

use daemon::bots::create_bot;
use daemon::project_setup::{assert_bot_account, create_guided};
use protocol::model::BotInput;
use protocol::project_setup::GuidedProject;
use protocol::projects::{ProjectInput, ProjectMember, ProjectPatch, ProjectRole, TaskInput};

const ONE_LEAD: &str = "A project made with the setup steps keeps exactly one lead.";

/// A new agent, in no project, pinned to `account` if given.
fn agent(f: &Fixture, name: &str, account: Option<&str>) -> String {
    let input: BotInput = serde_json::from_value(json!({
        "name": name, "provider": "claude", "model": "test", "color": "blue", "shape": "circle",
        "instructions": "", "autonomy": "full", "accountId": account,
    }))
    .unwrap();
    create_bot(&f.db.lock().unwrap(), &f.root.0.join("bots"), &input)
        .unwrap()
        .id
}

fn member(bot_id: &str, roles: &[ProjectRole]) -> ProjectMember {
    ProjectMember {
        bot_id: bot_id.into(),
        roles: roles.to_vec(),
        instructions: String::new(),
    }
}

fn guided(f: &Fixture, members: Vec<ProjectMember>, accounts: &[&str]) -> GuidedProject {
    GuidedProject {
        input: ProjectInput {
            name: "Guided".into(),
            repository_id: f.project.input.repository_id.clone(),
            base_ref: "refs/heads/main".into(),
            target_ref: "refs/heads/main".into(),
            room_id: None,
            members,
            checks: vec![],
        },
        repositories: vec![],
        account_ids: accounts.iter().map(|id| (*id).to_owned()).collect(),
        lead_may_create: false,
    }
}

fn count(f: &Fixture, table: &str) -> i64 {
    f.db.lock()
        .unwrap()
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

/// Review focus 4: a lead already in another active project creates nothing at all.
#[tokio::test]
async fn guided_create_is_all_or_nothing() {
    let f = fixture(TasksOptions::default());
    let tables = [
        "projects",
        "conversations",
        "project_flags",
        "project_accounts",
        "project_extra_repositories",
    ];
    let before: Vec<i64> = tables.iter().map(|table| count(&f, table)).collect();
    let busy_lead = f.bots[0].id.clone();
    let refused = create_guided(
        &f.db.lock().unwrap(),
        &f.projects,
        &guided(
            &f,
            vec![member(&busy_lead, &[ProjectRole::Lead])],
            &["claude-main"],
        ),
    )
    .unwrap_err();
    assert_eq!(refused.code, ErrorCode::Busy);
    let after: Vec<i64> = tables.iter().map(|table| count(&f, table)).collect();
    assert_eq!(after, before);
}

#[tokio::test]
async fn guided_create_needs_exactly_one_lead() {
    let f = fixture(TasksOptions::default());
    let (lead, other) = (
        agent(&f, "Lead", Some("claude-main")),
        agent(&f, "Other", Some("claude-main")),
    );
    let db = f.db.lock().unwrap();
    for members in [
        vec![member(&lead, &[ProjectRole::Developer])],
        vec![
            member(&lead, &[ProjectRole::Lead]),
            member(&other, &[ProjectRole::Lead]),
        ],
    ] {
        let refused =
            create_guided(&db, &f.projects, &guided(&f, members, &["claude-main"])).unwrap_err();
        assert_eq!(
            (refused.code, refused.message.as_str()),
            (ErrorCode::BadParams, ONE_LEAD)
        );
    }
    let made = create_guided(
        &db,
        &f.projects,
        &guided(
            &f,
            vec![
                member(&lead, &[ProjectRole::Lead]),
                member(&other, &[ProjectRole::Developer]),
            ],
            &["claude-main"],
        ),
    )
    .unwrap();
    let setup = get(&db, &made).unwrap();
    assert!(setup.lead_required);
    assert_eq!(setup.account_ids, ["claude-main"]);
}

/// Review focus 5: a guided project can't be edited to no lead or two; an old one can.
#[tokio::test]
async fn a_guided_project_keeps_exactly_one_lead() {
    let f = fixture(TasksOptions::default());
    let (lead, other) = (agent(&f, "Lead", None), agent(&f, "Other", None));
    let db = f.db.lock().unwrap();
    let made = create_guided(
        &db,
        &f.projects,
        &guided(
            &f,
            vec![
                member(&lead, &[ProjectRole::Lead]),
                member(&other, &[ProjectRole::Developer]),
            ],
            &[],
        ),
    )
    .unwrap();
    for members in [
        vec![
            member(&lead, &[ProjectRole::Developer]),
            member(&other, &[ProjectRole::Developer]),
        ],
        vec![
            member(&lead, &[ProjectRole::Lead]),
            member(&other, &[ProjectRole::Lead]),
        ],
    ] {
        let patch = ProjectPatch {
            members: Some(members),
            ..ProjectPatch::default()
        };
        let refused = f
            .projects
            .update(&db, &made.id, made.revision, patch)
            .unwrap_err();
        assert_eq!(
            (refused.code, refused.message.as_str()),
            (ErrorCode::BadParams, ONE_LEAD)
        );
    }
    let mut old_members = f.project.input.members.clone();
    old_members[0].roles.push(ProjectRole::Lead);
    old_members[1].roles.push(ProjectRole::Lead);
    let patch = ProjectPatch {
        members: Some(old_members),
        ..ProjectPatch::default()
    };
    f.projects
        .update(&db, &f.project.id, f.project.revision, patch)
        .unwrap();
}

#[tokio::test]
async fn start_needs_a_lead_on_a_guided_project() {
    let f = fixture(TasksOptions::default());
    let (lead, developer) = (agent(&f, "Lead", None), agent(&f, "Builder", None));
    let (made, task) = {
        let db = f.db.lock().unwrap();
        let made = create_guided(
            &db,
            &f.projects,
            &guided(
                &f,
                vec![
                    member(&lead, &[ProjectRole::Lead]),
                    member(&developer, &[ProjectRole::Developer]),
                ],
                &[],
            ),
        )
        .unwrap();
        let input: TaskInput = serde_json::from_value(json!({
            "projectId": made.id, "title": "Guided task", "instructions": "Change a file.",
            "assigneeId": developer,
        }))
        .unwrap();
        let task = f.tasks.create(&db, input).unwrap();
        // The lead is gone without the editor (as an older app's edit could leave it).
        db.execute(
            "UPDATE projects SET data = json_set(data, '$.members', json(?1)) WHERE id = ?2",
            rusqlite::params![
                serde_json::to_string(&[member(&developer, &[ProjectRole::Developer])]).unwrap(),
                made.id
            ],
        )
        .unwrap();
        (made, task)
    };
    let refused = f
        .tasks
        .start(&task.id, task.revision, "start-guided")
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::BadState, "{}", made.id);
    assert_eq!(refused.message, "This project needs a lead agent first.");
    let old = f.new_task(0);
    f.tasks.start(&old.id, old.revision, "start-old").unwrap();
}

#[tokio::test]
async fn members_use_the_projects_accounts() {
    let f = fixture(TasksOptions::default());
    let folder = f.root.0.join("accounts").join("claude-work");
    fs::create_dir_all(&folder).unwrap();
    common::insert_account(&f.db.lock().unwrap(), "claude-work", "claude", &folder);
    let lead = agent(&f, "Lead", Some("claude-main"));
    let (elsewhere, unpinned, here) = (
        agent(&f, "Elsewhere", Some("claude-work")),
        agent(&f, "Unpinned", None),
        agent(&f, "Here", Some("claude-main")),
    );
    let db = f.db.lock().unwrap();
    // New agents get the default account; one from before accounts were pinned has none.
    db.execute(
        "UPDATE bots SET account_id = NULL WHERE id = ?1",
        [&unpinned],
    )
    .unwrap();
    let refused = create_guided(
        &db,
        &f.projects,
        &guided(
            &f,
            vec![
                member(&lead, &[ProjectRole::Lead]),
                member(&elsewhere, &[ProjectRole::Developer]),
            ],
            &["claude-main"],
        ),
    )
    .unwrap_err();
    assert_eq!(
        refused.message,
        "Elsewhere must use one of this project's accounts."
    );
    let made = create_guided(
        &db,
        &f.projects,
        &guided(
            &f,
            vec![member(&lead, &[ProjectRole::Lead])],
            &["claude-main"],
        ),
    )
    .unwrap();
    for (bot, name) in [(&elsewhere, "Elsewhere"), (&unpinned, "Unpinned")] {
        let patch = ProjectPatch {
            members: Some(vec![
                member(&lead, &[ProjectRole::Lead]),
                member(bot, &[ProjectRole::Developer]),
            ]),
            ..ProjectPatch::default()
        };
        let refused = f
            .projects
            .update(&db, &made.id, made.revision, patch)
            .unwrap_err();
        assert_eq!(refused.code, ErrorCode::BadParams);
        assert_eq!(
            refused.message,
            format!("{name} must use one of this project's accounts.")
        );
    }
    let patch = ProjectPatch {
        members: Some(vec![
            member(&lead, &[ProjectRole::Lead]),
            member(&here, &[ProjectRole::Developer]),
        ]),
        ..ProjectPatch::default()
    };
    f.projects
        .update(&db, &made.id, made.revision, patch)
        .unwrap();
    // Moving a member to another account is refused; to an allowed one, or for a bot in no such project, it's fine.
    let moved = assert_bot_account(&db, &lead, Some("claude-work")).unwrap_err();
    assert_eq!(
        moved.message,
        "Lead must use one of this project's accounts."
    );
    assert_bot_account(&db, &lead, Some("claude-main")).unwrap();
    assert_bot_account(&db, &f.bots[0].id, Some("claude-work")).unwrap();
}

// ---- final review fixes ----

/// Final review 1: a task's heads and project are its repository's, for the page that integrates it.
#[tokio::test]
async fn the_task_heads_and_project_are_its_repositorys() {
    let f = fixture(TasksOptions::default());
    let (api, path, task) = backend_task(&f);
    let server = serve(&f).await;
    let heads = server
        .dispatch("tasks.heads", json!({ "id": task.id }), here())
        .await
        .unwrap();
    assert_eq!(
        heads["targetSha"],
        json!(f.git(&path, &["rev-parse", "delivery"]))
    );
    assert_eq!(
        heads["baseSha"],
        json!(f.git(&path, &["rev-parse", "trunk"]))
    );
    let project = server
        .dispatch("tasks.project", json!({ "id": task.id }), here())
        .await
        .unwrap();
    assert_eq!(project["repositoryId"], json!(api));
    assert_eq!(project["targetRef"], "refs/heads/delivery");
    assert_eq!(project["checks"][0]["id"], "api-tests");
    assert_eq!(project["id"], json!(f.project.id));
}

/// Final review 2: changing a repository's checks or refs makes its passed results stale (the project's revision
/// moves); the lead switch alone doesn't.
#[tokio::test]
async fn a_setup_change_to_a_repository_makes_its_results_stale() {
    let checks = Arc::new(Recording::default());
    let f = fixture(TasksOptions {
        checks: Some(checks.clone()),
        review: Some(Arc::new(Approves)),
        ..TasksOptions::default()
    });
    let (api, _, task) = backend_task(&f);
    let begun = f.tasks.start(&task.id, task.revision, "start-api").unwrap();
    let attempt = f.complete(&begun, "api.txt", "API1\n").await;
    let sha = attempt.head_sha.clone().unwrap();
    for kind in [EvaluationKind::Review, EvaluationKind::Test] {
        within(f.tasks.evaluate(&attempt.id, attempt.revision, &sha, kind))
            .await
            .unwrap();
    }
    let attempt = f.attempt(&attempt.id);
    let db = f.db.lock().unwrap();
    assert!(
        f.tasks.accepted(&db, &attempt).unwrap(),
        "accepted before the change"
    );
    let project = f.projects.get(&db, &f.project.id).unwrap();
    let mut extra = on_trunk(&api, vec![check("api-tests")]);
    extra.target_ref = "refs/heads/delivery".into();
    let mut switch = input(&f, vec![extra.clone()], &[]);
    switch.lead_may_create = true;
    set(&db, &f.projects, &project, &switch).unwrap();
    assert_eq!(
        f.projects.get(&db, &f.project.id).unwrap().revision,
        project.revision,
        "the switch alone"
    );
    extra.checks = vec![check("api-tests-2")];
    set(&db, &f.projects, &project, &input(&f, vec![extra], &[])).unwrap();
    assert_eq!(
        f.projects.get(&db, &f.project.id).unwrap().revision,
        project.revision + 1
    );
    assert!(
        !f.tasks.accepted(&db, &attempt).unwrap(),
        "stale after the checks changed"
    );
}

/// Final review 3: an account the project's agents use can't be left out until they've moved.
#[tokio::test]
async fn leaving_out_an_account_the_members_use_is_refused() {
    let f = fixture(TasksOptions::default());
    let folder = f.root.0.join("accounts").join("claude-work");
    fs::create_dir_all(&folder).unwrap();
    let db = f.db.lock().unwrap();
    common::insert_account(&db, "claude-work", "claude", &folder);
    let refused = set(
        &db,
        &f.projects,
        &f.project,
        &input(&f, vec![], &["claude-work"]),
    )
    .unwrap_err();
    assert_eq!(refused.code, ErrorCode::BadParams);
    assert_eq!(
        refused.message,
        "Developer A must use one of this project's accounts."
    );
    set(
        &db,
        &f.projects,
        &f.project,
        &input(&f, vec![], &["claude-main", "claude-work"]),
    )
    .unwrap();
}

// ---- adding an agent doesn't wait for busy members (project chat, task 8) ----

/// The fixture's team with developer A's task started: A is busy and the project has work running.
fn busy_team(f: &Fixture) -> protocol::projects::Project {
    let task = f.new_task(0);
    f.tasks.start(&task.id, task.revision, "start-a").unwrap();
    f.projects
        .get(&f.db.lock().unwrap(), &f.project.id)
        .unwrap()
}

#[tokio::test]
async fn adding_a_new_agent_does_not_wait_for_busy_members() {
    let f = fixture(TasksOptions::default());
    let project = busy_team(&f);
    let newcomer = agent(&f, "Backend dev", None);
    let mut members = project.input.members.clone();
    members.push(member(&newcomer, &[ProjectRole::Developer]));
    let db = f.db.lock().unwrap();
    let saved = f
        .projects
        .update(
            &db,
            &project.id,
            project.revision,
            ProjectPatch {
                members: Some(members),
                ..ProjectPatch::default()
            },
        )
        .unwrap();
    assert!(saved.input.members.iter().any(|m| m.bot_id == newcomer));
}

#[tokio::test]
async fn changing_a_busy_member_is_still_refused() {
    let f = fixture(TasksOptions::default());
    let project = busy_team(&f);
    let mut members = project.input.members.clone();
    members[0].roles = vec![ProjectRole::Developer, ProjectRole::Tester];
    let db = f.db.lock().unwrap();
    let refused = f
        .projects
        .update(
            &db,
            &project.id,
            project.revision,
            ProjectPatch {
                members: Some(members),
                ..ProjectPatch::default()
            },
        )
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::Busy);
}

#[tokio::test]
async fn removing_a_busy_member_is_still_refused() {
    let f = fixture(TasksOptions::default());
    let project = busy_team(&f);
    let members = project.input.members[1..].to_vec();
    let db = f.db.lock().unwrap();
    let refused = f
        .projects
        .update(
            &db,
            &project.id,
            project.revision,
            ProjectPatch {
                members: Some(members),
                ..ProjectPatch::default()
            },
        )
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::Busy);
}
