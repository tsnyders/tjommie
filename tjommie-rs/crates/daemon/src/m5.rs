//! M5 (projects and tasks) wiring: `daemon.ts:167` (projects), `:243-290` (the runner's task hooks, the review runtime,
//! tasks and integrations), `:384` (the handlers), `:636-637` (recovery) and the shutdown order of `:290`.
//!
//! The runner is built before the tasks service, and the service needs the runner, so the runner's hooks reach it
//! through a [`LateTasks`] cell that [`install`] fills.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use protocol::ErrorCode;
use protocol::wire::method;
use rusqlite::Connection;

use crate::account_runtime::AccountRuntime;
use crate::bots::StoredBot;
use crate::cli::CliHost;
use crate::context::Db;
use crate::cowork::{Cowork, CoworkGit, network_env};
use crate::github::GitHub;
use crate::project_checks::HostCheckRuntime;
use crate::project_handlers::{ProjectServices, register};
use crate::project_review_account::review_account_resolver;
use crate::project_review_runtime::{ProjectReviewOptions, create_project_review_runtime};
use crate::projects::{AssertAvailable, Projects, SqlRooms};
use crate::queue::WorkItem;
use crate::runner::{Core, ItemHook, Runner, RunnerHooks, TurnResult};
use crate::server::{Broadcaster, Handlers, RpcError};
use crate::task_integration::TaskIntegrations;
use crate::tasks::{Tasks, TasksOptions};
use crate::win::boundary::WorkerBoundary;
use crate::worktrees::Worktrees;

/// The tasks service, set once [`install`] has built it. Until then the runner's task hooks do nothing, which is right:
/// no work can run before the daemon finishes starting.
#[derive(Clone, Default)]
pub struct LateTasks(
    Arc<OnceLock<Arc<Tasks>>>,
    Arc<OnceLock<Arc<Cowork>>>,
    Arc<OnceLock<Arc<crate::linear::Linear>>>,
);

impl LateTasks {
    /// `base` with the task hooks put in front of it: `executionContext`, and the task part of `turnStarted`,
    /// `turnRequeued` and `turnEnded` (`daemon.ts:244`, `:258-266`, `:293-302`). `base`'s hooks (the scheduler's, the
    /// team's, the turn notice) run after the task's, as in TypeScript.
    pub fn hooks(&self, base: RunnerHooks) -> RunnerHooks {
        let cell = self.0.clone();
        let execution_context = Arc::new(
            move |core: &mut Core<'_>, bot: &StoredBot, item: &WorkItem| match cell.get() {
                Some(tasks) => tasks
                    .execution_context(core.db(), bot, item)
                    .map_err(|error| error.message),
                None => Ok(None),
            },
        );
        let ended = self.0.clone();
        let cowork = self.1.clone();
        let briefing = self.0.clone();
        let linear = self.2.clone();
        let next_ended = base.turn_ended.clone();
        RunnerHooks {
            execution_context: Some(execution_context),
            // The project brief for a turn from the owner's chat; CoWork's note for a developer's task turn. A turn
            // is one or the other, never both.
            turn_note: Some(Arc::new(
                move |core: &mut Core<'_>, bot: &StoredBot, item: &WorkItem, execution| {
                    if let Some(tasks) = briefing.get()
                        && let Some(brief) = crate::project_chat::turn_note(
                            core.db(),
                            tasks,
                            &bot.id,
                            item,
                            execution,
                        )
                    {
                        // The project's watched Linear tickets follow its brief.
                        let tickets = linear
                            .get()
                            .and_then(|linear| linear.brief_for(core.db(), &bot.id));
                        return Some(match tickets {
                            Some(tickets) => format!("{brief}\n\n{tickets}"),
                            None => brief,
                        });
                    }
                    cowork.get()?.turn_note(core.db(), execution)
                },
            )),
            turn_started: Some(item_hook(
                self,
                base.turn_started.clone(),
                Tasks::turn_started,
            )),
            // A task's turn in Live work: its title, project and repository.
            describe: Some({
                let tasks = self.0.clone();
                Arc::new(move |db: &rusqlite::Connection, item: &WorkItem| {
                    let tasks = tasks.get()?;
                    let attempt = tasks.attempt(db, item.task_attempt_id.as_deref()?).ok()?;
                    let task = tasks.task(db, &attempt.task_id).ok()?;
                    let project = tasks.projects.get(db, &task.input.project_id).ok();
                    let repository = tasks.repository(db, &attempt).ok();
                    Some(crate::runner::About {
                        doing: task.input.title,
                        project: project.map(|project| project.input.name),
                        repository: repository.map(|repository| repository.name),
                    })
                })
            }),
            turn_requeued: Some(item_hook(
                self,
                base.turn_requeued.clone(),
                Tasks::turn_requeued,
            )),
            // The `finally`: whatever follows (the team's hook and the notice) runs even if the task's hook failed,
            // and the task's own error is the one reported.
            turn_ended: Some(Arc::new(
                move |core: &mut Core<'_>, item: &WorkItem, result: &TurnResult| {
                    // A good answer from the owner's chat used up its hand-over.
                    let ok = result.outcome == crate::runner::TurnOutcome::Done;
                    if let Err(error) = crate::project_chat::turn_finished(core.db(), item, ok) {
                        eprintln!("Tjommie: clearing a hand-over failed: {}", error.message);
                    }
                    let tasks_result = match ended.get() {
                        Some(tasks) => tasks
                            .turn_ended(core.db(), item, result)
                            .map_err(|error| error.message),
                        None => Ok(()),
                    };
                    let rest = match &next_ended {
                        Some(next) => next(core, item, result),
                        None => Ok(()),
                    };
                    tasks_result.and(rest)
                },
            )),
            ..base
        }
    }

    /// CoWork, once [`install`] has built it: for the `cowork_status` tool, which `/mcp` needs before then.
    pub fn cowork(&self) -> Arc<OnceLock<Arc<Cowork>>> {
        self.1.clone()
    }

    /// The Linear service's cell, for the brief and the agents' Linear tools.
    pub fn linear(&self) -> Arc<OnceLock<Arc<crate::linear::Linear>>> {
        self.2.clone()
    }

    /// The tasks service's cell, for tools built before it (the lead's `draft_agent`).
    pub fn tasks(&self) -> Arc<OnceLock<Arc<Tasks>>> {
        self.0.clone()
    }

    fn get(&self) -> Option<&Arc<Tasks>> {
        self.0.get()
    }
}

/// The task part of an item hook, then `next`. A task error stops the chain, as a throw does in TypeScript.
fn item_hook(
    late: &LateTasks,
    next: Option<ItemHook>,
    run: fn(&Tasks, &Connection, &WorkItem) -> Result<(), RpcError>,
) -> ItemHook {
    let late = late.clone();
    Arc::new(move |core: &mut Core<'_>, item: &WorkItem| {
        if let Some(tasks) = late.get() {
            run(tasks, core.db(), item).map_err(|error| error.message)?;
        }
        match &next {
            Some(next) => next(core, item),
            None => Ok(()),
        }
    })
}

pub struct M5Deps {
    pub db: Db,
    /// The data root: `workspaces` (managed worktrees) and `data/reviewer` (review receipts) live under it.
    pub root: PathBuf,
    pub events: Broadcaster,
    /// `switchingBots`, shared with the runner's `is_held`: a bot whose provider is changing can't join a project or
    /// lease a task.
    pub switching: Arc<Mutex<HashSet<String>>>,
    /// `deletionRequests`, shared with the bot handlers: a bot being deleted can't join a project either.
    pub deleting: Arc<Mutex<HashSet<String>>>,
    pub runner: Runner,
    pub accounts: AccountRuntime,
    /// How checks and the review CLI launch when no worker is required.
    pub host: Arc<dyn CliHost>,
    /// The installed review worker (`installedReviewWorker`); the runtime uses it only when it is required.
    pub review_worker: Option<Arc<WorkerBoundary>>,
    /// The cell the runner's hooks read; it must be the one `LateTasks::hooks` was called on.
    pub late: LateTasks,
    /// Adjusts the review runtime's options before it is made. `None` in every daemon but one that plays provider
    /// fixtures, which uses it to refuse reviews (`provider_fixtures`).
    pub review_options: Option<ReviewOptionsHook>,
}

/// See [`M5Deps::review_options`].
pub type ReviewOptionsHook =
    Arc<dyn Fn(ProjectReviewOptions) -> ProjectReviewOptions + Send + Sync>;

/// What shutdown and the bot lifecycle still need after [`install`].
pub struct M5 {
    pub projects: Arc<Projects>,
    pub tasks: Arc<Tasks>,
    pub integrations: Arc<TaskIntegrations>,
}

/// `daemon.ts:167`: `switchingBots.has(botId) || deletionRequests.has(botId)` is "busy", for the projects to refuse a bot
/// whose settings or lifecycle is changing.
pub fn bot_available(
    switching: Arc<Mutex<HashSet<String>>>,
    deleting: Arc<Mutex<HashSet<String>>>,
) -> AssertAvailable {
    Arc::new(move |bot_id| {
        let changing = |set: &Mutex<HashSet<String>>| {
            set.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains(bot_id)
        };
        if changing(&switching) || changing(&deleting) {
            return Err(RpcError::new(
                ErrorCode::Busy,
                "This agent's settings or lifecycle is changing. Try again shortly.",
            ));
        }
        Ok(())
    })
}

/// Builds the project services, binds the runner's task hooks and registers the 22 `projects.*` and `tasks.*` methods.
/// Call it inside the runtime (settling and integration work run on it), after the runner exists.
pub fn install(handlers: &mut Handlers, deps: M5Deps) -> Result<M5, RpcError> {
    let events = deps.events.clone();
    let (switching, deleting) = (deps.switching.clone(), deps.deleting.clone());
    let projects = Arc::new(
        Projects::new(
            deps.db.clone(),
            Arc::new(Worktrees::new(&deps.root.join("workspaces"))?),
            Arc::new(SqlRooms),
        )
        .with_emit(Arc::new(move |event| events.send(event)))
        .with_assert_available(bot_available(switching, deleting)),
    );
    let mut review_options = ProjectReviewOptions {
        root: deps.root.join("data").join("reviewer"),
        resolve: review_account_resolver(deps.db.clone(), deps.accounts, deps.events),
        host: deps.host.clone(),
        worker: deps.review_worker,
        cli: None,
        machine_policy_hash: None,
    };
    if let Some(adjust) = &deps.review_options {
        review_options = adjust(review_options);
    }
    let review = create_project_review_runtime(review_options)?;
    let tasks = Tasks::new(
        projects.clone(),
        Arc::new(deps.runner),
        TasksOptions {
            review: Some(Arc::new(review)),
            checks: None,
            // `new HostCheckRuntime()`: a Full-auto tester's checks launch the way every CLI does.
            host_checks: Some(Arc::new(HostCheckRuntime::new(deps.host))),
        },
    );
    deps.late.0.set(tasks.clone()).map_err(|_| {
        RpcError::new(
            ErrorCode::Internal,
            "The task service was already installed.",
        )
    })?;
    let integrations = TaskIntegrations::new(tasks.clone(), None, None);
    let cowork = Arc::new(Cowork::new(
        projects.clone(),
        tasks.clone(),
        CoworkGit::new(
            projects.worktrees.root().join(".empty-hooks"),
            network_env(std::env::vars_os()),
        ),
    ));
    let _ = deps.late.1.set(cowork.clone());
    // The once-a-minute CoWork sync. It holds CoWork and the tasks only weakly, so it never keeps the database open
    // after the daemon closes, and it ends once they are gone or the task service starts closing.
    {
        let (cowork, closing) = (Arc::downgrade(&cowork), Arc::downgrade(&tasks));
        tokio::spawn(async move {
            let mut every = tokio::time::interval(std::time::Duration::from_secs(60));
            every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                every.tick().await;
                let (Some(cowork), Some(tasks)) = (cowork.upgrade(), closing.upgrade()) else {
                    break;
                };
                if tasks.closing() {
                    break;
                }
                drop(tasks);
                let _ = tokio::task::spawn_blocking(move || cowork.tick()).await;
            }
        });
    }
    *handlers = register(
        std::mem::take(handlers),
        &ProjectServices {
            projects: projects.clone(),
            tasks: tasks.clone(),
            integrations: integrations.clone(),
        },
    );
    *handlers = register_cowork(std::mem::take(handlers), &cowork);
    // GitHub accounts for projects: logins under the data root, clones under the home folder.
    if let Some(home) = std::env::home_dir() {
        let github = GitHub::new(&deps.root, &home);
        *handlers = register_github(std::mem::take(handlers), &github, &projects);
    }
    Ok(M5 {
        projects,
        tasks,
        integrations,
    })
}

impl M5 {
    /// `tasks.recover(); integrations.recover()` (`daemon.ts:636-637`): what a restart cut off is settled before any
    /// request is served. After `runner.recover()`.
    pub fn recover(&self, db: &Connection) -> Result<(), RpcError> {
        self.tasks.recover(db)?;
        self.integrations.recover(db)
    }

    /// `integrations.shutdown()` then `tasks.shutdown()` (`daemon.ts:290`), both before the runner stops.
    pub async fn shutdown(&self) {
        for stopped in [
            self.integrations.shutdown().await,
            self.tasks.shutdown().await,
        ] {
            if let Err(error) = stopped {
                eprintln!("{error}");
            }
        }
    }
}

/// The `github.*` methods. Signing in opens a browser, cloning writes a folder and the lists name private repositories,
/// so all of them are only for this computer's own window, as registering a repository folder is
/// (`projects.registerRepository`): a paired device sees none of it.
fn register_github(handlers: Handlers, github: &Arc<GitHub>, projects: &Arc<Projects>) -> Handlers {
    let (accounts, sign_in, status, repos, clone) = (
        github.clone(),
        github.clone(),
        github.clone(),
        github.clone(),
        github.clone(),
    );
    let registry = projects.clone();
    let here_only = |context: &Option<crate::server::RequestContext>| {
        if crate::project_handlers::local_and_live(context) {
            Ok(())
        } else {
            Err(crate::tasks::bad_state(
                "Sign in to GitHub and clone repositories in Tjommie on the computer that keeps them.",
            ))
        }
    };
    handlers
        .on::<method::GithubAccounts, _>(move |_, context| {
            let result = here_only(&context).map(|()| accounts.accounts());
            async move { result }
        })
        .on::<method::GithubSignIn, _>(move |_, context| {
            let (github, allowed) = (sign_in.clone(), here_only(&context));
            async move {
                allowed?;
                github.sign_in().await
            }
        })
        .on::<method::GithubSignInStatus, _>(move |params, context| {
            let result = here_only(&context).and_then(|()| status.status(&params.id));
            async move { result }
        })
        .on::<method::GithubRepos, _>(move |params, context| {
            let (github, allowed) = (repos.clone(), here_only(&context));
            async move {
                allowed?;
                github.repos(&params.login).await
            }
        })
        .on::<method::GithubClone, _>(move |params, context| {
            let (github, projects, allowed) =
                (clone.clone(), registry.clone(), here_only(&context));
            async move {
                allowed?;
                let path = github.clone_repo(&params.login, &params.repo).await?;
                projects.register(&projects.lock(), &path.to_string_lossy())
            }
        })
}

/// The `cowork.*` methods. A sync runs git against the remote, so it runs here on the blocking pool, never under the
/// database lock.
fn register_cowork(handlers: Handlers, cowork: &Arc<Cowork>) -> Handlers {
    let (get, configure, friend, sync) = (
        cowork.clone(),
        cowork.clone(),
        cowork.clone(),
        cowork.clone(),
    );
    handlers
        .on::<method::CoworkGet, _>(move |params, _| {
            let result = get.view(&params.project_id);
            async move { result }
        })
        .on::<method::CoworkConfigure, _>(move |params, _| {
            let result = configure.configure(
                &params.project_id,
                params.enabled,
                &params.name,
                &params.remote,
            );
            if result.is_ok() {
                let (cowork, id) = (configure.clone(), params.project_id);
                tokio::task::spawn_blocking(move || cowork.sync(&id, true));
            }
            async move { result }
        })
        .on::<method::CoworkSetFriend, _>(move |params, _| {
            let result = friend.set_friend(&params.project_id, &params.friend_id, params.state);
            async move { result }
        })
        .on::<method::CoworkSync, _>(move |params, _| {
            let result = sync.sync(&params.project_id, true);
            async move { result }
        })
}
