//! `bots.ts`: bots in the database and their home folders, plus `botStateOf` from `runner.ts` and the `bots.*`
//! handlers from `daemon.ts`.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use protocol::model::{Autonomy, Bot, BotColor, BotInput, BotPatch, BotShape, BotState, Provider};
use protocol::wire::{Empty, Id, Notes, method};
use protocol::{ErrorCode, Event};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::context::Context;
use crate::ids::{new_id, now_iso};
use crate::providers::ProviderError;
use crate::server::{Handlers, RpcError};
use crate::win::acl::{BotHome, Protection};

pub const UNKNOWN_PROVIDER_ERROR: &str =
    "This agent uses a provider this version of Tjommie doesn't know. Update Tjommie to use it.";

pub(crate) fn known_provider_text(provider: Provider) -> Result<&'static str, RpcError> {
    match provider {
        Provider::Claude => Ok("claude"),
        Provider::Codex => Ok("codex"),
        Provider::Opencode => Ok("opencode"),
        Provider::Antigravity => Ok("antigravity"),
        Provider::Openrouter => Ok("openrouter"),
        Provider::Unknown => Err(bad_params(UNKNOWN_PROVIDER_ERROR)),
    }
}

/// A bot as stored: everything but its live state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredBot {
    pub id: String,
    pub name: String,
    pub color: BotColor,
    pub shape: BotShape,
    pub instructions: String,
    pub provider: Provider,
    pub model: String,
    pub account_id: Option<String>,
    pub autonomy: Autonomy,
    pub home_folder: String,
    pub project_folder: Option<String>,
    pub browser: bool,
    pub paused: bool,
    pub can_message: Vec<String>,
    pub limited_until: Option<String>,
    pub created_at: String,
}

impl StoredBot {
    pub fn into_bot(self, state: BotState, setup_reason: Option<String>) -> Bot {
        Bot {
            id: self.id,
            name: self.name,
            color: self.color,
            shape: self.shape,
            instructions: self.instructions,
            provider: self.provider,
            model: self.model,
            account_id: Some(self.account_id),
            effective_account_id: None,
            using_fallback: None,
            autonomy: self.autonomy,
            home_folder: self.home_folder,
            project_folder: self.project_folder,
            browser: self.browser,
            paused: self.paused,
            can_message: self.can_message,
            state,
            setup_reason,
            limited_until: self.limited_until,
            created_at: self.created_at,
        }
    }
}

/// What decides a bot's state (`botStateOf` in `runner.ts`).
pub struct BotStatus {
    pub signed_in: bool,
    pub setup_reason: Option<String>,
    pub paused: bool,
    pub limited_until: Option<String>,
    pub waiting: bool,
    pub busy: bool,
}

/// `now` and `limited_until` are ISO times, which compare as text.
pub fn bot_state_of(status: &BotStatus, now: &str) -> BotState {
    if !status.signed_in || status.setup_reason.is_some() {
        BotState::NeedsSetup
    } else if status.paused {
        BotState::Paused
    } else if status
        .limited_until
        .as_deref()
        .is_some_and(|until| until > now)
    {
        BotState::Limited
    } else if status.waiting {
        BotState::Waiting
    } else if status.busy {
        BotState::Working
    } else {
        BotState::Idle
    }
}

fn bad_params(message: &str) -> RpcError {
    RpcError::new(ErrorCode::BadParams, message)
}

/// An enum's wire name, as stored.
pub(crate) fn text<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .expect("enums serialize")
        .as_str()
        .expect("enums serialize as text")
        .to_owned()
}

pub(crate) fn from_text<T: DeserializeOwned>(row: &Row<'_>, column: usize) -> rusqlite::Result<T> {
    let value: String = row.get(column)?;
    serde_json::from_value(serde_json::Value::String(value)).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

fn read_bot(row: &Row<'_>) -> rusqlite::Result<StoredBot> {
    Ok(StoredBot {
        id: row.get(0)?,
        name: row.get(1)?,
        color: from_text(row, 2)?,
        shape: from_text(row, 3)?,
        instructions: row.get(4)?,
        provider: from_text(row, 5)?,
        model: row.get(6)?,
        account_id: row.get(7)?,
        autonomy: from_text(row, 8)?,
        home_folder: row.get(9)?,
        project_folder: row.get(10)?,
        browser: row.get::<_, i64>(11)? == 1,
        paused: row.get::<_, i64>(12)? == 1,
        can_message: Vec::new(),
        limited_until: row.get(13)?,
        created_at: row.get(14)?,
    })
}

pub fn get_stored_bot(db: &Connection, id: &str) -> Result<StoredBot, RpcError> {
    let bot = db
        .query_row(
            "SELECT id, name, color, shape, instructions, provider, model, account_id, autonomy, home_folder, project_folder, browser, paused,
                    limited_until, created_at FROM bots WHERE id = ?1",
            [id],
            read_bot,
        )
        .optional()?
        .ok_or_else(|| RpcError::new(ErrorCode::NotFound, "No such agent"))?;
    let mut links =
        db.prepare("SELECT target_bot_id FROM bot_links WHERE bot_id = ?1 ORDER BY target_bot_id")?;
    let can_message = links
        .query_map([id], |row| row.get(0))?
        .collect::<Result<Vec<String>, _>>()?;
    Ok(StoredBot { can_message, ..bot })
}

pub fn list_stored_bots(db: &Connection) -> Result<Vec<StoredBot>, RpcError> {
    let mut statement = db.prepare("SELECT id FROM bots ORDER BY created_at, rowid")?;
    let ids = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    ids.iter().map(|id| get_stored_bot(db, id)).collect()
}

/// What a new agent's autonomy is when the request names none: "Own folder" on Windows; "Always ask" on a Mac, whose
/// agents run under the person's own account (no worker isolation yet; plan M3, L2).
pub fn default_autonomy() -> Autonomy {
    default_autonomy_on(cfg!(target_os = "macos"))
}

/// [`default_autonomy`] for a platform, so both are tested wherever the tests run.
pub fn default_autonomy_on(macos: bool) -> Autonomy {
    if macos {
        Autonomy::Ask
    } else {
        Autonomy::Folder
    }
}

/// Refused on create and update, and again when the agent starts (`providers/acp.rs`).
pub(crate) const ANTIGRAVITY_FULL_ONLY: &str = "Antigravity can only run on Full auto. Change this agent's autonomy or choose another provider.";

fn check_autonomy(provider: Provider, autonomy: Autonomy) -> Result<(), RpcError> {
    if provider == Provider::Antigravity && autonomy != Autonomy::Full {
        return Err(bad_params(ANTIGRAVITY_FULL_ONLY));
    }
    Ok(())
}

/// Makes the home folder with `notes.md` and an `inbox`, then the row, its chat and its links in one transaction.
pub fn create_bot(
    db: &Connection,
    bots_dir: &Path,
    input: &BotInput,
) -> Result<StoredBot, RpcError> {
    let provider_text = known_provider_text(input.provider)?;
    check_autonomy(
        input.provider,
        input.autonomy.unwrap_or_else(default_autonomy),
    )?;
    assert_name_free(db, &input.name, None)?;
    let account_id = account_pin(db, input.provider, input.account_id.clone().flatten())?;
    let project_folder = check_project_folder(input.project_folder.clone().flatten(), bots_dir)?;
    let id = new_id();
    let home = bots_dir.join(&id);
    fs::create_dir_all(home.join("inbox"))?;
    fs::write(home.join("notes.md"), format!("# {}'s notes\n", input.name))?;
    let stored = (|| -> Result<(), RpcError> {
        let transaction = db.unchecked_transaction()?;
        transaction.execute(
            "INSERT INTO bots (id, name, color, shape, instructions, provider, model, account_id, autonomy, home_folder, project_folder, browser, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                id,
                input.name,
                text(&input.color),
                text(&input.shape),
                input.instructions,
                provider_text,
                input.model,
                account_id,
                text(&input.autonomy.unwrap_or_else(default_autonomy)),
                home.to_string_lossy(),
                project_folder,
                input.browser.unwrap_or(false),
                now_iso(),
            ],
        )?;
        transaction.execute(
            "INSERT INTO conversations (id, kind, bot_id) VALUES (?1, 'bot', ?1)",
            [&id],
        )?;
        set_links(
            &transaction,
            &id,
            input.can_message.as_deref().unwrap_or_default(),
        )?;
        transaction.commit()?;
        Ok(())
    })();
    if let Err(error) = stored {
        let _ = fs::remove_dir_all(&home);
        return Err(error);
    }
    get_stored_bot(db, &id)
}

fn home_parent(bot: &StoredBot) -> &Path {
    Path::new(&bot.home_folder)
        .parent()
        .unwrap_or(Path::new(&bot.home_folder))
}

/// Changes only the patched fields. A new provider or account clears the old limit; a new provider drops the saved
/// "Always allow" rules, which are in the old CLI's format.
pub fn update_bot(db: &Connection, id: &str, patch: &BotPatch) -> Result<StoredBot, RpcError> {
    let bot = get_stored_bot(db, id)?;
    validate_bot_patch(db, &bot, patch)?;
    let project_folder = match &patch.project_folder {
        None => bot.project_folder.clone(),
        Some(folder) => check_project_folder(folder.clone(), home_parent(&bot))?,
    };
    if bot.provider == Provider::Unknown
        && (patch.provider.is_some() || patch.model.is_some() || patch.account_id.is_some())
    {
        return Err(bad_params(UNKNOWN_PROVIDER_ERROR));
    }
    let provider = patch.provider.unwrap_or(bot.provider);
    if let Some(requested) = patch.provider {
        known_provider_text(requested)?;
    }
    let account_id = if patch.account_id.is_some() || provider != bot.provider {
        account_pin(db, provider, patch.account_id.clone().flatten())?
    } else {
        bot.account_id.clone()
    };
    let limited_until = if account_id != bot.account_id || provider != bot.provider {
        None
    } else {
        bot.limited_until.clone()
    };
    let transaction = db.unchecked_transaction()?;
    match patch.provider {
        Some(requested) => {
            let provider_text = known_provider_text(requested)?;
            transaction.execute(
                "UPDATE bots SET name = ?1, color = ?2, shape = ?3, instructions = ?4, provider = ?5, model = ?6, account_id = ?7, autonomy = ?8,
                 project_folder = ?9, browser = ?10, limited_until = ?11 WHERE id = ?12",
                params![
                    patch.name.as_ref().unwrap_or(&bot.name),
                    text(&patch.color.unwrap_or(bot.color)),
                    text(&patch.shape.unwrap_or(bot.shape)),
                    patch.instructions.as_ref().unwrap_or(&bot.instructions),
                    provider_text,
                    patch.model.as_ref().unwrap_or(&bot.model),
                    account_id,
                    text(&patch.autonomy.unwrap_or(bot.autonomy)),
                    project_folder,
                    patch.browser.unwrap_or(bot.browser),
                    limited_until,
                    id,
                ],
            )?;
        }
        None => {
            transaction.execute(
                "UPDATE bots SET name = ?1, color = ?2, shape = ?3, instructions = ?4, model = ?5, account_id = ?6, autonomy = ?7,
                 project_folder = ?8, browser = ?9, limited_until = ?10 WHERE id = ?11",
                params![
                    patch.name.as_ref().unwrap_or(&bot.name),
                    text(&patch.color.unwrap_or(bot.color)),
                    text(&patch.shape.unwrap_or(bot.shape)),
                    patch.instructions.as_ref().unwrap_or(&bot.instructions),
                    patch.model.as_ref().unwrap_or(&bot.model),
                    account_id,
                    text(&patch.autonomy.unwrap_or(bot.autonomy)),
                    project_folder,
                    patch.browser.unwrap_or(bot.browser),
                    limited_until,
                    id,
                ],
            )?;
        }
    }
    if let Some(targets) = &patch.can_message {
        set_links(&transaction, id, targets)?;
    }
    if provider != bot.provider {
        transaction.execute("DELETE FROM allow_rules WHERE bot_id = ?1", [id])?;
    }
    transaction.commit()?;
    get_stored_bot(db, id)
}

pub fn validate_bot_patch(
    db: &Connection,
    bot: &StoredBot,
    patch: &BotPatch,
) -> Result<(), RpcError> {
    if let Some(provider) = patch.provider {
        known_provider_text(provider)?;
    }
    if bot.provider == Provider::Unknown
        && (patch.provider.is_some() || patch.model.is_some() || patch.account_id.is_some())
    {
        return Err(bad_params(UNKNOWN_PROVIDER_ERROR));
    }
    if patch
        .provider
        .is_some_and(|provider| provider != bot.provider)
        && patch.model.is_none()
    {
        return Err(bad_params("A model is required when changing provider"));
    }
    if patch.provider.is_some() || patch.autonomy.is_some() {
        check_autonomy(
            patch.provider.unwrap_or(bot.provider),
            patch.autonomy.unwrap_or(bot.autonomy),
        )?;
    }
    if let Some(name) = &patch.name {
        assert_name_free(db, name, Some(&bot.id))?;
    }
    if let Some(folder) = &patch.project_folder {
        check_project_folder(folder.clone(), home_parent(bot))?;
    }
    if let Some(targets) = &patch.can_message {
        validate_links(db, &bot.id, targets)?;
    }
    if patch.account_id.is_some() || patch.provider.is_some() {
        account_pin(
            db,
            patch.provider.unwrap_or(bot.provider),
            patch.account_id.clone().flatten(),
        )?;
    }
    Ok(())
}

/// The requested account, or the provider's default account when none is requested.
fn account_pin(
    db: &Connection,
    provider: Provider,
    requested: Option<String>,
) -> Result<Option<String>, RpcError> {
    let provider_text = known_provider_text(provider)?;
    let read = |row: &Row<'_>| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?));
    let row = match &requested {
        None => db
            .query_row(
                "SELECT id, provider FROM accounts WHERE provider = ?1 AND deleted_at IS NULL ORDER BY is_default DESC, created_at, id LIMIT 1",
                [provider_text],
                read,
            )
            .optional()?,
        Some(id) => db.query_row("SELECT id, provider FROM accounts WHERE id = ?1 AND deleted_at IS NULL", [id], read).optional()?,
    };
    let Some((id, account_provider)) = row else {
        if requested.is_some() {
            return Err(bad_params("Choose an existing account for this provider."));
        }
        return Ok(None); // Legacy unit fixtures can have no accounts; the daemon makes them before creating bots.
    };
    if account_provider != provider_text {
        return Err(bad_params("The account must use the agent's provider."));
    }
    Ok(Some(id))
}

/// `rmSync(..., { maxRetries: 5, retryDelay: 200 })`: Windows briefly locks files that an indexer or antivirus opens.
fn remove_with_retries(folder: &Path) -> std::io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::remove_dir_all(folder) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound && attempt < 5 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(200 * attempt));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            result => return result,
        }
    }
}

/// Deletes the bot, its chat and its home folder. An attached project folder is never touched.
pub fn delete_bot(db: &Connection, id: &str) -> Result<(), RpcError> {
    let bot = get_stored_bot(db, id)?;
    let home = PathBuf::from(&bot.home_folder);
    let removed = PathBuf::from(format!("{}.deleting-{}", bot.home_folder, new_id()));
    let had_folder = home.exists();
    // A locked folder must fail before any of its contents are removed.
    if had_folder && fs::rename(&home, &removed).is_err() {
        return Err(RpcError::new(ErrorCode::Busy, "The agent folder is busy"));
    }
    if let Err(error) = db.execute("DELETE FROM bots WHERE id = ?1", [id]) {
        if had_folder {
            let _ = fs::rename(&removed, &home);
        }
        return Err(error.into());
    }
    // The bot is deleted. Never restore a folder after a partial recursive removal; the next sweep retries it.
    if had_folder && let Err(error) = remove_with_retries(&removed) {
        eprintln!("Could not finish removing a deleted bot folder. {error}");
    }
    Ok(())
}

static LEFTOVER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^([a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12})\.deleting-[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$")
        .unwrap()
});

/// A path for comparing: absolute, and lowercase because Windows paths ignore case.
fn path_key(path: &Path) -> String {
    std::path::absolute(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_lowercase()
}

/// Retries folders left behind after a committed deletion. A crash before the row was deleted can leave the same rename
/// behind, so a live bot's folder is never removed.
pub fn sweep_deleted_bot_folders(db: &Connection, bots_dir: &Path) {
    if !bots_dir.exists() {
        return;
    }
    if let Err(error) = sweep(db, bots_dir) {
        eprintln!("Could not check for deleted bot folders. {error}");
    }
}

fn sweep(db: &Connection, bots_dir: &Path) -> Result<(), RpcError> {
    let mut statement = db.prepare("SELECT id, home_folder FROM bots")?;
    let live = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let ids: HashSet<String> = live.iter().map(|(id, _)| id.to_lowercase()).collect();
    let homes: Vec<String> = live
        .iter()
        .map(|(_, home)| path_key(Path::new(home)))
        .collect();
    for entry in fs::read_dir(bots_dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(owner) = LEFTOVER
            .captures(&name)
            .map(|found| found[1].to_lowercase())
        else {
            continue;
        };
        // Directory links are not deletion leftovers, and removing a real folder unlinks nested junctions without
        // following them.
        if !entry.file_type()?.is_dir() || ids.contains(&owner) {
            continue;
        }
        let folder = bots_dir.join(&name);
        let candidate = path_key(&folder);
        if homes.iter().any(|home| {
            *home == candidate
                || home.starts_with(&format!("{candidate}{}", std::path::MAIN_SEPARATOR))
        }) {
            continue;
        }
        if let Err(error) = remove_with_retries(&folder) {
            eprintln!("Could not finish removing a deleted bot folder. {error}");
        }
    }
    Ok(())
}

pub fn set_paused(db: &Connection, id: &str, paused: bool) -> Result<(), RpcError> {
    get_stored_bot(db, id)?;
    db.execute(
        "UPDATE bots SET paused = ?1 WHERE id = ?2",
        params![paused, id],
    )?;
    Ok(())
}

pub fn set_limited_until(db: &Connection, id: &str, until: Option<&str>) -> Result<(), RpcError> {
    db.execute(
        "UPDATE bots SET limited_until = ?1 WHERE id = ?2",
        params![until, id],
    )?;
    Ok(())
}

/// The bot's standing instructions, appended to the CLI's own system prompt.
pub fn bot_prompt(bot: &StoredBot) -> String {
    let project = bot
        .project_folder
        .as_ref()
        .map(|folder| format!(" You work in the project folder {folder}."))
        .unwrap_or_default();
    let mut lines = vec![
        format!("You are {}, one of the bots a person runs in Tjommie on their own computer.", bot.name),
        format!("Your home folder is {}.{project}", bot.home_folder),
        "Keep notes.md in your home folder up to date with the person's preferences, important facts and short summaries of finished work, and read it when a new session starts.".to_owned(),
        "Files the person attaches are copied into the inbox folder inside your home folder.".to_owned(),
        "Tjommie's tools: list_bots shows the bots you may ask for help; message_bot sends one a request, and its answer arrives later as a new message, so don't wait for it; share_file shows the person a file; add_routine proposes work on a schedule; ask_user asks the person a question with answers to tap.".to_owned(),
        "When you need the person to choose before you can go on, use ask_user instead of listing the choices in your reply.".to_owned(),
        "Call share_file for each file you create or deliver so the person can preview and download it. A file path in chat alone does not deliver the file.".to_owned(),
    ];
    if bot.browser {
        lines.push("Your browser tools share a browser with the person through the browser panel in Tjommie. Sites they sign in to there stay signed in. When they take over, ask them to choose Return to agent when finished. The panel has no native file picker; after they resume, use browser_file_upload to supply files or paths: [] to cancel a pending file chooser. Never open a separate browser window or use their personal browser profile.".to_owned());
    }
    let instructions = bot.instructions.trim();
    lines.extend([
        "Reply in plain, friendly language, and keep replies short unless the person asks for detail.".to_owned(),
        String::new(),
        "What the person wants from you:".to_owned(),
        if instructions.is_empty() { "No instructions yet. Ask what they need.".to_owned() } else { instructions.to_owned() },
    ]);
    lines.join("\n")
}

/// ponytail: SQLite lower() folds ASCII only, so "Ñame" and "ñame" count as different names (as in bots.ts).
fn assert_name_free(db: &Connection, name: &str, except: Option<&str>) -> Result<(), RpcError> {
    let taken = db
        .query_row(
            "SELECT id FROM bots WHERE lower(name) = lower(?1) AND id IS NOT ?2",
            params![name, except],
            |_| Ok(()),
        )
        .optional()?;
    match taken {
        Some(()) => Err(RpcError::new(
            ErrorCode::NameTaken,
            format!("There's already an agent called {name}"),
        )),
        None => Ok(()),
    }
}

/// At or inside `base`, comparing whole path parts without regard to case, as `path.relative` does on Windows.
fn at_or_inside(base: &Path, target: &Path) -> bool {
    let parts = |path: &Path| {
        path.components()
            .map(|part| part.as_os_str().to_string_lossy().to_lowercase())
            .collect::<Vec<_>>()
    };
    parts(target).starts_with(&parts(base))
}

/// An existing absolute folder outside the managed bots folder that doesn't contain the data root, checked by its
/// configured path and by its real path, so junction aliases count too.
fn check_project_folder(
    folder: Option<String>,
    bots_dir: &Path,
) -> Result<Option<String>, RpcError> {
    let Some(folder) = folder else {
        return Ok(None);
    };
    let path = Path::new(&folder);
    if !path.is_absolute() || !path.is_dir() {
        return Err(bad_params("The project folder must be an existing folder"));
    }
    let real = fs::canonicalize(path)?;
    let managed = at_or_inside(&std::path::absolute(bots_dir)?, &std::path::absolute(path)?)
        || (bots_dir.exists() && at_or_inside(&fs::canonicalize(bots_dir)?, &real));
    if managed {
        return Err(bad_params(
            "The project folder must be outside the managed agents folder",
        ));
    }
    let data_root = bots_dir.parent().unwrap_or(bots_dir);
    if at_or_inside(
        &std::path::absolute(path)?,
        &std::path::absolute(data_root)?,
    ) || at_or_inside(&real, &fs::canonicalize(data_root)?)
    {
        return Err(bad_params(
            "Pick a folder that doesn't contain Tjommie's own data folder.",
        ));
    }
    Ok(Some(folder))
}

/// Each target once, in the order given.
fn unique(targets: &[String]) -> Vec<&String> {
    let mut seen = HashSet::new();
    targets
        .iter()
        .filter(|target| seen.insert(*target))
        .collect()
}

fn set_links(db: &Connection, bot_id: &str, targets: &[String]) -> Result<(), RpcError> {
    validate_links(db, bot_id, targets)?;
    db.execute("DELETE FROM bot_links WHERE bot_id = ?1", [bot_id])?;
    for target in unique(targets) {
        db.execute(
            "INSERT INTO bot_links (bot_id, target_bot_id) VALUES (?1, ?2)",
            [bot_id, target],
        )?;
    }
    Ok(())
}

fn validate_links(db: &Connection, bot_id: &str, targets: &[String]) -> Result<(), RpcError> {
    for target in unique(targets) {
        if target == bot_id {
            return Err(bad_params("An agent can't message itself"));
        }
        if db
            .query_row("SELECT 1 FROM bots WHERE id = ?1", [target], |_| Ok(()))
            .optional()?
            .is_none()
        {
            return Err(RpcError::new(
                ErrorCode::NotFound,
                "Can message: no such agent",
            ));
        }
    }
    Ok(())
}

/// Bot settings shows the start of the bot's own notes: the first 4000 UTF-16 units, as `slice(0, 4000)` keeps.
fn notes_preview(home: &str) -> String {
    let Ok(bytes) = fs::read(Path::new(home).join("notes.md")) else {
        return String::new();
    };
    let mut units = 0;
    String::from_utf8_lossy(&bytes)
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= 4000
        })
        .collect()
}

/// The `bots.*` methods. Steps that need later tasks are noted where they go (daemon.ts:437-550).
/// A bot being deleted: only one deletion of it at a time. Dropping this ends it, on every path out.
struct Deleting {
    ids: Arc<Mutex<HashSet<String>>>,
    id: String,
}

impl Drop for Deleting {
    fn drop(&mut self) {
        self.ids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}

/// A bot whose provider or account is changing: the runner holds its work until this is dropped (`switchingBots`).
struct Switching {
    ids: Arc<Mutex<HashSet<String>>>,
    id: String,
}

impl Drop for Switching {
    fn drop(&mut self) {
        self.ids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}

fn already_changing() -> RpcError {
    RpcError::new(
        ErrorCode::Busy,
        "This agent is already changing provider. Try again shortly.",
    )
}

/// The set is a leaf lock, taken after the database everywhere else (the runner's `is_held`, the projects'
/// `bot_available`). So nothing here may take the database, or anything else, while it is locked: a handler that held the
/// set across a database call would lock against them, and freeze the daemon.
impl Switching {
    /// `switchingBots.has(id)`.
    fn is_changing(ids: &Mutex<HashSet<String>>, id: &str) -> bool {
        ids.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(id)
    }

    /// `switchingBots.add(id)`; Busy when another change got in after `is_changing` was asked.
    fn begin(ids: &Arc<Mutex<HashSet<String>>>, id: &str) -> Result<Switching, RpcError> {
        let added = ids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.to_owned());
        if !added {
            return Err(already_changing());
        }
        Ok(Switching {
            ids: ids.clone(),
            id: id.to_owned(),
        })
    }
}

fn provider_error(error: ProviderError) -> RpcError {
    RpcError::new(ErrorCode::Internal, error.message())
}

/// `waitForBotClose`: a bot that won't close in time is busy, not stuck.
const CLOSE_WAIT: Duration = Duration::from_secs(15);

pub fn register(handlers: Handlers, context: &Context) -> Handlers {
    // Shared with the project services, which refuse a bot being deleted (`deletionRequests`).
    let deleting = context.late.deleting.clone();
    let (list, create, update, delete, pause, show, notes) = (
        context.clone(),
        context.clone(),
        context.clone(),
        context.clone(),
        context.clone(),
        context.clone(),
        context.clone(),
    );
    handlers
        .on::<method::BotsList, _>(move |_, _| {
            let bots = list.with_db(|db| {
                Ok(list_stored_bots(db)?
                    .into_iter()
                    .map(|bot| list.bot_view.to_bot(db, bot))
                    .collect::<Vec<_>>())
            });
            async move { bots }
        })
        .on::<method::BotsCreate, _>(move |input, _| {
            let prefix = (|| {
                create.with_db(|db| {
                    let requested = input.account_id.clone().flatten();
                    create
                        .accounts
                        .check_available(db, input.provider, requested.as_deref())
                })?;
                Ok::<_, RpcError>(create.with_db(|db| create_bot(db, &create.bots_dir, &input)))
            })();
            let create = create.clone();
            async move {
                let made = prefix?;
                // `refreshProtection(true)` runs whether or not the bot was made, and a failure of the pass is
                // what's reported then (`daemon.ts:442-445`).
                create.accounts.protect(true, None).await?;
                if let Some(runner) = create.late.runner.get() {
                    runner.setup_changed();
                }
                let stored = made?;
                let bot = create.with_db(|db| Ok(create.bot_view.to_bot(db, stored)))?;
                create.events.send(Event::BotUpdated(bot.clone()));
                Ok::<_, RpcError>(bot)
            }
        })
        .on::<method::BotsUpdate, _>(move |params, _| {
            let prefix = (|| {
                if let Some(m5) = update.late.m5.get()
                    && update.with_db(|db| m5.tasks.bot_busy(db, &params.id))?
                {
                    return Err(RpcError::new(
                        ErrorCode::Busy,
                        "Stop this agent's project task or check before changing its settings.",
                    ));
                }
                let (before, patch) = (
                    update.with_db(|db| get_stored_bot(db, &params.id))?,
                    &params.patch,
                );
                let provider_changed = patch
                    .provider
                    .is_some_and(|provider| provider != before.provider);
                let account_changed = patch
                    .account_id
                    .as_ref()
                    .is_some_and(|account| *account != before.account_id);
                let identity_changed = provider_changed || account_changed;
                let mut switching = None;
                if identity_changed {
                    let kept = if provider_changed {
                        None
                    } else {
                        before.account_id.clone()
                    };
                    let requested = patch.account_id.clone().flatten().or(kept);
                    let provider = patch.provider.unwrap_or(before.provider);
                    update.with_db(|db| {
                        update
                            .accounts
                            .check_available(db, provider, requested.as_deref())
                    })?;
                    // `daemon.ts:458-460`'s check, validate, add, with the set locked only inside each helper: it is
                    // never held across `with_db` (see `Switching`).
                    let ids = &update.late.switching;
                    if Switching::is_changing(ids, &params.id) {
                        return Err(already_changing());
                    }
                    update.with_db(|db| validate_bot_patch(db, &before, patch))?;
                    switching = Some(Switching::begin(ids, &params.id)?);
                }
                Ok::<_, RpcError>((before, switching))
            })();
            let update = update.clone();
            async move {
                let (before, switching) = prefix?;
                let identity_changed = switching.is_some();
                let runner = update.late.runner.get().cloned();
                let provider_changed = params
                    .patch
                    .provider
                    .is_some_and(|provider| provider != before.provider);
                let mut pass_attempted = false;
                let changed = async {
                    if identity_changed && let Some(runner) = &runner {
                        runner.stop(&params.id).await.map_err(provider_error)?;
                        runner.bot_changed(&params.id, true)?;
                    }
                    if provider_changed {
                        // The pass sees the new provider before it is saved (`daemon.ts:469-473`).
                        pass_attempted = true;
                        let over = BotHome {
                            id: params.id.clone(),
                            home_folder: PathBuf::from(&before.home_folder),
                            provider: params.patch.provider.unwrap_or(before.provider),
                        };
                        update.accounts.protect(true, Some(over)).await?;
                        if update.accounts.protection_status() == Protection::CheckFailed {
                            return Err(RpcError::new(
                                ErrorCode::BadState,
                                "Could not update the agent folder protection. Try again after checking Codex's sandbox setup.",
                            ));
                        }
                    }
                    update.with_db(|db| update_bot(db, &params.id, &params.patch))
                }
                .await;
                // The `catch`: a pass that was attempted is run again without the override, and if that fails too its
                // error replaces the original.
                let changed = match changed {
                    Err(error) if provider_changed && pass_attempted => {
                        match update.accounts.protect(true, None).await {
                            Ok(()) => Err(error),
                            Err(refresh) => Err(refresh),
                        }
                    }
                    other => other,
                };
                if identity_changed {
                    drop(switching);
                    if let Some(runner) = &runner {
                        runner.setup_changed();
                    }
                }
                let changed = changed?;
                if !identity_changed && let Some(runner) = &runner {
                    runner.bot_changed(&params.id, false)?;
                }
                let bot = update.with_db(|db| Ok(update.bot_view.to_bot(db, changed.clone())))?;
                let closed = match update.late.m6.get() {
                    Some(m6) if before.browser && !changed.browser => {
                        m6.browser_off(&params.id).await
                    }
                    _ => Ok(()),
                };
                update.events.send(Event::BotUpdated(bot.clone()));
                closed?;
                Ok::<_, RpcError>(bot)
            }
        })
        .on::<method::BotsDelete, _>(move |Id { id }, _| {
            let started = (|| {
                if let Some(m5) = delete.late.m5.get()
                    && delete.with_db(|db| {
                        Ok(m5.projects.bot_in_use(db, &id)? || m5.tasks.bot_busy(db, &id)?)
                    })?
                {
                    return Err(RpcError::new(
                        ErrorCode::Busy,
                        "Remove this agent from its project and finish its task or check before deleting it.",
                    ));
                }
                delete.with_db(|db| get_stored_bot(db, &id))?;
                let mut ids = deleting.lock().unwrap_or_else(PoisonError::into_inner);
                if !ids.insert(id.clone()) {
                    return Err(RpcError::new(
                        ErrorCode::Busy,
                        "The agent is already being deleted. Try again shortly.",
                    ));
                }
                Ok::<_, RpcError>(Deleting {
                    ids: deleting.clone(),
                    id: id.clone(),
                })
            })();
            let delete = delete.clone();
            async move {
                let _deleting = started?;
                let runner = delete.late.runner.get().cloned();
                let m6 = delete.late.m6.get().cloned();
                let m4 = delete.late.m4.get().cloned();
                let removed = async {
                    if let Some(runner) = &runner {
                        let closing = runner.close_for_deletion(&id)?;
                        match tokio::time::timeout(CLOSE_WAIT, closing).await {
                            Ok(closed) => closed.map_err(provider_error)?,
                            Err(_) => {
                                return Err(RpcError::new(
                                    ErrorCode::Busy,
                                    "The agent is taking too long to close. Try deleting it again shortly.",
                                ));
                            }
                        }
                    }
                    if let Some(m6) = &m6 {
                        m6.bot_deleting(&id).await?;
                    }
                    // `team.botDeleting(id)` captures the bot's exchanges here, before the row goes.
                    let handle = match &m4 {
                        Some(m4) => Some(m4.bot_deleting(&id)?),
                        None => None,
                    };
                    delete.with_db(|db| delete_bot(db, &id))?;
                    Ok::<_, RpcError>(handle)
                }
                .await;
                let handle = match removed {
                    Ok(handle) => handle,
                    Err(error) => {
                        if let Some(runner) = &runner {
                            runner.cancel_deletion(&id);
                        }
                        return Err(error);
                    }
                };
                // `team.botDeleted(handle)`: its error is reported after the rest, as `finally` does in `daemon.ts`.
                let deleted = match (&m4, &handle) {
                    (Some(m4), Some(handle)) => m4.bot_deleted(handle),
                    _ => Ok(()),
                };
                if let Some(runner) = &runner {
                    runner.forget(&id);
                }
                if let Some(m6) = &m6
                    && m6.attachments.cleanup().is_err()
                {
                    eprintln!(
                        "Unused shared files could not be removed. Cleanup will retry after restart."
                    );
                }
                delete.events.send(Event::BotDeleted(Id { id }));
                deleted?;
                Ok::<_, RpcError>(Empty {})
            }
        })
        .on::<method::BotsPause, _>(move |params, _| {
            let paused = (|| {
                pause.with_db(|db| set_paused(db, &params.id, params.paused))?;
                if params.paused
                    && let Some(m6) = pause.late.m6.get()
                {
                    m6.bot_paused(&params.id);
                }
                // A paused agent keeps nothing running: its CLI closes, now or when the current turn ends, and takes
                // the commands it moved to the background with it (#71).
                if params.paused
                    && let Some(runner) = pause.late.runner.get()
                {
                    runner.bot_changed(&params.id, false)?;
                }
                let bot = pause.with_db(|db| {
                    let stored = get_stored_bot(db, &params.id)?;
                    Ok(pause.bot_view.to_bot(db, stored))
                })?;
                pause.events.send(Event::BotUpdated(bot.clone()));
                if !params.paused
                    && let Some(runner) = pause.late.runner.get()
                {
                    runner.pump(&params.id);
                }
                Ok::<_, RpcError>(bot)
            })();
            async move { paused }
        })
        .on::<method::BotsShowBrowser, _>(move |Id { id }, _| {
            let checked = show.with_db(|db| get_stored_bot(db, &id)).and_then(|bot| {
                if bot.browser {
                    Ok(())
                } else {
                    Err(bad_params("This agent's browser is off"))
                }
            });
            let m6 = show.late.m6.get().cloned();
            async move {
                checked?;
                match m6 {
                    Some(m6) => {
                        m6.show_browser(&id).await?;
                        Ok(Empty {})
                    }
                    None => Err(RpcError::new(
                        ErrorCode::BadState,
                        "The native browser needs the Tjommie desktop app.",
                    )),
                }
            }
        })
        .on::<method::BotsNotes, _>(move |Id { id }, _| {
            let text = notes
                .with_db(|db| get_stored_bot(db, &id))
                .map(|bot| Notes {
                    text: notes_preview(&bot.home_folder),
                });
            async move { text }
        })
}
