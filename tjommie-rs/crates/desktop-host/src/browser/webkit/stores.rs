//! Which WebKit data store belongs to which bot (plan B1 "Stores"). Each bot gets a UUID, kept in
//! `browser-stores.json` in the app's data folder; the helper opens `WKWebsiteDataStore(forIdentifier:)` with it.
//!
//! Deleting a bot clears its store's data at once and marks the UUID dead. The store itself can only be removed by a
//! helper that has not used it yet, so the next helper removes every store whose UUID is not live before it opens a
//! page (`ToHelper::Hello::live_stores`), and the dead entries are dropped once it reported them gone.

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

/// The bot → store map, saved after every change.
#[derive(Debug)]
pub struct Stores {
    path: PathBuf,
    file: File,
}

impl Stores {
    /// Reads `<folder>/browser-stores.json`. A missing file is an empty map; a damaged one is set aside as
    /// `browser-stores.json.bad` and the map starts empty (every old store is then stray and removed).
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

    /// The bot's store, made (and saved) the first time it is asked for. A deleted bot that comes back gets a new one.
    pub fn store_for(&mut self, bot: &str) -> io::Result<String> {
        if let Some(entry) = self.file.bots.get(bot)
            && entry.live
        {
            return Ok(entry.store.clone());
        }
        let store = uuid::Uuid::new_v4().to_string().to_uppercase();
        let dead = self.file.bots.insert(
            bot.to_string(),
            Entry {
                store: store.clone(),
                live: true,
            },
        );
        if let Some(dead) = dead {
            // The old store has to be remembered as dead until a helper removed it.
            self.file.bots.insert(
                format!("{bot}#dead#{}", dead.store),
                Entry {
                    store: dead.store,
                    live: false,
                },
            );
        }
        self.save()?;
        Ok(store)
    }

    /// Marks the bot's store dead and answers it, so its data can be cleared now.
    pub fn kill(&mut self, bot: &str) -> io::Result<Option<String>> {
        let Some(entry) = self.file.bots.get_mut(bot) else {
            return Ok(None);
        };
        if !entry.live {
            return Ok(None);
        }
        entry.live = false;
        let store = entry.store.clone();
        self.save()?;
        Ok(Some(store))
    }

    /// The bots that have a live store.
    pub fn bots(&self) -> Vec<String> {
        self.file
            .bots
            .iter()
            .filter(|(_, entry)| entry.live)
            .map(|(bot, _)| bot.clone())
            .collect()
    }

    /// Every store still in use.
    pub fn live(&self) -> Vec<String> {
        self.file
            .bots
            .values()
            .filter(|entry| entry.live)
            .map(|entry| entry.store.clone())
            .collect()
    }

    /// Of the stores a helper found on disk, those no live bot owns: the helper removes them.
    pub fn strays(&self, on_disk: &[String]) -> Vec<String> {
        let live = self.live();
        on_disk
            .iter()
            .filter(|store| !live.iter().any(|kept| kept.eq_ignore_ascii_case(store)))
            .cloned()
            .collect()
    }

    /// A helper removed the dead stores: forget them.
    pub fn forget_dead(&mut self) -> io::Result<()> {
        let before = self.file.bots.len();
        self.file.bots.retain(|_, entry| entry.live);
        if self.file.bots.len() != before {
            self.save()?;
        }
        Ok(())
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

        let again = Stores::load(folder.path());
        assert_eq!(again.live(), vec![first]);
        assert_eq!(again.bots(), vec!["bot-a".to_owned()]);
    }

    #[test]
    fn a_deleted_bot_is_dead_until_a_helper_removed_its_store() {
        let folder = tempfile::tempdir().unwrap();
        let mut stores = Stores::load(folder.path());
        let a = stores.store_for("bot-a").unwrap();
        let b = stores.store_for("bot-b").unwrap();

        assert_eq!(stores.kill("bot-a").unwrap(), Some(a.clone()));
        assert_eq!(stores.kill("bot-a").unwrap(), None, "already dead");
        assert_eq!(stores.live(), vec![b.clone()]);

        let on_disk = vec![a.to_lowercase(), b.clone(), "0000-STRAY".to_string()];
        assert_eq!(
            stores.strays(&on_disk),
            vec![a.to_lowercase(), "0000-STRAY".to_string()]
        );

        stores.forget_dead().unwrap();
        let reloaded = Stores::load(folder.path());
        assert_eq!(reloaded.file.bots.len(), 1);
    }

    #[test]
    fn a_bot_that_comes_back_gets_a_new_store_and_the_old_one_stays_dead() {
        let folder = tempfile::tempdir().unwrap();
        let mut stores = Stores::load(folder.path());
        let old = stores.store_for("bot-a").unwrap();
        stores.kill("bot-a").unwrap();
        let new = stores.store_for("bot-a").unwrap();
        assert_ne!(old, new);
        assert_eq!(stores.live(), vec![new]);
        assert_eq!(stores.strays(std::slice::from_ref(&old)), vec![old]);
    }

    #[test]
    fn a_damaged_file_starts_empty_and_is_set_aside() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join(FILE_NAME), b"{not json").unwrap();
        let stores = Stores::load(folder.path());
        assert!(stores.live().is_empty());
        assert!(folder.path().join("browser-stores.json.bad").exists());
    }
}
