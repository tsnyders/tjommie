//! Lead drafts (project-chat plan, task 9): a project's lead drafts an agent for the owner to review; it never makes one.

mod common;
mod project_support;

use daemon::project_drafts::{DraftInput, discard, draft_agent, mark_saved, pending};
use daemon::tasks::TasksOptions;
use project_support::{Fixture, fixture};
use protocol::model::Provider;
use protocol::projects::{ProjectPatch, ProjectRole};
use serde_json::json;

/// The fixture's project with developer A as its lead.
fn led(f: &Fixture) -> String {
    let db = f.db.lock().unwrap();
    let mut members = f.project.input.members.clone();
    members[0].roles = vec![ProjectRole::Lead];
    f.projects
        .update(
            &db,
            &f.project.id,
            f.project.revision,
            ProjectPatch {
                members: Some(members),
                ..ProjectPatch::default()
            },
        )
        .unwrap();
    f.bots[0].id.clone()
}

fn asked(name: &str) -> DraftInput {
    DraftInput {
        name: name.into(),
        role: ProjectRole::Developer,
        provider: Provider::Claude,
        model: "claude-opus-5-5".into(),
        description: "Owns the API".into(),
        instructions: "Work in the backend repository.".into(),
    }
}

fn bots(f: &Fixture) -> i64 {
    f.db.lock()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM bots", [], |row| row.get(0))
        .unwrap()
}

#[tokio::test]
async fn lead_drafts_an_agent() {
    let f = fixture(TasksOptions::default());
    let lead = led(&f);
    let before = bots(&f);
    let db = f.db.lock().unwrap();
    let said = draft_agent(&db, &lead, &asked("Backend dev")).unwrap();
    assert_eq!(said, "Drafted Backend dev; the owner will review it.");
    let drafts = pending(&db, &f.project.id).unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].lead_id, lead);
    assert_eq!(drafts[0].fields.model, "claude-opus-5-5");
    assert_eq!(drafts[0].fields.account_id.as_deref(), Some("claude-main"));
    assert!(!drafts[0].name_taken);
    drop(db);
    assert_eq!(bots(&f), before, "a draft makes no agent");
}

#[tokio::test]
async fn non_lead_cannot_draft() {
    let f = fixture(TasksOptions::default());
    led(&f);
    let db = f.db.lock().unwrap();
    let refused = draft_agent(&db, &f.bots[1].id, &asked("Backend dev")).unwrap_err();
    assert_eq!(refused.message, "Only a project's lead can draft agents.");
}

#[tokio::test]
async fn draft_ignores_lead_may_create() {
    let f = fixture(TasksOptions::default());
    let lead = led(&f);
    let before = bots(&f);
    let db = f.db.lock().unwrap();
    db.execute(
        "INSERT INTO project_flags (project_id, lead_required, lead_may_create) VALUES (?1, 1, 1)",
        [&f.project.id],
    )
    .unwrap();
    draft_agent(&db, &lead, &asked("Backend dev")).unwrap();
    drop(db);
    assert_eq!(bots(&f), before);
}

#[tokio::test]
async fn draft_caps_members_and_pending() {
    let f = fixture(TasksOptions::default());
    let lead = led(&f);
    let db = f.db.lock().unwrap();
    for index in 0..5 {
        draft_agent(&db, &lead, &asked(&format!("Helper {index}"))).unwrap();
    }
    assert_eq!(
        draft_agent(&db, &lead, &asked("Helper 5"))
            .unwrap_err()
            .message,
        "The owner already has 5 drafts to review."
    );
    // A team of 8 takes no more drafts.
    let mut project = f.projects.get(&db, &f.project.id).unwrap();
    for index in 0..4 {
        let bot = daemon::bots::create_bot(
            &db,
            &f.root.0.join("bots"),
            &serde_json::from_value(
                json!({ "name": format!("Extra {index}"), "color": "blue", "shape": "circle",
                "instructions": "", "provider": "claude", "model": "sonnet" }),
            )
            .unwrap(),
        )
        .unwrap();
        project
            .input
            .members
            .push(protocol::projects::ProjectMember {
                bot_id: bot.id,
                roles: vec![ProjectRole::Developer],
                instructions: String::new(),
            });
    }
    f.projects
        .update(
            &db,
            &project.id,
            project.revision,
            ProjectPatch {
                members: Some(project.input.members.clone()),
                ..ProjectPatch::default()
            },
        )
        .unwrap();
    for draft in pending(&db, &f.project.id).unwrap() {
        discard(&db, &draft.id).unwrap();
    }
    assert_eq!(
        draft_agent(&db, &lead, &asked("Helper 6"))
            .unwrap_err()
            .message,
        "This project already has 8 agents."
    );
}

#[tokio::test]
async fn unknown_model_falls_back_with_a_note() {
    let f = fixture(TasksOptions::default());
    let lead = led(&f);
    let db = f.db.lock().unwrap();
    let mut input = asked("Backend dev");
    input.model = "gpt-9".into();
    draft_agent(&db, &lead, &input).unwrap();
    let draft = pending(&db, &f.project.id).unwrap().remove(0);
    assert_eq!(draft.fields.model, "sonnet");
    assert_eq!(
        draft.fields.description,
        "Owns the API (model gpt-9 unknown; using the default)"
    );
}

#[tokio::test]
async fn a_taken_name_is_flagged() {
    let f = fixture(TasksOptions::default());
    let lead = led(&f);
    let db = f.db.lock().unwrap();
    draft_agent(&db, &lead, &asked("developer b")).unwrap();
    assert!(pending(&db, &f.project.id).unwrap()[0].name_taken);
}

#[tokio::test]
async fn saving_and_discarding_close_drafts_and_the_lead_hears_once() {
    let f = fixture(TasksOptions::default());
    let lead = led(&f);
    let db = f.db.lock().unwrap();
    draft_agent(&db, &lead, &asked("Backend dev")).unwrap();
    draft_agent(&db, &lead, &asked("Docs writer")).unwrap();
    let drafts = pending(&db, &f.project.id).unwrap();
    mark_saved(&db, &drafts[0].id, &f.bots[1].id).unwrap();
    discard(&db, &drafts[1].id).unwrap();
    assert!(pending(&db, &f.project.id).unwrap().is_empty());
    assert!(
        mark_saved(&db, &drafts[0].id, &f.bots[1].id).is_err(),
        "a closed draft stays closed"
    );
    let project = f.projects.get(&db, &f.project.id).unwrap();
    let first = daemon::project_chat::brief(&db, &f.tasks, &project, &lead).unwrap();
    assert!(first.contains("The owner saved Backend dev."), "{first}");
    assert!(
        first.contains("The owner discarded Docs writer."),
        "{first}"
    );
    let second = daemon::project_chat::brief(&db, &f.tasks, &project, &lead).unwrap();
    assert!(!second.contains("The owner"), "{second}");
}

#[tokio::test]
async fn archiving_discards_pending_drafts() {
    let f = fixture(TasksOptions::default());
    let lead = led(&f);
    let db = f.db.lock().unwrap();
    draft_agent(&db, &lead, &asked("Backend dev")).unwrap();
    let project = f.projects.get(&db, &f.project.id).unwrap();
    f.projects
        .archive(&db, &project.id, project.revision)
        .unwrap();
    assert!(pending(&db, &f.project.id).unwrap().is_empty());
}

/// The tool an agent calls: its JSON input drafts for the lead, and a non-lead hears why not.
#[tokio::test]
async fn the_draft_agent_tool_drafts_for_the_lead() {
    let f = fixture(TasksOptions::default());
    let lead = led(&f);
    let cell = std::sync::Arc::new(std::sync::OnceLock::new());
    let _ = cell.set(f.tasks.clone());
    let tool = daemon::project_drafts::tool(cell);
    let input = json!({ "name": "Backend dev", "role": "developer", "provider": "claude", "model": "opus",
        "description": "Owns the API", "instructions": "Work in the backend." });
    assert_eq!(
        tool.call(&lead, &input).await.unwrap(),
        "Drafted Backend dev; the owner will review it."
    );
    assert_eq!(
        tool.call(&f.bots[1].id, &input).await.unwrap_err(),
        "Only a project's lead can draft agents."
    );
    assert_eq!(
        pending(&f.db.lock().unwrap(), &f.project.id).unwrap().len(),
        1
    );
}

/// Final review: a brief already full of tasks still tells the lead what became of its drafts, and only marks told
/// what it said.
#[tokio::test]
async fn a_full_brief_still_tells_the_lead() {
    let f = fixture(TasksOptions::default());
    let lead = led(&f);
    for index in 0..40 {
        let task: protocol::projects::TaskInput = serde_json::from_value(json!({
            "projectId": f.project.id, "title": format!("{} {index:02}", "A long task title that fills the brief quickly and keeps on going for a while yet, and then some more"),
            "instructions": "x", "acceptance": [], "assigneeId": f.bots[1].id,
            "reviewerId": f.bots[2].id, "testerId": f.bots[3].id,
        }))
        .unwrap();
        f.tasks.create(&f.db.lock().unwrap(), task).unwrap();
    }
    let db = f.db.lock().unwrap();
    draft_agent(&db, &lead, &asked("Backend dev")).unwrap();
    let id = pending(&db, &f.project.id).unwrap().remove(0).id;
    discard(&db, &id).unwrap();
    let project = f.projects.get(&db, &f.project.id).unwrap();
    let text = daemon::project_chat::brief(&db, &f.tasks, &project, &lead).unwrap();
    assert!(text.chars().count() <= 1500);
    assert!(text.contains("The owner discarded Backend dev."), "{text}");
}

/// Completion review 2: a draft's description is kept within 140 characters, its note included.
#[tokio::test]
async fn a_draft_description_fits_140_characters() {
    let f = fixture(TasksOptions::default());
    let lead = led(&f);
    let db = f.db.lock().unwrap();
    let mut input = asked("Backend dev");
    input.description = "d".repeat(200);
    input.model = "gpt-9".into();
    draft_agent(&db, &lead, &input).unwrap();
    let description = pending(&db, &f.project.id)
        .unwrap()
        .remove(0)
        .fields
        .description;
    assert!(
        description.chars().count() <= 140,
        "{}",
        description.chars().count()
    );
}

/// The unknown-model note survives a long description: the description is shortened, not the note.
#[tokio::test]
async fn the_model_note_survives_a_long_description() {
    let f = fixture(TasksOptions::default());
    let lead = led(&f);
    let db = f.db.lock().unwrap();
    let mut input = asked("Backend dev");
    input.description = "d".repeat(200);
    input.model = "gpt-9".into();
    draft_agent(&db, &lead, &input).unwrap();
    let description = pending(&db, &f.project.id)
        .unwrap()
        .remove(0)
        .fields
        .description;
    assert!(description.chars().count() <= 140);
    assert!(
        description.ends_with("(model gpt-9 unknown; using the default)"),
        "{description}"
    );
}
