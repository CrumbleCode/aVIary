//! Keeping installs the same: what is on in one install goes on in another, at the same version, and
//! what is off or gone goes off. Nothing is removed there, so a change can always be turned back.

use std::collections::HashSet;

use serde::Serialize;

use crate::catalog::Catalog;
use crate::engine::{Engine, PlanWarning, Target};
use crate::error::{Error, Result};
use crate::net::Progress;
use crate::state::{InstallState, InstalledMod};

/// Why a mod could not be made the same.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "why", content = "detail", rename_all = "snake_case")]
pub enum Why {
    /// No list has this version (any more), so there is nothing to install it from.
    NotInList,
    /// Known not to work on that build.
    Broken,
    /// Only its own installer can put it in place.
    OwnInstaller,
    /// It cannot be installed on that build.
    Blocked(String),
    /// It gets in the way of this mod.
    Conflict(String),
    /// The install went wrong.
    Failed(String),
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Skipped {
    pub key: String,
    pub name: String,
    #[serde(flatten)]
    pub why: Why,
}

/// What was done to one install.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Matched {
    /// Names of the mods that came in, changed version, or went on or off.
    pub changed: Vec<String>,
    pub skipped: Vec<Skipped>,
}

/// What would be done to one install, by name.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Differences {
    /// Mods that go on: new there, at another version, or off.
    pub on: Vec<String>,
    /// Mods that go off.
    pub off: Vec<String>,
}

/// Mods for one kind of build: what makes it load mods, and what needs that. Every build keeps its own.
fn is_tied(catalog: &Catalog, m: &InstalledMod) -> bool {
    let loader = |id: &str| {
        catalog
            .builds
            .iter()
            .any(|b| b.loader.as_deref() == Some(id))
    };
    loader(&m.key)
        || catalog
            .get(&m.key)
            .is_some_and(|c| c.entry.requires.iter().any(|r| loader(&r.id)))
}

fn wanted<'a>(catalog: &Catalog, from: &'a InstallState) -> Vec<&'a InstalledMod> {
    from.mods
        .values()
        .filter(|m| m.enabled && !is_tied(catalog, m))
        .collect()
}

fn same_there(here: &InstallState, m: &InstalledMod) -> bool {
    here.mods.get(&m.key).is_some_and(|h| {
        // Its own installer decides which version is in, in each game on its own.
        h.enabled && (h.version == m.version || m.installer.is_some())
    })
}

/// Mods that are on in `here` and not in `from`, except what the wanted ones need there.
fn surplus<'a>(
    catalog: &Catalog,
    from: &InstallState,
    here: &'a InstallState,
    leave: &[String],
) -> Vec<&'a InstalledMod> {
    let mut needed: HashSet<&str> = HashSet::new();
    let mut todo: Vec<&str> = wanted(catalog, from)
        .iter()
        .filter_map(|m| here.mods.get(&m.key))
        .map(|m| m.key.as_str())
        .collect();
    while let Some(k) = todo.pop() {
        if needed.insert(k)
            && let Some(m) = here.mods.get(k)
        {
            todo.extend(m.requires.iter().map(String::as_str));
        }
    }
    here.mods
        .values()
        .filter(|m| m.enabled && m.installer.is_none() && !is_tied(catalog, m))
        .filter(|m| !needed.contains(m.key.as_str()) && !leave.contains(&m.key))
        .collect()
}

/// What [`Engine::match_to`] would change in `here`. It does not look at whether each mod can go in.
pub fn differences(
    catalog: &Catalog,
    from: &InstallState,
    here: &InstallState,
    leave: &[String],
) -> Differences {
    Differences {
        on: wanted(catalog, from)
            .into_iter()
            .filter(|m| m.installer.is_none() && !same_there(here, m))
            .map(|m| m.name.clone())
            .collect(),
        off: surplus(catalog, from, here, leave)
            .into_iter()
            .map(|m| m.name.clone())
            .collect(),
    }
}

/// Errors that would meet every next mod as well.
fn stops_all(e: &Error) -> bool {
    matches!(
        e.kind(),
        "game_running" | "cancelled" | "disk_full" | "read_only" | "folder_missing"
    )
}

impl Engine {
    /// Gives `t` the mods that are on in `from`, and switches its other mods off, except `leave`. A mod
    /// that cannot go in there is reported and does not stop the others.
    pub fn match_to(
        &self,
        from: &InstallState,
        t: Target,
        catalog: &Catalog,
        leave: &[String],
        progress: Progress,
    ) -> Result<Matched> {
        let here = self.state(t)?;
        // With every mod off for a moment, the state says nothing about what the player wants.
        if from.safe_mode.is_some() || here.safe_mode.is_some() {
            return Err(Error::Invalid(
                "\"Play without mods\" is on; switch it off first".into(),
            ));
        }
        let mut out = Matched::default();
        let off: Vec<(String, String)> = surplus(catalog, from, &here, leave)
            .into_iter()
            .map(|m| (m.key.clone(), m.name.clone()))
            .collect();
        for (key, name) in off {
            // It may have gone off with one before it.
            if self.state(t)?.mods.get(&key).is_some_and(|m| m.enabled) {
                self.set_enabled(t, &key, false, true, &[])?;
            }
            out.changed.push(name);
        }
        for m in wanted(catalog, from) {
            // Read again each time: a mod before it may have brought this one along.
            if same_there(&self.state(t)?, m) {
                continue;
            }
            let skip = match self.bring(from, t, catalog, m, progress) {
                Ok(None) => {
                    out.changed.push(m.name.clone());
                    continue;
                }
                Ok(Some(why)) => why,
                Err(e) if stops_all(&e) => return Err(e),
                Err(e) => Why::Failed(crate::paths::redact(&e.to_string())),
            };
            out.skipped.push(Skipped {
                key: m.key.clone(),
                name: m.name.clone(),
                why: skip,
            });
        }
        Ok(out)
    }

    /// Puts one mod in `t` as it is in `from`; says why when it cannot.
    fn bring(
        &self,
        from: &InstallState,
        t: Target,
        catalog: &Catalog,
        m: &InstalledMod,
        progress: Progress,
    ) -> Result<Option<Why>> {
        if m.installer.is_some() {
            return Ok(Some(Why::OwnInstaller));
        }
        let listed = catalog
            .get(&m.key)
            .is_some_and(|cm| cm.entry.version(&m.version).is_some());
        if listed {
            let plan = self.plan_install(t, catalog, &m.key, Some(&m.version))?;
            if let Some(why) = plan.blocked {
                return Ok(Some(Why::Blocked(why)));
            }
            if plan
                .warnings
                .iter()
                .any(|w| matches!(w, PlanWarning::Broken { .. }))
            {
                return Ok(Some(Why::Broken));
            }
            if let Some(c) = plan.conflicts.first() {
                return Ok(Some(Why::Conflict(c.other_name.clone())));
            }
            // Extensions are mods of their own: they come when they are on in the other install too.
            let steps: Vec<_> = plan
                .steps
                .into_iter()
                .filter(|s| s.extension_of.is_none())
                .collect();
            self.apply(t, catalog, &steps, &[], progress)?;
        } else if self
            .state(t)?
            .mods
            .get(&m.key)
            .is_none_or(|h| h.version != m.version)
        {
            return Ok(Some(Why::NotInList));
        }
        // An update leaves a mod that was off as it was.
        if self.state(t)?.mods.get(&m.key).is_some_and(|h| !h.enabled) {
            self.set_enabled(t, &m.key, true, false, &[])?;
        }
        // Whether updates are offered for it goes along: the version was not chosen here.
        let pinned = from.pinned.contains(&m.key);
        if self.state(t)?.pinned.contains(&m.key) != pinned {
            self.set_pinned(t, &m.key, pinned)?;
        }
        Ok(None)
    }
}
