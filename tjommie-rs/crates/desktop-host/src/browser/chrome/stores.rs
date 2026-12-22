//! Which bots have a browser of their own on this Mac, in `browser-stores.json` in the app's data folder. Each has an
//! id that changes when the bot is deleted and comes back, so its new pages are never taken for the old ones.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = "browser-stores.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    store: String,
    live: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    bots: BTreeMap<String, Entry>,
}

/// The bot → id map, saved after every change.
#[derive(Debug)]
pub struct Stores {
    path: PathBuf,
    file: File,
}

impl Stores {
    /// Reads `<folder>/browser-stores.json`. A missing file is an empty map; a damaged one is set aside as
    /// `browser-stores.json.bad` and the map starts empty.
    pub fn load(folder: &Path) -> Self {
        let path = folder.join(FILE_NAME);
        let file = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
                log::warn!("browser stores: {FILE_NAME} is damaged ({error}); starting empty");
                let _ = std::fs::rename(&path, path.with_extension("json.bad"));
                File::default()
            }),
            Err(_) => File::default(),
        };
        Self { path, file }
    }

    /// The bot's id, made (and saved) the first time it is asked for. A deleted bot that comes back gets a new one.
    pub fn store_for(&mut self, bot: &str) -> io::Result<String> {
        if let Some(entry) = self.file.bots.get(bot)
            && entry.live
        {
            return Ok(entry.store.clone());
        }
        let store = uuid::Uuid::new_v4().to_string().to_uppercase();
        self.file.bots.insert(
            bot.to_string(),
            Entry {
                store: store.clone(),
                live: true,
            },
        );
        self.save()?;
        Ok(store)
    }

    /// The bot was deleted: its id is never used again.
    pub fn kill(&mut self, bot: &str) -> io::Result<()> {
        if self.file.bots.remove(bot).is_some() {
            self.save()?;
        }
        Ok(())
    }

    /// The bots that have an id.
    pub fn bots(&self) -> Vec<String> {
        self.file
            .bots
            .iter()
            .filter(|(_, entry)| entry.live)
            .map(|(bot, _)| bot.clone())
            .collect()
    }

    fn save(&self) -> io::Result<()> {
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let bytes = serde_json::to_vec_pretty(&self.file).map_err(io::Error::other)?;
        let temporary = self.path.with_extension("json.tmp");
        std::fs::write(&temporary, bytes)?;
        std::fs::rename(&temporary, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bot_keeps_its_store_across_loads() {
        let folder = tempfile::tempdir().unwrap();
        let mut stores = Stores::load(folder.path());
        let first = stores.store_for("bot-a").unwrap();
        assert_eq!(stores.store_for("bot-a").unwrap(), first);
        assert!(uuid::Uuid::parse_str(&first).is_ok());

        let mut again = Stores::load(folder.path());
        assert_eq!(again.bots(), vec!["bot-a".to_owned()]);
        assert_eq!(again.store_for("bot-a").unwrap(), first);
    }

    #[test]
    fn a_deleted_bot_that_comes_back_gets_a_new_id() {
        let folder = tempfile::tempdir().unwrap();
        let mut stores = Stores::load(folder.path());
        let old = stores.store_for("bot-a").unwrap();
        stores.kill("bot-a").unwrap();
        assert!(Stores::load(folder.path()).bots().is_empty());
        assert_ne!(stores.store_for("bot-a").unwrap(), old);
    }

    #[test]
    fn a_deleted_bot_in_a_file_from_0_9_0_stays_deleted() {
        let folder = tempfile::tempdir().unwrap();
        let file =
            r#"{"bots":{"bot-a":{"store":"A","live":true},"bot-b":{"store":"B","live":false}}}"#;
        std::fs::write(folder.path().join(FILE_NAME), file).unwrap();
        let mut stores = Stores::load(folder.path());
        assert_eq!(stores.bots(), vec!["bot-a".to_owned()]);
        assert_eq!(stores.store_for("bot-a").unwrap(), "A");
        assert_ne!(stores.store_for("bot-b").unwrap(), "B");
    }

    #[test]
    fn a_damaged_file_starts_empty_and_is_set_aside() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join(FILE_NAME), b"{not json").unwrap();
        let stores = Stores::load(folder.path());
        assert!(stores.bots().is_empty());
        assert!(folder.path().join("browser-stores.json.bad").exists());
    }
}
