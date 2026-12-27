//! The player's favourite mods: `favorites.json` in aVIary's data folder.
//!
//! The list is on this computer and works offline and without an account. For mods of the official
//! list the comments service counts it as well, so that everybody sees how many players like a mod.
//! What the service could not be told yet is sent later.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::community::{Community, FavoriteCount, FavoriteCounts};
use crate::config::write_json_atomic;
use crate::error::Result;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Favorite {
    /// Shown when the mod is not in any list anymore.
    pub name: String,
    /// When it was added (ms).
    pub at: i64,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    /// By mod key.
    #[serde(default)]
    mods: BTreeMap<String, Favorite>,
    /// What the service still has to be told: added (true) or taken back (false).
    #[serde(default)]
    unsent: BTreeMap<String, bool>,
}

pub struct Favorites {
    file: PathBuf,
    /// Reading, changing and writing the file is one step.
    saved: Mutex<()>,
    /// One conversation with the service at a time, so that the last click is the last one sent.
    sending: Mutex<()>,
}

impl Favorites {
    pub fn open(home: &Path) -> Self {
        Self {
            file: home.join("favorites.json"),
            saved: Mutex::new(()),
            sending: Mutex::new(()),
        }
    }

    fn load(&self) -> Saved {
        std::fs::read(&self.file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn change(&self, f: impl FnOnce(&mut Saved)) -> Result<Saved> {
        let _one = self.saved.lock().unwrap_or_else(|p| p.into_inner());
        let mut s = self.load();
        f(&mut s);
        write_json_atomic(&self.file, &s)?;
        Ok(s)
    }

    pub fn list(&self) -> BTreeMap<String, Favorite> {
        self.load().mods
    }

    /// Adds or removes a favourite, and gives the new list.
    pub fn set(&self, key: &str, name: &str, on: bool) -> Result<BTreeMap<String, Favorite>> {
        let s = self.change(|s| {
            let had = s.mods.contains_key(key);
            if on && !had {
                let at = chrono::Utc::now().timestamp_millis();
                let name = name.to_string();
                s.mods.insert(key.to_string(), Favorite { name, at });
            } else if !on {
                s.mods.remove(key);
            }
            // Mods of the player's own sources ("source/id") are nobody else's business.
            if on != had && !key.contains('/') {
                s.unsent.insert(key.to_string(), on);
            }
        })?;
        Ok(s.mods)
    }

    /// Tells the service what it does not know yet. Gives the new numbers of those mods.
    /// Stops at the first problem; the rest is sent the next time.
    pub fn send(&self, to: &Community) -> Result<BTreeMap<String, FavoriteCount>> {
        let _one = self.sending.lock().unwrap_or_else(|p| p.into_inner());
        let mut told = BTreeMap::new();
        for (key, on) in self.load().unsent {
            // A click in the meantime: that one has its own turn right behind this.
            if self.load().unsent.get(&key) != Some(&on) {
                continue;
            }
            let count = to.favorite(&key, on)?;
            self.change(|s| {
                if s.unsent.get(&key) == Some(&on) {
                    s.unsent.remove(&key);
                }
            })?;
            told.insert(key, count);
        }
        Ok(told)
    }

    /// The numbers of all mods, with this player's newest clicks sent first and counted in.
    pub fn counts(&self, from: &Community) -> Result<FavoriteCounts> {
        let told = self.send(from).unwrap_or_default();
        let mut all = from.favorites()?;
        for (key, c) in told {
            all.counts.insert(key, c.count);
        }
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::community::tests::service;

    #[test]
    fn keeps_the_list_and_sends_only_what_is_new() {
        let t = tempfile::tempdir().unwrap();
        let f = Favorites::open(t.path());
        let (url, asked) = service(vec![
            (200, r#"{"count":5,"at":10}"#),
            (429, r#"{"error":"slow_down"}"#),
            (200, r#"{"count":2,"at":20}"#),
            (200, r#"{"counts":{"eatme":4,"zoo":1},"at":15}"#),
            (200, r#"{"count":4,"at":30}"#),
        ]);
        let c = Community::at(&url, t.path()).unwrap();
        f.set("eatme", "Eat Me", true).unwrap();
        f.set("src1/own", "Own", true).unwrap();
        // Again does nothing: the date stays.
        let at = f.list()["eatme"].at;
        assert_eq!(f.set("eatme", "Other", true).unwrap()["eatme"].at, at);
        assert_eq!(f.send(&c).unwrap()["eatme"].count, 5);
        assert!(f.send(&c).unwrap().is_empty());
        // Refused: it stays a favourite here, and goes along the next time.
        f.set("zoo", "Zoo", true).unwrap();
        assert!(f.send(&c).is_err());
        assert!(f.list().contains_key("zoo"));
        let all = f.counts(&c).unwrap();
        assert_eq!((all.counts["eatme"], all.counts["zoo"], all.at), (4, 2, 15));
        f.set("eatme", "Eat Me", false).unwrap();
        assert_eq!(f.send(&c).unwrap()["eatme"].count, 4);
        assert_eq!(f.list().keys().collect::<Vec<_>>(), ["src1/own", "zoo"]);
        let asked = asked.lock().unwrap();
        assert!(asked[0].contains("/v1/mods/eatme/favorite") && asked[0].contains("\"on\":true"));
        assert!(asked[4].contains("\"on\":false"));
        assert!(!asked.iter().any(|a| a.contains("own")));
    }

    #[test]
    fn works_without_a_connection() {
        let t = tempfile::tempdir().unwrap();
        let f = Favorites::open(t.path());
        let c = Community::at("http://127.0.0.1:9", t.path()).unwrap();
        f.set("eatme", "Eat Me", true).unwrap();
        assert!(f.counts(&c).is_err());
        // Added and taken back before the service heard of it: it hears the last word.
        f.set("eatme", "Eat Me", false).unwrap();
        assert_eq!(f.load().unsent["eatme"], false);
        assert!(f.list().is_empty());
    }
}
