//! The operations: install, switch on/off, update, roll back, uninstall, manually placed files, safe mode
//! and repair. Every change to a build folder runs inside one journaled transaction (`tx`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use serde::{Deserialize, Serialize};

use crate::catalog::{Catalog, CatalogMod, Trust};
use crate::compat::Fit;
use crate::config::Install;
use crate::crypto::sha256_file;
use crate::error::{Error, Result};
use crate::guess::PROXY_NAMES;
use crate::library::{self, Item};
use crate::model::{BuildDef, ModKind, ModVersion, Requirement, compare_versions, localized};
use crate::net::{Cancel, Http, Progress};
use crate::paths::{DataDirs, RootToken, Roots, TokenPath};
use crate::rules::{self, Placement};
use crate::state::{
    BackupRecord, FileRecord, HostRecord, IniRecord, InstallState, InstalledMod, InstallerRecord,
    MoveRecord, ProgramRecord, ProvideRecord, SafeMode, off_path, parked_path,
};
use crate::tx::{self, Recovery, Tx};

/// Tells whether game processes are running.
pub trait ProcessProbe: Send + Sync {
    fn running(&self, names: &[String]) -> Vec<String>;
}

/// The real probe, using the process list.
pub struct SystemProbe;

impl ProcessProbe for SystemProbe {
    fn running(&self, names: &[String]) -> Vec<String> {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
        let mut sys = System::new();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing(),
        );
        let mut out: Vec<String> = sys
            .processes()
            .values()
            .map(|p| p.name().to_string_lossy().to_string())
            .filter(|n| names.iter().any(|w| w.eq_ignore_ascii_case(n)))
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

pub struct Engine {
    pub dirs: DataDirs,
    pub http: Arc<dyn Http>,
    pub probe: Arc<dyn ProcessProbe>,
    /// Set to stop a running download/apply: checked before it starts and between chunks.
    cancel: Cancel,
}

/// The build an operation works on.
#[derive(Clone, Copy)]
pub struct Target<'a> {
    pub install: &'a Install,
    pub build: &'a BuildDef,
}

impl Target<'_> {
    pub fn roots(&self) -> Roots {
        self.install.roots(self.build)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Install,
    Update,
    Enable,
    Nothing,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlannedMod {
    pub key: String,
    pub name: String,
    pub version: String,
    pub action: Action,
    pub dependency: bool,
    pub trust: Trust,
    pub kind: ModKind,
    /// Key of the mod it adds to, when it comes along with that one (`ModEntry::extensions`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension_of: Option<String>,
    /// Keys of installed mods it takes the place of (`ModEntry::replaces`): they go, in the same step.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replaces: Vec<String>,
}

/// Free space kept spare when a large download is checked against the disk.
const SPACE_MARGIN_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PlanConflict {
    pub new_key: String,
    pub new_name: String,
    pub other_key: String,
    pub other_name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlanWarning {
    /// Known not to work on this build (`build`): the mod's README, its issues or players say so.
    Broken {
        key: String,
        name: String,
        build: String,
    },
    /// Works on a build of the same family (`via`), not confirmed on this one.
    Likely {
        key: String,
        name: String,
        via: String,
    },
    Unverified {
        key: String,
        name: String,
        source: String,
    },
    Hotkey {
        key: String,
        name: String,
        other: String,
        hotkey: String,
    },
    ForeignFile {
        path: String,
    },
    /// The download is large (models, textures): its size and the disk space it takes, said beforehand.
    /// `need`: the library keeps the unpacked files and the game folder gets a copy, so about twice the
    /// download. `free`: free space on the library's drive, when known.
    LargeDownload {
        bytes: u64,
        need: u64,
        free: Option<u64>,
        enough_space: bool,
    },
    /// `host` brings its own copy of `helper`: `mods` run on it, and `off` (the helper itself) goes off.
    /// `own`: someone else's copy of the helper in the mods folder (VIctory Bogdy's), which goes off too.
    /// `loose`: files placed by hand in the mods folder that the helper loaded, and that stop loading.
    Host {
        host: String,
        helper: String,
        mods: Vec<String>,
        off: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        own: Vec<String>,
        loose: Vec<String>,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallPlan {
    pub steps: Vec<PlannedMod>,
    pub conflicts: Vec<PlanConflict>,
    pub warnings: Vec<PlanWarning>,
    /// Why this cannot be installed at all, when it cannot.
    pub blocked: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    pub done: Vec<String>,
    /// Files the user changed, which aVIary left alone or kept in backups.
    pub changed_files: Vec<String>,
    /// Manually placed files moved aside to make room.
    pub backed_up: Vec<String>,
    pub how_to_use: BTreeMap<String, BTreeMap<String, String>>,
    /// Mods whose own installer must run now (the app starts it and waits).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub run_installers: Vec<String>,
    /// Mods that moved onto another mod's copy of a helper, by that mod's name (ViceHook mods onto VISE).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub moved_on: BTreeMap<String, Vec<String>>,
    /// Mods that moved back from such a copy to the helper itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moved_back: Vec<String>,
    /// Mods placed again because their entry in the list changed (`refresh_installed`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refreshed: Vec<String>,
    /// Someone else's copies of a helper switched off because a mod that is on brings its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub foreign_off: Vec<String>,
    /// Such copies switched back on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub foreign_on: Vec<String>,
    /// Extensions that were installed along with a mod, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
    /// Extensions that could not be downloaded; the mod itself is in, and its next update tries again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions_failed: Vec<String>,
    /// Mods that went because another one took their place: that one's name, and theirs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub replaced: BTreeMap<String, Vec<String>>,
}

/// A program aVIary may start for the user, checked against what was installed.
#[derive(Debug, Clone, Serialize)]
pub struct RunProgram {
    pub path: PathBuf,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ForeignFile {
    pub path: String,
    pub name: String,
    pub enabled: bool,
    pub size: u64,
    /// Off because this mod, which is on, brings its own copy (VISE and the build's ViceHook.dll).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub off_for: Option<String>,
    /// When the file came into this folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added: Option<String>,
    /// Names of files beside it that belong to it (`Speedo.json` of `Speedo.asi`) and go with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beside: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProblemKind {
    Missing,
    Changed,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Problem {
    pub key: String,
    pub name: String,
    pub path: String,
    pub kind: ProblemKind,
}

#[derive(Debug, Clone, Serialize)]
pub struct RepairReport {
    pub recovery: Option<Recovery>,
    pub problems: Vec<Problem>,
    pub roots_missing: bool,
}

/// What the app shows right after starting: the installed mods, the files aVIary did not put
/// there, and what the interrupted-change and file checks found.
pub struct Health {
    pub state: InstallState,
    pub foreign: Vec<ForeignFile>,
    pub repair: RepairReport,
}

fn lower(t: &TokenPath) -> String {
    t.to_string().to_lowercase()
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// Converts a folder inside the roots back to a token path (for folders aVIary creates).
fn to_token(roots: &Roots, p: &Path) -> Option<TokenPath> {
    let mk = |root: RootToken, base: &Path| -> Option<TokenPath> {
        let rel = p.strip_prefix(base).ok()?;
        let rel: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect();
        Some(TokenPath {
            root,
            rel: rel.join("/"),
        })
    };
    mk(RootToken::Mods, &roots.mods)
        .or_else(|| mk(RootToken::Exe, &roots.exe))
        .or_else(|| mk(RootToken::Root, &roots.root))
}

/// Reads the hashes an earlier run kept, once per run, and hands back the file to save them to.
fn load_hash_memory_once(dirs: &DataDirs) -> PathBuf {
    let memory = dirs.cache().join("file-hashes.json");
    static LOADED: std::sync::Once = std::sync::Once::new();
    LOADED.call_once(|| crate::crypto::load_hash_memory(&memory));
    memory
}

/// Sums the progress of downloads running side by side into one aggregate. Every slot's total must
/// be known (a non-zero asset size); when any size is missing each download reports its own numbers
/// instead (the caller gets `None` and falls back).
fn aggregate_progress(done_by_slot: &[u64], totals_by_slot: &[u64]) -> Option<(u64, u64)> {
    if done_by_slot.len() != totals_by_slot.len() || totals_by_slot.contains(&0) {
        return None;
    }
    Some((done_by_slot.iter().sum(), totals_by_slot.iter().sum()))
}

impl Engine {
    pub fn new(dirs: DataDirs, http: Arc<dyn Http>, probe: Arc<dyn ProcessProbe>) -> Self {
        Self {
            dirs,
            http,
            probe,
            cancel: Cancel::new(),
        }
    }

    /// Runs this engine with a cancel signal the UI can trip (`cancel_job`).
    pub fn with_cancel(mut self, cancel: Cancel) -> Self {
        self.cancel = cancel;
        self
    }

    pub fn state(&self, t: Target) -> Result<InstallState> {
        InstallState::load(&self.dirs, &t.install.id)
    }

    /// The folder to show for a mod: where its plugin is, or else its script, or else its first file.
    /// Without a mod: the folder most mods that are on are in, which is VISE's plugins folder once
    /// VISE is on. The mods folder when there is nothing to go by.
    pub fn folder_to_show(&self, t: Target, key: Option<&str>) -> Result<PathBuf> {
        let state = self.state(t)?;
        let roots = t.roots();
        let of = |m: &InstalledMod| -> Option<PathBuf> {
            let with = |ext: &[&str]| {
                m.files
                    .iter()
                    .filter(|f| {
                        let rel = f.path.rel.to_lowercase();
                        ext.iter().any(|x| rel.ends_with(x))
                    })
                    .min_by_key(|f| f.path.rel.matches('/').count())
            };
            let f = with(&[".asi", ".dll"])
                .or_else(|| with(&[".luau", ".lua"]))
                .or(m.files.first())?;
            let dir = f.path.resolve(&roots).parent()?.to_path_buf();
            dir.is_dir().then_some(dir)
        };
        let found = match key {
            Some(k) => of(state.mods.get(k).ok_or_else(|| Error::NotFound(k.into()))?),
            None => {
                let mut count: BTreeMap<PathBuf, usize> = BTreeMap::new();
                for dir in state.mods.values().filter(|m| m.enabled).filter_map(of) {
                    *count.entry(dir).or_default() += 1;
                }
                // The mods folder wins a draw.
                count
                    .into_iter()
                    .max_by_key(|(dir, n)| (*n, *dir == roots.mods))
                    .map(|(dir, _)| dir)
            }
        };
        Ok(found.unwrap_or(if roots.mods.is_dir() {
            roots.mods
        } else {
            roots.exe
        }))
    }

    /// Refuses to change anything while the game runs.
    pub fn guard(&self, t: Target) -> Result<()> {
        // A fork may have renamed the program (`vodka-next.exe`): that name counts too.
        let mut names = t.build.processes.clone();
        names.extend(
            t.install
                .exe
                .file_name()
                .map(|n| n.to_string_lossy().into()),
        );
        names.extend(
            fork_launcher(&t.install.exe)
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into())),
        );
        let running = self.probe.running(&names);
        if running.is_empty() {
            Ok(())
        } else {
            Err(Error::GameRunning(running.join(", ")))
        }
    }

    fn check_roots(&self, t: Target) -> Result<Roots> {
        let roots = t.roots();
        if !t.install.exe.is_file() {
            return Err(Error::FolderMissing(t.install.exe_dir()));
        }
        Ok(roots)
    }

    fn prepare(&self, t: Target) -> Result<(Roots, InstallState)> {
        self.guard(t)?;
        let roots = self.check_roots(t)?;
        tx::recover(&self.dirs, &t.install.id)?;
        Ok((roots, self.state(t)?))
    }

    // ----- planning -------------------------------------------------------------------------------

    /// Works out what installing `key` (at `version`, default newest) involves: helpers it needs,
    /// conflicts with mods that are on, and warnings.
    pub fn plan_install(
        &self,
        t: Target,
        catalog: &Catalog,
        key: &str,
        version: Option<&str>,
    ) -> Result<InstallPlan> {
        let state = self.state(t)?;
        let root = catalog
            .get(key)
            .ok_or_else(|| Error::NotFound(key.into()))?;
        // Copies of helpers that mods bring (VISE's ViceHook): those that are on, and those this plan
        // installs or switches on. A helper with such a copy is not installed for the mods that need it.
        let mut stand_ins = state_stand_ins(&state);
        let mut pass = 0;
        let mut plan = loop {
            let mut plan = InstallPlan {
                steps: vec![],
                conflicts: vec![],
                warnings: vec![],
                blocked: None,
            };
            let mut visiting = HashSet::new();
            self.plan_one(
                t,
                catalog,
                &state,
                root,
                version,
                false,
                &stand_ins,
                &mut plan,
                &mut visiting,
            )?;
            // The mod itself, and mods it needs that are brought up to date with it.
            let updated: Vec<&CatalogMod> = plan
                .steps
                .iter()
                .filter(|s| s.dependency && s.action == Action::Update)
                .filter_map(|s| catalog.get(&s.key))
                .collect();
            for cm in std::iter::once(root).chain(updated) {
                if plan.blocked.is_none() {
                    self.plan_extensions(
                        t,
                        catalog,
                        &state,
                        cm,
                        &stand_ins,
                        &mut plan,
                        &mut visiting,
                    );
                }
            }
            let before = stand_ins.len();
            for s in &plan.steps {
                let Some(v) = catalog
                    .get(&s.key)
                    .and_then(|cm| cm.entry.version(&s.version).map(|v| (cm, v)))
                else {
                    continue;
                };
                for p in &v.1.provides {
                    let k = helper_key(&v.0.source_id, &p.id);
                    if !stand_ins.iter().any(|x| x.helper == k) {
                        stand_ins.push(StandIn {
                            helper: k,
                            version: p.version.clone(),
                            host: v.0.entry.name.clone(),
                        });
                    }
                }
            }
            if pass == 1 || stand_ins.len() == before {
                break plan;
            }
            pass += 1;
        };
        // Installing a helper that a mod that is on brings its own copy of makes no sense. Updating one
        // that is installed does: it stays off while that mod is on.
        if let Some(si) = stand_ins.iter().find(|x| x.helper == root.key)
            && !state.mods.contains_key(&root.key)
        {
            plan.blocked = Some(format!(
                "{} is on and brings its own {}; switch {} off to use {} on its own",
                si.host, root.entry.name, si.host, root.entry.name
            ));
        }
        for si in &stand_ins {
            let helper = catalog
                .get(&si.helper)
                .map(|c| c.entry.name.clone())
                .unwrap_or_else(|| si.helper.clone());
            // The mods that may move, with what each needs and its name.
            let mut may: Vec<(String, Vec<String>, String)> = plan
                .steps
                .iter()
                .filter(|s| s.action != Action::Nothing)
                .filter_map(|s| catalog.get(&s.key))
                .map(|cm| {
                    let needs = cm.entry.requires.iter();
                    let needs = needs.map(|r| helper_key(&cm.source_id, &r.id)).collect();
                    (cm.key.clone(), needs, cm.entry.name.clone())
                })
                .collect();
            may.extend(
                state
                    .mods
                    .values()
                    .filter(|m| m.enabled && m.host.is_none())
                    .filter(|m| movable(m.files.iter().map(|f| &f.path)))
                    .map(|m| (m.key.clone(), m.requires.clone(), m.name.clone())),
            );
            // Those that need the helper, and the add-ons of those.
            let mut going: HashSet<String> = HashSet::from([si.helper.clone()]);
            let mut mods: Vec<String> = vec![];
            loop {
                let (go, stay): (Vec<_>, Vec<_>) = may
                    .into_iter()
                    .partition(|(_, needs, _)| needs.iter().any(|r| going.contains(r)));
                may = stay;
                if go.is_empty() {
                    break;
                }
                for (key, _, name) in go {
                    going.insert(key);
                    mods.push(name);
                }
            }
            mods.sort();
            mods.dedup();
            let off = state
                .mods
                .get(&si.helper)
                .filter(|m| m.enabled)
                .map(|m| m.name.clone());
            let foreign = self.foreign(t)?;
            let helper_files: Vec<String> = catalog
                .get(&si.helper)
                .map(|h| {
                    h.entry
                        .claims
                        .files
                        .iter()
                        .filter(|f| f.starts_with("{mods}/"))
                        .map(|f| f.to_lowercase())
                        .collect()
                })
                .unwrap_or_default();
            let own: Vec<String> = foreign
                .iter()
                .filter(|f| f.enabled && helper_files.contains(&f.path.to_lowercase()))
                .map(|f| f.name.clone())
                .collect();
            // The helper loaded plugins placed by hand beside it; once it is off, they stop loading.
            let loose: Vec<String> = if off.is_some() || !own.is_empty() {
                foreign
                    .into_iter()
                    .filter(|f| {
                        f.enabled
                            && f.path.starts_with("{mods}/")
                            && !f.path["{mods}/".len()..].contains('/')
                            && f.name.to_lowercase().ends_with(".asi")
                    })
                    .map(|f| f.name)
                    .collect()
            } else {
                vec![]
            };
            if !mods.is_empty() || off.is_some() || !own.is_empty() {
                plan.warnings.push(PlanWarning::Host {
                    host: si.host.clone(),
                    helper,
                    mods,
                    off,
                    own,
                    loose,
                });
            }
        }

        // Conflicts: claimed files and literal targets against mods that are on and not being replaced.
        let planned: HashSet<&str> = plan
            .steps
            .iter()
            .flat_map(|s| std::iter::once(&s.key).chain(&s.replaces))
            .map(|k| k.as_str())
            .collect();
        for step in plan
            .steps
            .iter()
            .filter(|s| matches!(s.action, Action::Install | Action::Update | Action::Enable))
        {
            let Some(cm) = catalog.get(&step.key) else {
                continue;
            };
            let targets = claimed_targets(cm, &step.version, &state);
            // A helper that a mod of this plan brings its own copy of goes off first: no conflict.
            for m in state.mods.values().filter(|m| {
                m.enabled
                    && !planned.contains(m.key.as_str())
                    && !stand_ins.iter().any(|si| si.helper == m.key)
            }) {
                let theirs: HashSet<String> = m
                    .claims
                    .iter()
                    .map(lower)
                    .chain(m.files.iter().map(|f| lower(&f.path)))
                    .collect();
                if let Some(p) = targets.iter().find(|p| theirs.contains(*p)) {
                    plan.conflicts.push(PlanConflict {
                        new_key: step.key.clone(),
                        new_name: step.name.clone(),
                        other_key: m.key.clone(),
                        other_name: m.name.clone(),
                        path: p.clone(),
                    });
                }
                if at_odds(catalog, cm, m) && !plan.conflicts.iter().any(|x| x.other_key == m.key) {
                    plan.conflicts.push(PlanConflict {
                        new_key: step.key.clone(),
                        new_name: step.name.clone(),
                        other_key: m.key.clone(),
                        other_name: m.name.clone(),
                        path: String::new(),
                    });
                }
            }
            // Hotkeys: warning only.
            for hk in &cm.entry.claims.hotkeys {
                for m in state
                    .mods
                    .values()
                    .filter(|m| m.enabled && m.key != step.key)
                {
                    if let Some(other) = catalog.get(&m.key)
                        && other
                            .entry
                            .claims
                            .hotkeys
                            .iter()
                            .any(|h| h.eq_ignore_ascii_case(hk))
                    {
                        plan.warnings.push(PlanWarning::Hotkey {
                            key: step.key.clone(),
                            name: step.name.clone(),
                            other: m.name.clone(),
                            hotkey: hk.clone(),
                        });
                    }
                }
            }
            // Files already there that are not ours.
            let roots = t.roots();
            for p in &targets {
                let Ok(tp) = TokenPath::parse(p) else {
                    continue;
                };
                if tp.is_dir() || state.owner_of(&tp).is_some() {
                    continue;
                }
                let on = tp.resolve(&roots);
                if on.exists() || off_path(&on).exists() {
                    plan.warnings.push(PlanWarning::ForeignFile {
                        path: tp.to_string(),
                    });
                }
            }
        }
        let bytes = self.download_bytes(catalog, &plan.steps);
        if bytes > crate::archive::LARGE_DOWNLOAD_BYTES {
            let (need, free) = self.space_for(bytes);
            plan.warnings.push(PlanWarning::LargeDownload {
                bytes,
                need,
                free,
                enough_space: free.is_none_or(|f| f >= need + SPACE_MARGIN_BYTES),
            });
        }
        Ok(plan)
    }

    /// Bytes still to download for these steps: versions that are not in the library yet.
    fn download_bytes(&self, catalog: &Catalog, steps: &[PlannedMod]) -> u64 {
        steps
            .iter()
            .filter(|s| matches!(s.action, Action::Install | Action::Update))
            .filter_map(|s| {
                let v = catalog.get(&s.key)?.entry.version(&s.version)?;
                let have = library::get(&self.dirs, &s.key, &s.version).is_some_and(|i| {
                    v.asset.sha256.is_empty() || i.meta.asset_sha256 == v.asset.sha256
                });
                (!have).then_some(v.asset.size)
            })
            .sum()
    }

    /// Disk space a download of `bytes` takes (unpacked in the library and copied into the game, about
    /// twice the download), and the free space on the library's drive.
    fn space_for(&self, bytes: u64) -> (u64, Option<u64>) {
        (
            bytes.saturating_mul(2),
            crate::extras::free_space(&self.dirs.library()),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn plan_one<'c>(
        &self,
        t: Target,
        catalog: &'c Catalog,
        state: &InstallState,
        cm: &'c CatalogMod,
        version: Option<&str>,
        dependency: bool,
        stand_ins: &[StandIn],
        plan: &mut InstallPlan,
        visiting: &mut HashSet<String>,
    ) -> Result<()> {
        if !visiting.insert(cm.key.clone()) {
            return Ok(());
        }
        let v = match version {
            Some(v) => cm
                .entry
                .version(v)
                .ok_or_else(|| Error::NotFound(format!("{} {v}", cm.key)))?,
            None => cm.entry.latest().ok_or_else(|| {
                Error::NotFound(format!("{} has no downloadable version", cm.key))
            })?,
        };
        let checked = cm.trust != Trust::Unverified;
        match crate::compat::fit_version(v, t.build, &catalog.builds) {
            Fit::Works => {}
            // Known not to work here (its README, issues or players say so): said, not refused.
            Fit::Broken => plan.warnings.push(PlanWarning::Broken {
                key: cm.key.clone(),
                name: cm.entry.name.clone(),
                build: t.build.name.clone(),
            }),
            Fit::Impossible { .. } => {
                if plan.blocked.is_none() {
                    plan.blocked = Some(format!(
                        "{} needs files beside the game, which is not possible with {}",
                        cm.entry.name, t.build.name
                    ));
                }
            }
            Fit::Likely { via } if checked => plan.warnings.push(PlanWarning::Likely {
                key: cm.key.clone(),
                name: cm.entry.name.clone(),
                via,
            }),
            // Nobody tried it here yet, or it was made for other builds: nothing to say. A note
            // without a known problem only scares players off mods that work.
            _ => {}
        }
        if cm.trust == Trust::Unverified {
            plan.warnings.push(PlanWarning::Unverified {
                key: cm.key.clone(),
                name: cm.entry.name.clone(),
                source: cm.source_name.clone(),
            });
        }
        // Helpers first, and before those the loader of a build that loads no mods by itself. A list
        // that does not have the loader yet is no reason to refuse the mod.
        let loader = loader_for(t.build, catalog, &cm.key).map(|l| Requirement {
            id: l.entry.id.clone(),
            min: None,
        });
        for req in loader.iter().chain(&cm.entry.requires) {
            let dep = catalog
                .resolve_requirement(&cm.source_id, &req.id)
                .ok_or_else(|| {
                    Error::NotFound(format!(
                        "{} needs '{}', which is not in any list",
                        cm.entry.name, req.id
                    ))
                })?;
            let need_min = req.min.as_deref();
            // The helper may already be in as a copy of the same project from another list, or added
            // from its GitHub link: that copy counts, instead of a second one that claims its files.
            let installed = state
                .mods
                .get(&dep.key)
                .or_else(|| same_project(catalog, state, dep));
            let ok_version = |ver: &str| {
                need_min.is_none_or(|min| compare_versions(ver, min) != std::cmp::Ordering::Less)
            };
            if let Some(si) = stand_ins.iter().find(|x| x.helper == dep.key) {
                if !ok_version(&si.version) && plan.blocked.is_none() {
                    plan.blocked = Some(format!(
                        "{} needs {} {} or newer; the one {} brings is {}",
                        cm.entry.name,
                        dep.entry.name,
                        need_min.unwrap_or_default(),
                        si.host,
                        si.version
                    ));
                }
                continue;
            }
            match installed {
                Some(m) if ok_version(&m.version) => {
                    if !m.enabled {
                        plan.steps.push(PlannedMod {
                            key: m.key.clone(),
                            name: m.name.clone(),
                            version: m.version.clone(),
                            action: Action::Enable,
                            dependency: true,
                            trust: dep.trust,
                            kind: dep.entry.kind,
                            extension_of: None,
                            replaces: vec![],
                        });
                    }
                }
                Some(m) if m.key != dep.key => {
                    if plan.blocked.is_none() {
                        plan.blocked = Some(format!(
                            "{} needs {} {} or newer; the copy from {} is {}: update or remove it first",
                            cm.entry.name,
                            dep.entry.name,
                            need_min.unwrap_or_default(),
                            m.source,
                            m.version
                        ));
                    }
                }
                _ => self.plan_one(
                    t, catalog, state, dep, None, true, stand_ins, plan, visiting,
                )?,
            }
        }
        let action = match state.mods.get(&cm.key) {
            None => Action::Install,
            Some(m) if m.version != v.version => Action::Update,
            Some(m) if !m.enabled => Action::Enable,
            Some(_) => Action::Nothing,
        };
        plan.steps.push(PlannedMod {
            key: cm.key.clone(),
            name: cm.entry.name.clone(),
            version: v.version.clone(),
            action,
            dependency,
            trust: cm.trust,
            kind: cm.entry.kind,
            extension_of: None,
            replaces: replaced_by(cm, state),
        });
        Ok(())
    }

    /// Adds the extensions of the mod a plan is for: those it has not had yet. One that does not work on
    /// this build, needs a newer version or gets in the way of another mod is left out; it never stops
    /// the mod itself.
    #[allow(clippy::too_many_arguments)]
    fn plan_extensions(
        &self,
        t: Target,
        catalog: &Catalog,
        state: &InstallState,
        root: &CatalogMod,
        stand_ins: &[StandIn],
        plan: &mut InstallPlan,
        visiting: &mut HashSet<String>,
    ) {
        let Some(version) = plan
            .steps
            .iter()
            .find(|s| s.key == root.key && matches!(s.action, Action::Install | Action::Update))
            .map(|s| s.version.clone())
        else {
            return;
        };
        let had = state.mods.get(&root.key).map(|m| m.extensions.as_slice());
        for id in &root.entry.extensions {
            let Some(ext) = catalog.resolve_requirement(&root.source_id, id) else {
                continue;
            };
            if ext.key == root.key
                || state.mods.contains_key(&ext.key)
                || had.is_some_and(|h| h.contains(&ext.key))
            {
                continue;
            }
            let too_old = ext.entry.requires.iter().any(|r| {
                helper_key(&ext.source_id, &r.id) == root.key
                    && r.min.as_deref().is_some_and(|min| {
                        compare_versions(&version, min) == std::cmp::Ordering::Less
                    })
            });
            if too_old {
                continue;
            }
            let mut with = plan.clone();
            let mut seen = visiting.clone();
            let known = with.warnings.len();
            if self
                .plan_one(
                    t, catalog, state, ext, None, false, stand_ins, &mut with, &mut seen,
                )
                .is_err()
                || with.blocked.is_some()
                || with.warnings[known..]
                    .iter()
                    .any(|w| matches!(w, PlanWarning::Broken { .. }))
            {
                continue;
            }
            let in_the_way = with.steps[plan.steps.len()..].iter().any(|s| {
                catalog.get(&s.key).is_some_and(|cm| {
                    let targets = claimed_targets(cm, &s.version, state);
                    state.mods.values().any(|m| {
                        m.enabled
                            && !s.replaces.contains(&m.key)
                            && (at_odds(catalog, cm, m)
                                || m.claims
                                    .iter()
                                    .chain(m.files.iter().map(|f| &f.path))
                                    .any(|p| targets.contains(&lower(p))))
                    })
                })
            });
            if in_the_way {
                continue;
            }
            for s in &mut with.steps[plan.steps.len()..] {
                if s.key == ext.key {
                    s.extension_of = Some(root.key.clone());
                }
            }
            *plan = with;
            *visiting = seen;
        }
    }

    // ----- applying -------------------------------------------------------------------------------

    /// Gets a version into the library. A version without rules (a mod added from a GitHub link) whose
    /// file aVIary cannot place tries the release's other files in turn, as a zip that only holds a
    /// Linux build next to a lone `.dll`; `v.asset` becomes the file used.
    fn fetch_placeable(
        &self,
        key: &str,
        version: &str,
        v: &mut ModVersion,
        progress: Progress,
    ) -> Result<Item> {
        // "Update all" fetches the next mod while this one is placed, without the session lock: a
        // version that is still coming in is waited for, or both would write the same `.part`.
        let busy = library::version_lock(key, version);
        let _busy = busy.lock().unwrap_or_else(|p| p.into_inner());
        let guessed = v.install.is_empty() && v.installer.is_none();
        let alts = std::mem::take(&mut v.fallback_assets);
        if !guessed || alts.is_empty() {
            return library::ensure(
                self.http.as_ref(),
                &self.dirs,
                key,
                version,
                &v.asset,
                progress,
                &self.cancel,
            );
        }
        // One of the other files was used before: its copy is still in the library.
        if let Some(i) = library::get(&self.dirs, key, version)
            && let Some(a) = alts
                .iter()
                .find(|a| !a.sha256.is_empty() && a.sha256 == i.meta.asset_sha256)
            && !i.placing().guess.uncertain
        {
            v.asset = a.clone();
            return Ok(i);
        }
        let mut item = library::ensure(
            self.http.as_ref(),
            &self.dirs,
            key,
            version,
            &v.asset,
            progress,
            &self.cancel,
        )?;
        for alt in alts {
            if !item.placing().guess.uncertain {
                break;
            }
            // The copy in the library is the file that did not fit: make room for the next one.
            crate::archive::remove_tree(&library::version_dir(&self.dirs, key, version))?;
            item = library::ensure(
                self.http.as_ref(),
                &self.dirs,
                key,
                version,
                &alt,
                progress,
                &self.cancel,
            )?;
            v.asset = alt;
        }
        Ok(item)
    }

    /// Carries out a plan: switches off `disable_first` (the user's answer to a conflict), then installs,
    /// updates or switches on each step, all in one transaction.
    pub fn apply(
        &self,
        t: Target,
        catalog: &Catalog,
        steps: &[PlannedMod],
        disable_first: &[String],
        progress: Progress,
    ) -> Result<Report> {
        let (roots, mut state) = self.prepare(t)?;
        self.cancel.check()?;
        // A large download that will not fit stops here, not halfway through unpacking.
        let bytes = self.download_bytes(catalog, steps);
        if bytes > crate::archive::LARGE_DOWNLOAD_BYTES
            && let (need, Some(free)) = self.space_for(bytes)
            && free < need + SPACE_MARGIN_BYTES
        {
            return Err(Error::DiskFull);
        }
        // Download and verify everything before touching the build. The downloads run side by side
        // (a mod with helpers, or a shared list, all come in at once); the results are matched back
        // to the steps in order, and a helper that does not come in is no reason to leave its mod out.
        let mut items: BTreeMap<String, (Item, ModVersion)> = BTreeMap::new();
        let mut failed: Vec<&PlannedMod> = vec![];
        // Resolve every step's entry and version first: a step that is not in the catalog aborts the
        // whole apply, exactly as before, and before anything is downloaded.
        let mut to_fetch: Vec<(usize, ModVersion)> = Vec::new();
        for (i, s) in steps.iter().enumerate() {
            if !matches!(s.action, Action::Install | Action::Update) {
                continue;
            }
            let cm = catalog
                .get(&s.key)
                .ok_or_else(|| Error::NotFound(s.key.clone()))?;
            let v = cm
                .entry
                .version(&s.version)
                .ok_or_else(|| Error::NotFound(format!("{} {}", s.key, s.version)))?
                .clone();
            to_fetch.push((i, v));
        }
        // One progress slot per download. When every asset size is known the slots are summed into a
        // single aggregate (done, total); any unknown size falls back to each download's own numbers.
        let sizes: Vec<u64> = to_fetch.iter().map(|(_, v)| v.asset.size).collect();
        let done: Vec<AtomicU64> = (0..to_fetch.len()).map(|_| AtomicU64::new(0)).collect();
        let results: Vec<(usize, Result<(Item, ModVersion)>)> = std::thread::scope(|sc| {
            let handles: Vec<_> = to_fetch
                .iter()
                .enumerate()
                .map(|(slot, (i, v))| {
                    let done = &done;
                    let sizes = &sizes;
                    sc.spawn(move || {
                        let s = &steps[*i];
                        let mut v = v.clone();
                        let per = move |d: u64, t: Option<u64>| {
                            // `slot` is this download's place in `done`/`sizes`; `i` is the step.
                            done[slot].store(d, Ordering::Relaxed);
                            let now: Vec<u64> =
                                done.iter().map(|x| x.load(Ordering::Relaxed)).collect();
                            match aggregate_progress(&now, sizes) {
                                Some((sum_done, sum_total)) => progress(sum_done, Some(sum_total)),
                                None => progress(d, t),
                            }
                        };
                        // Two steps naming the same key+version are serialised by `version_lock`
                        // inside `fetch_placeable`.
                        (
                            *i,
                            self.fetch_placeable(&s.key, &s.version, &mut v, &per)
                                .map(|item| (item, v)),
                        )
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
                .collect()
        });
        for (i, r) in results {
            let s = &steps[i];
            match r {
                Ok((item, v)) => {
                    items.insert(s.key.clone(), (item, v));
                }
                // An extension that does not come in is no reason to leave the mod itself out.
                Err(_) if s.extension_of.is_some() => failed.push(s),
                Err(e) => return Err(e),
            }
        }
        self.cancel.check()?;

        let mut report = Report {
            extensions_failed: failed.iter().map(|s| s.name.clone()).collect(),
            ..Report::default()
        };
        let steps: Vec<PlannedMod> = steps
            .iter()
            .filter(|s| !failed.iter().any(|f| f.key == s.key))
            .cloned()
            .collect();
        let steps = steps.as_slice();
        // Mods already on a copy of a helper: updated in place, so not news afterwards.
        let hosted_before: HashSet<(String, String)> = state
            .mods
            .values()
            .filter_map(|m| m.host.as_ref().map(|h| (m.key.clone(), h.key.clone())))
            .collect();
        let mut tx = Tx::begin(&self.dirs, &t.install.id, "apply")?;
        // Helpers that a mod of these steps brings its own copy of, by the mod that brings it.
        let brought: HashMap<String, String> = steps
            .iter()
            .filter(|s| s.action != Action::Nothing)
            .filter_map(|s| {
                let cm = catalog.get(&s.key)?;
                Some((cm, s, cm.entry.version(&s.version)?))
            })
            .flat_map(|(cm, s, v)| {
                v.provides
                    .iter()
                    .map(move |p| (helper_key(&cm.source_id, &p.id), s.key.clone()))
            })
            .collect();
        let mut first: Vec<String> = disable_first.to_vec();
        for h in brought.keys() {
            if state.mods.get(h).is_some_and(|m| m.enabled) && !first.contains(h) {
                first.push(h.clone());
            }
        }
        let mut extra_dirs = vec![];
        for key in &first {
            if let Some(mut m) = state.mods.get(key).cloned()
                && m.enabled
            {
                report
                    .changed_files
                    .extend(toggle(&mut tx, &roots, &mut m, false)?);
                // Off for the mod that brings its own copy: back on once that mod goes.
                if let Some(by) = brought.get(key) {
                    m.off_for = Some(by.clone());
                }
                state.mods.insert(key.clone(), m);
                report.done.push(format!("off:{key}"));
            }
        }
        for s in steps {
            let cm = catalog
                .get(&s.key)
                .ok_or_else(|| Error::NotFound(s.key.clone()))?;
            // What it takes the place of goes first: the two often hold the same files.
            let mut gone: Vec<InstalledMod> = vec![];
            for k in &s.replaces {
                let Some(old) = state.mods.get(k).cloned() else {
                    continue;
                };
                state.rename_key(k, &s.key);
                take_out(
                    &mut tx,
                    &self.dirs,
                    &mut state,
                    &roots,
                    &old,
                    &mut report,
                    &mut extra_dirs,
                )?;
                report
                    .replaced
                    .entry(s.name.clone())
                    .or_default()
                    .push(old.name.clone());
                gone.push(old);
            }
            match s.action {
                Action::Nothing => {}
                Action::Enable => {
                    let mut m = state
                        .mods
                        .get(&s.key)
                        .cloned()
                        .ok_or_else(|| Error::NotFound(s.key.clone()))?;
                    check_enable_conflicts(&state, &m)?;
                    report
                        .changed_files
                        .extend(toggle(&mut tx, &roots, &mut m, true)?);
                    state.mods.insert(s.key.clone(), m);
                    report.done.push(format!("on:{}", s.key));
                }
                Action::Install | Action::Update => {
                    let (item, v) = items.get(&s.key).expect("downloaded above");
                    // A mod on another mod's copy of a helper is updated where its rules put it;
                    // `settle` moves it back onto the copy.
                    if state.mods.get(&s.key).is_some_and(|m| m.host.is_some()) {
                        relocate(&mut tx, &self.dirs, &mut state, &roots, &s.key, None)?;
                    }
                    let old = state.mods.get(&s.key).cloned();
                    let mut keep = HashSet::new();
                    if let Some(old) = &old {
                        keep.extend(old.keep_on_update.iter().map(lower));
                        for k in &v.keep_on_update {
                            if let Ok(tp) = TokenPath::parse(k) {
                                keep.insert(lower(&tp));
                            }
                        }
                        report.changed_files.extend(remove_files(
                            &mut tx, &self.dirs, &mut state, &roots, old, &keep,
                        )?);
                        state.mods.remove(&s.key);
                    }
                    // In the place of mods that were all off, it is off too.
                    let enabled = match &old {
                        Some(o) => o.enabled,
                        None => gone.is_empty() || gone.iter().any(|g| g.enabled),
                    };
                    let mut m = deploy(
                        &mut tx,
                        &self.dirs,
                        &mut state,
                        &roots,
                        t.build,
                        cm,
                        v,
                        item,
                        enabled,
                        &keep,
                        &mut report,
                    )?;
                    provide_files(&mut m, catalog);
                    if let Some(l) = loader_for(t.build, catalog, &s.key)
                        && !m.requires.contains(&l.key)
                    {
                        m.requires.push(l.key.clone());
                    }
                    // A helper that is in as a copy of the same project: the mod needs that copy.
                    let swaps: Vec<(usize, String)> = m
                        .requires
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| {
                            !state.mods.contains_key(*r) && state.provider(r).is_none()
                        })
                        .filter_map(|(i, r)| {
                            let dep = catalog.get(r)?;
                            same_project(catalog, &state, dep).map(|o| (i, o.key.clone()))
                        })
                        .collect();
                    for (i, k) in swaps {
                        m.requires[i] = k;
                    }
                    // Parts set up for the old version stay (in aVIary's data folder), and so does why
                    // it is off (VISE's own ViceHook runs instead): it comes back on when VISE goes.
                    if let Some(o) = &old {
                        m.extras = o.extras.clone();
                        m.extensions = o.extensions.clone();
                        if !enabled {
                            m.off_for = o.off_for.clone();
                            m.off_with = o.off_with.clone();
                        }
                    }
                    // Its extensions: those that come along now, and those already there.
                    for id in &cm.entry.extensions {
                        let Some(x) = catalog.resolve_requirement(&cm.source_id, id) else {
                            continue;
                        };
                        if !m.extensions.contains(&x.key)
                            && (state.mods.contains_key(&x.key)
                                || steps.iter().any(|s| s.key == x.key))
                        {
                            m.extensions.push(x.key.clone());
                        }
                    }
                    if old.is_none() && !enabled {
                        m.off_with = gone.iter().find_map(|g| g.off_with.clone());
                    }
                    if s.extension_of.is_some() && gone.is_empty() {
                        report.extensions.push(m.name.clone());
                    }
                    report
                        .how_to_use
                        .insert(s.key.clone(), m.how_to_use.clone());
                    if m.installer.is_some() {
                        report.run_installers.push(s.key.clone());
                    }
                    // An older version chosen on purpose stays: no update is offered for it. The same
                    // version placed again (its rules changed) keeps what was chosen.
                    let same = old.as_ref().is_some_and(|o| o.version == s.version);
                    let latest =
                        cm.entry.latest().map(|l| l.version.as_str()) == Some(s.version.as_str());
                    if latest && !same {
                        state.pinned.remove(&s.key);
                    } else if !same {
                        state.pinned.insert(s.key.clone());
                    }
                    state.mods.insert(s.key.clone(), m);
                    report.done.push(format!(
                        "{}:{}",
                        if old.is_some() { "update" } else { "install" },
                        s.key
                    ));
                }
            }
        }
        settle(&mut tx, &self.dirs, &mut state, &roots, &mut report)?;
        for names in report.moved_on.values_mut() {
            names.retain(|n| {
                !state.mods.values().any(|m| {
                    &m.name == n
                        && m.host.as_ref().is_some_and(|h| {
                            hosted_before.contains(&(m.key.clone(), h.key.clone()))
                        })
                })
            });
        }
        report.moved_on.retain(|_, names| !names.is_empty());
        tx.commit(&state)?;
        self.remove_extra_dirs(&extra_dirs);
        // Keep the two newest library versions of what changed.
        for s in steps.iter().filter(|s| s.action == Action::Update) {
            let _ = library::prune(&self.dirs, &s.key, &[&s.version], 2);
            // Files an extra copies from the mod (a service script) follow the new version.
            self.refresh_extra_copies(t, catalog, &s.key);
        }
        Ok(report)
    }

    /// Places installed versions again whose entry in the list changed since they were placed: a curator
    /// added a file the version needs, or the copy of a helper it brings (VISE's ViceHook). A record from
    /// before 0.1.7 has no fingerprint; it is compared with what the rules place now. Settings files the
    /// version keeps stay, and so does whether each mod is on.
    pub fn refresh_installed(
        &self,
        t: Target,
        catalog: &Catalog,
        progress: Progress,
    ) -> Result<Report> {
        let state = self.state(t)?;
        let mut steps = vec![];
        let mut stamp = vec![];
        let mut own_updates = vec![];
        for m in state.mods.values().filter(|m| m.installer.is_none()) {
            let Some(cm) = catalog.get(&m.key) else {
                continue;
            };
            let Some(v) = cm.entry.version(&m.version) else {
                continue;
            };
            if v.installer.is_some() || v.install.is_empty() {
                continue;
            }
            // Nothing has to be placed again for this. A mod on another mod's copy of a helper has its
            // files elsewhere; it gets this when it is placed again.
            let own = self_updates(v);
            if m.host.is_none() && m.self_updates != own {
                own_updates.push((m.key.clone(), own));
            }
            let spec = version_spec(v);
            if m.spec.as_deref() == Some(spec.as_str()) {
                continue;
            }
            let changed = match &m.spec {
                Some(_) => true,
                None => {
                    let placed: HashSet<String> = m.files.iter().map(|f| lower(&f.path)).collect();
                    let now = library::get(&self.dirs, &m.key, &m.version)
                        .and_then(|i| rules::plan(&v.install, &i.meta.entries).ok())
                        .map(|ps| ps.iter().map(|p| lower(&p.to)).collect::<HashSet<_>>());
                    !v.provides.is_empty() || now.is_some_and(|n| n != placed)
                }
            };
            if changed {
                steps.push(PlannedMod {
                    key: m.key.clone(),
                    name: m.name.clone(),
                    version: m.version.clone(),
                    action: Action::Update,
                    dependency: false,
                    trust: cm.trust,
                    kind: cm.entry.kind,
                    extension_of: None,
                    replaces: vec![],
                });
            } else {
                stamp.push((m.key.clone(), spec));
            }
        }
        // Records from 0.1.7 and 0.1.8 don't know which of the helper's files a copy replaces.
        let unfilled: Vec<String> = state
            .mods
            .values()
            .filter(|m| !steps.iter().any(|s| s.key == m.key))
            .filter(|m| m.provides.iter().any(|p| p.files.is_empty()))
            .map(|m| m.key.clone())
            .collect();
        let mut early = Report::default();
        if !stamp.is_empty() || !unfilled.is_empty() || !own_updates.is_empty() {
            let (roots, mut st) = self.prepare(t)?;
            for (k, own) in own_updates {
                if let Some(m) = st.mods.get_mut(&k) {
                    m.self_updates = own;
                    early.done.push(format!("self_updates:{k}"));
                }
            }
            for (k, spec) in stamp {
                if let Some(m) = st.mods.get_mut(&k) {
                    m.spec = Some(spec);
                }
            }
            let mut filled = false;
            for k in &unfilled {
                if let Some(m) = st.mods.get_mut(k) {
                    provide_files(m, catalog);
                    filled |= m.provides.iter().any(|p| !p.files.is_empty());
                }
            }
            if filled {
                let mut tx = Tx::begin(&self.dirs, &t.install.id, "refresh")?;
                settle(&mut tx, &self.dirs, &mut st, &roots, &mut early)?;
                tx.commit(&st)?;
            } else {
                st.save(&self.dirs)?;
            }
        }
        if steps.is_empty() {
            return Ok(early);
        }
        let mut r = self.apply(t, catalog, &steps, &[], progress)?;
        r.refreshed = steps.iter().map(|s| s.name.clone()).collect();
        // The how-to texts are for new installs; these were in already.
        r.how_to_use.clear();
        Ok(r)
    }

    /// Installs a mod with its helpers, answering conflicts by switching the other mods off.
    pub fn install(
        &self,
        t: Target,
        catalog: &Catalog,
        key: &str,
        version: Option<&str>,
        progress: Progress,
    ) -> Result<Report> {
        let plan = self.plan_install(t, catalog, key, version)?;
        if let Some(why) = plan.blocked {
            return Err(Error::Invalid(why));
        }
        if let Some(c) = plan.conflicts.first() {
            return Err(Error::Conflict(format!(
                "{} and {} use the same file ({})",
                c.new_name, c.other_name, c.path
            )));
        }
        self.apply(t, catalog, &plan.steps, &[], progress)
    }

    /// Switches a mod on or off. Switching off a helper that others need switches those off too when
    /// `cascade` is set; otherwise it fails with a conflict naming them.
    pub fn set_enabled(
        &self,
        t: Target,
        key: &str,
        enabled: bool,
        cascade: bool,
        disable_first: &[String],
    ) -> Result<Report> {
        let (roots, mut state) = self.prepare(t)?;
        let mut report = Report::default();
        let mut tx = Tx::begin(
            &self.dirs,
            &t.install.id,
            if enabled { "enable" } else { "disable" },
        )?;
        for k in disable_first {
            if let Some(mut m) = state.mods.get(k).cloned().filter(|m| m.enabled) {
                report
                    .changed_files
                    .extend(toggle(&mut tx, &roots, &mut m, false)?);
                state.mods.insert(k.clone(), m);
            }
        }
        let mut m = state
            .mods
            .get(key)
            .cloned()
            .ok_or_else(|| Error::NotFound(key.into()))?;
        if m.installer.is_some() {
            return Err(Error::Invalid(format!(
                "{} was put in place by its own installer and cannot be switched off; remove it instead",
                m.name
            )));
        }
        if enabled {
            if let Some((p, _)) = state.provider(key) {
                return Err(Error::Conflict(format!(
                    "{} is on and brings its own {}; switch {} off to use {} on its own",
                    p.name, m.name, p.name, m.name
                )));
            }
            // Helpers it needs come on too, except one that a mod that is on brings its own copy of. A
            // mod that ran on such a copy brings that mod back when the helper itself is not there.
            let mut helpers: Vec<String> = m
                .requires
                .iter()
                .filter(|r| state.provider(r).is_none())
                .cloned()
                .collect();
            if let Some(h) = &m.host
                && !state.mods.contains_key(&h.helper)
            {
                helpers.push(h.key.clone());
            }
            for r in helpers {
                if let Some(mut dep) = state.mods.get(&r).cloned().filter(|d| !d.enabled) {
                    check_enable_conflicts(&state, &dep)?;
                    report
                        .changed_files
                        .extend(toggle(&mut tx, &roots, &mut dep, true)?);
                    state.mods.insert(r.clone(), dep);
                }
            }
            // A helper it brings its own copy of goes off first: the two may share a file (BBC Mods
            // and VISE both load through xinput1_4.dll). It comes back on when this mod goes.
            for p in &m.provides {
                if let Some(mut h) = state.mods.get(&p.key).cloned().filter(|h| h.enabled) {
                    report
                        .changed_files
                        .extend(toggle(&mut tx, &roots, &mut h, false)?);
                    h.off_for = Some(m.key.clone());
                    report.done.push(format!("off:{}", p.key));
                    state.mods.insert(p.key.clone(), h);
                }
            }
            check_enable_conflicts(&state, &m)?;
        } else {
            // Mods on its copy of a helper go back to the helper itself when it is installed
            // (`settle` moves them and switches it on); the others go off with it.
            let dependents: Vec<String> = state
                .dependents(key)
                .iter()
                .filter(|d| d.enabled && !state.goes_back_to_helper(d, key))
                .map(|d| d.key.clone())
                .collect();
            if !dependents.is_empty() && !cascade {
                let names: Vec<String> = dependents
                    .iter()
                    .filter_map(|k| state.mods.get(k).map(|m| m.name.clone()))
                    .collect();
                return Err(Error::Conflict(format!("needed by: {}", names.join(", "))));
            }
            for d in dependents {
                let mut dm = state.mods[&d].clone();
                report
                    .changed_files
                    .extend(toggle(&mut tx, &roots, &mut dm, false)?);
                if m.extensions.contains(&d) {
                    dm.off_with = Some(m.key.clone());
                }
                state.mods.insert(d, dm);
            }
        }
        report
            .changed_files
            .extend(toggle(&mut tx, &roots, &mut m, enabled)?);
        // Its extensions that went off with it come back on with it, as far as nothing is in their way.
        let extensions = if enabled {
            m.extensions.clone()
        } else {
            vec![]
        };
        state.mods.insert(key.into(), m);
        for k in extensions {
            if let Some(mut x) = state.mods.get(&k).cloned()
                && !x.enabled
                && x.off_with.as_deref() == Some(key)
                && check_enable_conflicts(&state, &x).is_ok()
            {
                report
                    .changed_files
                    .extend(toggle(&mut tx, &roots, &mut x, true)?);
                report.done.push(format!("on:{k}"));
                state.mods.insert(k, x);
            }
        }
        settle(&mut tx, &self.dirs, &mut state, &roots, &mut report)?;
        tx.commit(&state)?;
        report
            .done
            .push(format!("{}:{key}", if enabled { "on" } else { "off" }));
        Ok(report)
    }

    /// Updates to `version` (default: newest). The same call with an older version is "restore previous".
    pub fn update(
        &self,
        t: Target,
        catalog: &Catalog,
        key: &str,
        version: Option<&str>,
        progress: Progress,
    ) -> Result<Report> {
        // A mod that another one took the place of: that one comes in instead. Gone already when the mod
        // both belong to was updated just before.
        let key = match catalog.replacement(key) {
            Some(_) if !self.state(t)?.mods.contains_key(key) => return Ok(Report::default()),
            Some(cm) => cm.key.as_str(),
            None => key,
        };
        let plan = self.plan_install(t, catalog, key, version)?;
        if let Some(why) = plan.blocked {
            return Err(Error::Conflict(why));
        }
        self.apply(t, catalog, &plan.steps, &[], progress)
    }

    /// Downloads and checks the files a change would need into the library, without touching
    /// the build, so "Update all" can fetch the next mod while the current one is placed. Does
    /// nothing when the plan is blocked or has nothing to fetch; an error here leaves the
    /// download to the real update, which asks again.
    pub fn prefetch(
        &self,
        t: Target,
        catalog: &Catalog,
        key: &str,
        version: Option<&str>,
        progress: Progress,
    ) -> Result<()> {
        let key = match catalog.replacement(key) {
            Some(_) if !self.state(t)?.mods.contains_key(key) => return Ok(()),
            Some(cm) => cm.key.as_str(),
            None => key,
        };
        let plan = self.plan_install(t, catalog, key, version)?;
        if plan.blocked.is_some() {
            return Ok(());
        }
        for s in &plan.steps {
            if s.action == Action::Nothing {
                continue;
            }
            let Some(mut v) = catalog
                .get(&s.key)
                .and_then(|cm| cm.entry.version(&s.version))
                .cloned()
            else {
                continue;
            };
            self.fetch_placeable(&s.key, &s.version, &mut v, progress)?;
        }
        Ok(())
    }

    /// The version to go back to: the newest one older than the installed one.
    pub fn previous_version(
        &self,
        t: Target,
        catalog: &Catalog,
        key: &str,
    ) -> Result<Option<String>> {
        let state = self.state(t)?;
        let Some(m) = state.mods.get(key) else {
            return Ok(None);
        };
        let Some(cm) = catalog.get(key) else {
            return Ok(None);
        };
        Ok(cm
            .entry
            .versions
            .iter()
            .filter(|v| compare_versions(&v.version, &m.version) == std::cmp::Ordering::Less)
            .filter(|v| v.available || library::get(&self.dirs, key, &v.version).is_some())
            .max_by(|a, b| compare_versions(&a.version, &b.version))
            .map(|v| v.version.clone()))
    }

    /// Removes a mod: only files that still match what aVIary put there; changed files go to backups.
    /// Files that were in the way are put back. Fails if other mods need it, unless `cascade`.
    pub fn uninstall(&self, t: Target, key: &str, cascade: bool) -> Result<Report> {
        let (roots, mut state) = self.prepare(t)?;
        let m = state
            .mods
            .get(key)
            .cloned()
            .ok_or_else(|| Error::NotFound(key.into()))?;
        // Mods that run on its copy of a helper go back to the helper when it is installed; the others
        // go with it.
        let moves_back = |d: &InstalledMod| state.goes_back_to_helper(d, key);
        let back: Vec<String> = state
            .dependents(key)
            .into_iter()
            .filter(|d| moves_back(d))
            .map(|d| d.key.clone())
            .collect();
        let dependents: Vec<String> = state
            .dependents(key)
            .into_iter()
            .filter(|d| !moves_back(d))
            .map(|d| d.key.clone())
            .collect();
        if !dependents.is_empty() && !cascade {
            let names: Vec<String> = dependents
                .iter()
                .filter_map(|k| state.mods.get(k).map(|m| m.name.clone()))
                .collect();
            return Err(Error::Conflict(format!("needed by: {}", names.join(", "))));
        }
        let mut report = Report::default();
        let mut tx = Tx::begin(&self.dirs, &t.install.id, "uninstall")?;
        for k in &back {
            relocate(&mut tx, &self.dirs, &mut state, &roots, k, None)?;
            report.moved_back.push(state.mods[k].name.clone());
        }
        let mut extra_dirs = vec![];
        for k in dependents.iter().chain(std::iter::once(&key.to_string())) {
            let mm = if k == key {
                m.clone()
            } else {
                state.mods[k].clone()
            };
            take_out(
                &mut tx,
                &self.dirs,
                &mut state,
                &roots,
                &mm,
                &mut report,
                &mut extra_dirs,
            )?;
            report.done.push(format!("uninstall:{k}"));
        }
        settle(&mut tx, &self.dirs, &mut state, &roots, &mut report)?;
        if let Some(sm) = state.safe_mode.as_mut() {
            sm.ours.retain(|k| state.mods.contains_key(k));
        }
        tx.commit(&state)?;
        self.remove_extra_dirs(&extra_dirs);
        Ok(report)
    }

    fn remove_extra_dirs(&self, dirs: &[PathBuf]) {
        for d in dirs {
            if let Err(e) = crate::extras::remove_extra_dir(&self.dirs, d) {
                tracing::warn!("could not remove an extra's folder: {e}");
            }
        }
    }

    // ----- manually placed files -------------------------------------------------------------------

    /// Mod files in the build that aVIary did not put there: `.dll`/`.asi` in the mods folder and known
    /// loader names beside the exe, and what VISE loads from its own folders. Nothing else is ever
    /// shown or touched.
    pub fn foreign(&self, t: Target) -> Result<Vec<ForeignFile>> {
        let state = self.state(t)?;
        self.foreign_in(t, &state)
    }

    /// [`Engine::foreign`] with the state already read, so a caller that has it reads it once.
    fn foreign_in(&self, t: Target, state: &InstallState) -> Result<Vec<ForeignFile>> {
        let roots = t.roots();
        let ours: HashSet<String> = state
            .mods
            .values()
            .flat_map(|m| m.files.iter().map(|f| lower(&f.path)))
            .collect();
        let mut out = vec![];
        let mut consider = |tp: TokenPath, path: &Path| {
            let name = tp.file_name().to_string();
            let (base, enabled) = match name.strip_suffix(".off") {
                Some(b) => (
                    TokenPath {
                        root: tp.root,
                        rel: tp.rel.trim_end_matches(".off").to_string(),
                    },
                    b.is_empty(),
                ),
                None => (tp.clone(), true),
            };
            let enabled = enabled && !name.ends_with(".off");
            if ours.contains(&lower(&base)) {
                return;
            }
            let meta = std::fs::metadata(path).ok();
            let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            // A copied file keeps the date its maker saved it; "created" is when it got here.
            let added = meta
                .and_then(|m| m.created().or_else(|_| m.modified()).ok())
                .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339());
            let beside = beside(&roots, &base, &ours)
                .iter()
                .filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
                .collect();
            let off_for = state
                .foreign_off_for
                .iter()
                .find(|(p, _)| p.eq_ignore_ascii_case(&base.to_string()))
                .and_then(|(_, by)| state.mods.get(by))
                .map(|m| m.name.clone());
            // A package is known by its folder, not by the manifest every package has.
            let name = match base.rel.rsplit('/').nth(1) {
                Some(dir) if base.root == RootToken::Exe && base.file_name() == "vise.mod.json" => {
                    dir.to_string()
                }
                _ => base.file_name().to_string(),
            };
            out.push(ForeignFile {
                path: base.to_string(),
                name,
                enabled,
                size,
                off_for,
                added,
                beside,
            });
        };
        let loadable = |n: &str| {
            let n = n.to_lowercase();
            let n = n.trim_end_matches(".off");
            n.ends_with(".dll") || n.ends_with(".asi")
        };
        if roots.mods.is_dir() {
            for e in walkdir::WalkDir::new(&roots.mods)
                .max_depth(2)
                .into_iter()
                .filter_map(|e| e.ok())
            {
                if e.file_type().is_file()
                    && loadable(&e.file_name().to_string_lossy())
                    && let Some(tp) = to_token(&roots, e.path())
                {
                    consider(tp, e.path());
                }
            }
        }
        if t.build.exe_files
            && let Ok(rd) = std::fs::read_dir(&roots.exe)
        {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_lowercase();
                let bare = n.trim_end_matches(".off");
                if PROXY_NAMES.contains(&bare) && e.path().is_file() {
                    consider(
                        TokenPath {
                            root: RootToken::Exe,
                            rel: e.file_name().to_string_lossy().to_string(),
                        },
                        &e.path(),
                    );
                }
            }
            for (folder, depth) in [("plugins", 1), ("packages", 2), ("scripts", 1)] {
                for e in walkdir::WalkDir::new(roots.exe.join(folder))
                    .min_depth(depth)
                    .max_depth(depth)
                    .into_iter()
                    .filter_map(|e| e.ok())
                    .filter(|e| e.file_type().is_file())
                {
                    if let Some(tp) = to_token(&roots, e.path())
                        && tp.root == RootToken::Exe
                        && vise_file(tp.rel.trim_end_matches(".off"))
                    {
                        consider(tp, e.path());
                    }
                }
            }
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        out.dedup_by(|a, b| a.path.eq_ignore_ascii_case(&b.path));
        Ok(out)
    }

    /// Switches a manually placed file on or off by renaming it to/from `.off`.
    pub fn set_foreign_enabled(&self, t: Target, path: &str, enabled: bool) -> Result<()> {
        let (roots, mut state) = self.prepare(t)?;
        let tp = TokenPath::parse(path)?;
        if state.owner_of(&tp).is_some() {
            return Err(Error::Invalid(format!(
                "{path} belongs to an installed mod"
            )));
        }
        if !may_touch_foreign(t, &tp) {
            return Err(Error::Invalid(format!(
                "{path} is not a mod file aVIary may touch"
            )));
        }
        let held = state
            .foreign_off_for
            .iter()
            .find(|(p, _)| p.eq_ignore_ascii_case(&tp.to_string()))
            .map(|(p, by)| (p.clone(), by.clone()));
        if let Some((p, by)) = held {
            match state.mods.get(&by).filter(|m| m.enabled) {
                Some(m) if enabled => {
                    return Err(Error::Conflict(format!(
                        "{} is on and brings its own {}; switch {} off to use this one",
                        m.name,
                        tp.file_name(),
                        m.name
                    )));
                }
                // Switched by hand from now on.
                _ => {
                    state.foreign_off_for.remove(&p);
                }
            }
        }
        let on = tp.resolve(&roots);
        let off = off_path(&on);
        let mut tx = Tx::begin(&self.dirs, &t.install.id, "foreign")?;
        if enabled && off.exists() && !on.exists() {
            tx.mv(&off, &on)?;
            state.foreign_disabled.retain(|p| lower(p) != lower(&tp));
        } else if !enabled && on.exists() && !off.exists() {
            tx.mv(&on, &off)?;
            if !state
                .foreign_disabled
                .iter()
                .any(|p| lower(p) == lower(&tp))
            {
                state.foreign_disabled.push(tp);
            }
        }
        tx.commit(&state)
    }

    /// The files of a manually placed mod on disk: the file itself (also when it is off) and what
    /// belongs to it. A package is its whole folder.
    pub fn foreign_files(&self, t: Target, path: &str) -> Result<Vec<PathBuf>> {
        let state = self.state(t)?;
        let tp = TokenPath::parse(path)?;
        if state.owner_of(&tp).is_some() || !may_touch_foreign(t, &tp) {
            return Err(Error::Invalid(format!(
                "{path} is not a mod file you placed yourself"
            )));
        }
        let roots = t.roots();
        let on = tp.resolve(&roots);
        let main = [off_path(&on), on.clone()]
            .into_iter()
            .filter(|p| p.is_file())
            .collect::<Vec<_>>();
        if main.is_empty() {
            return Err(Error::NotFound(path.to_string()));
        }
        let ours: HashSet<String> = state
            .mods
            .values()
            .flat_map(|m| m.files.iter().map(|f| lower(&f.path)))
            .collect();
        if tp.file_name().eq_ignore_ascii_case("vise.mod.json")
            && let Some(dir) = on.parent()
        {
            let prefix = lower(&tp);
            let prefix = prefix.trim_end_matches("vise.mod.json");
            if !ours.iter().any(|f| f.starts_with(prefix)) {
                return Ok(vec![dir.to_path_buf()]);
            }
        }
        Ok(main.into_iter().chain(beside(&roots, &tp, &ours)).collect())
    }

    /// Removes a manually placed mod. `discard` gets the files and puts them in the recycle bin, so
    /// a mod that is nowhere else can still be taken back.
    pub fn remove_foreign(
        &self,
        t: Target,
        path: &str,
        discard: &dyn Fn(&[PathBuf]) -> Result<()>,
    ) -> Result<()> {
        let (_, mut state) = self.prepare(t)?;
        let files = self.foreign_files(t, path)?;
        discard(&files)?;
        let tp = TokenPath::parse(path)?;
        state.foreign_disabled.retain(|p| lower(p) != lower(&tp));
        state
            .foreign_off_for
            .retain(|p, _| !p.eq_ignore_ascii_case(&tp.to_string()));
        if let Some(sm) = state.safe_mode.as_mut() {
            sm.foreign.retain(|p| lower(p) != lower(&tp));
        }
        Tx::begin(&self.dirs, &t.install.id, "foreign")?.commit(&state)
    }

    // ----- safe mode --------------------------------------------------------------------------------

    /// "Play without mods": switches every mod off (ours and manually placed) and remembers which.
    pub fn safe_mode_on(&self, t: Target) -> Result<SafeMode> {
        let foreign = self.foreign(t)?;
        let (roots, mut state) = self.prepare(t)?;
        if let Some(sm) = &state.safe_mode {
            return Ok(sm.clone());
        }
        let mut sm = SafeMode {
            since: now(),
            ..Default::default()
        };
        let mut tx = Tx::begin(&self.dirs, &t.install.id, "safe_mode_on")?;
        let keys: Vec<String> = state
            .mods
            .values()
            .filter(|m| m.enabled)
            .map(|m| m.key.clone())
            .collect();
        for k in keys {
            let mut m = state.mods[&k].clone();
            toggle(&mut tx, &roots, &mut m, false)?;
            state.mods.insert(k.clone(), m);
            sm.ours.push(k);
        }
        for f in foreign.iter().filter(|f| f.enabled) {
            let tp = TokenPath::parse(&f.path)?;
            let on = tp.resolve(&roots);
            let off = off_path(&on);
            if on.exists() && !off.exists() {
                tx.mv(&on, &off)?;
                sm.foreign.push(tp);
            }
        }
        state.safe_mode = Some(sm.clone());
        tx.commit(&state)?;
        Ok(sm)
    }

    /// Switches back on what safe mode switched off.
    pub fn safe_mode_off(&self, t: Target) -> Result<()> {
        let (roots, mut state) = self.prepare(t)?;
        let Some(sm) = state.safe_mode.clone() else {
            return Ok(());
        };
        let mut tx = Tx::begin(&self.dirs, &t.install.id, "safe_mode_off")?;
        for k in &sm.ours {
            if let Some(mut m) = state.mods.get(k).cloned().filter(|m| !m.enabled) {
                toggle(&mut tx, &roots, &mut m, true)?;
                state.mods.insert(k.clone(), m);
            }
        }
        for tp in &sm.foreign {
            let on = tp.resolve(&roots);
            let off = off_path(&on);
            if off.exists() && !on.exists() {
                tx.mv(&off, &on)?;
            }
        }
        state.safe_mode = None;
        settle(
            &mut tx,
            &self.dirs,
            &mut state,
            &roots,
            &mut Report::default(),
        )?;
        tx.commit(&state)
    }

    // ----- repair ----------------------------------------------------------------------------------

    /// What is on disk right after starting: the installed mods, the files aVIary did not put
    /// there, and what an interrupted change left behind. The file checks and the folder walk
    /// run next to each other.
    pub fn health(&self, t: Target) -> Result<Health> {
        let recovery = tx::recover(&self.dirs, &t.install.id)?;
        let state = self.state(t)?;
        let roots = t.roots();
        let roots_missing = !t.install.exe.is_file();
        let memory = load_hash_memory_once(&self.dirs);
        let (problems, foreign) = std::thread::scope(|sc| {
            let foreign = (!roots_missing).then(|| sc.spawn(|| self.foreign_in(t, &state)));
            let problems = if roots_missing {
                Vec::new()
            } else {
                self.check_files(&state, &roots)
            };
            let foreign = foreign
                .map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
                .unwrap_or_else(|| Ok(Vec::new()));
            (problems, foreign)
        });
        let foreign = foreign?;
        if !roots_missing {
            crate::crypto::save_hash_memory(&memory);
        }
        Ok(Health {
            state,
            foreign,
            repair: RepairReport {
                recovery,
                problems,
                roots_missing,
            },
        })
    }

    /// Finishes or undoes an interrupted change, then compares the state with the disk.
    pub fn repair(&self, t: Target) -> Result<RepairReport> {
        let recovery = tx::recover(&self.dirs, &t.install.id)?;
        let state = self.state(t)?;
        let roots = t.roots();
        let roots_missing = !t.install.exe.is_file();
        let memory = load_hash_memory_once(&self.dirs);
        let problems = if roots_missing {
            Vec::new()
        } else {
            self.check_files(&state, &roots)
        };
        if !roots_missing {
            crate::crypto::save_hash_memory(&memory);
        }
        Ok(RepairReport {
            recovery,
            problems,
            roots_missing,
        })
    }

    /// Every file of the installed mods that is gone or no longer what aVIary put there. The
    /// hashes run side by side on as many threads as the machine offers (at most eight): looking
    /// at a build with gigabytes of mods after an update is otherwise one long read on one thread.
    /// The problems come back in the order of the mods and their files, not of the threads.
    fn check_files(&self, state: &InstallState, roots: &Roots) -> Vec<Problem> {
        struct Check<'a> {
            m: &'a InstalledMod,
            f: &'a FileRecord,
            path: PathBuf,
            meta: Option<std::fs::Metadata>,
            kept: bool,
        }
        let disabled = disabled_files(state);
        let checks: Vec<Check> = state
            .mods
            .values()
            .flat_map(|m| {
                let dirs = &self.dirs;
                let disabled = &disabled;
                m.files.iter().map(move |f| {
                    let (path, meta) = resolve_copy(dirs, state, roots, m, f, disabled);
                    Check {
                        m,
                        f,
                        path,
                        meta,
                        kept: may_differ(m, &f.path),
                    }
                })
            })
            .collect();
        let kind = |c: &Check| -> Option<ProblemKind> {
            let fetched;
            let meta = match c.meta.as_ref() {
                Some(m) => m,
                None => match std::fs::metadata(&c.path) {
                    Ok(m) => {
                        fetched = m;
                        &fetched
                    }
                    Err(_) => {
                        forget_missing(&self.dirs, state, roots, c.m, c.f, &c.path);
                        return Some(ProblemKind::Missing);
                    }
                },
            };
            if c.kept {
                return None;
            }
            if crate::crypto::sha256_file_seen_meta(&c.path, meta)
                .ok()
                .as_deref()
                != Some(c.f.sha256.as_str())
            {
                Some(ProblemKind::Changed)
            } else {
                None
            }
        };
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .min(8)
            .min(checks.len());
        let found: Vec<Option<ProblemKind>> = if threads <= 1 {
            checks.iter().map(&kind).collect()
        } else {
            let next = AtomicUsize::new(0);
            let kind = &kind;
            let parts: Vec<Vec<(usize, Option<ProblemKind>)>> = std::thread::scope(|sc| {
                let handles: Vec<_> = (0..threads)
                    .map(|_| {
                        sc.spawn(|| {
                            let mut mine = Vec::new();
                            loop {
                                let i = next.fetch_add(1, Ordering::Relaxed);
                                if i >= checks.len() {
                                    break;
                                }
                                mine.push((i, kind(&checks[i])));
                            }
                            mine
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
                    .collect()
            });
            let mut out = vec![None; checks.len()];
            for (i, k) in parts.into_iter().flatten() {
                out[i] = k;
            }
            out
        };
        let mut problems = Vec::new();
        for (c, k) in checks.iter().zip(found) {
            if let Some(kind) = k {
                problems.push(Problem {
                    key: c.m.key.clone(),
                    name: c.m.name.clone(),
                    path: c.f.path.to_string(),
                    kind,
                });
            }
        }
        problems
    }

    /// Puts back missing and changed files of a mod from the library (downloading again if needed).
    /// A changed file goes to the backups first.
    pub fn fix(
        &self,
        t: Target,
        catalog: &Catalog,
        key: &str,
        progress: Progress,
    ) -> Result<Report> {
        let (roots, mut state) = self.prepare(t)?;
        self.cancel.check()?;
        let m = state
            .mods
            .get(key)
            .cloned()
            .ok_or_else(|| Error::NotFound(key.into()))?;
        let item = match library::get(&self.dirs, key, &m.version) {
            Some(i) => i,
            None => {
                let cm = catalog
                    .get(key)
                    .ok_or_else(|| Error::NotFound(key.into()))?;
                let v = cm
                    .entry
                    .version(&m.version)
                    .ok_or_else(|| Error::NotFound(format!("{key} {}", m.version)))?;
                library::ensure(
                    self.http.as_ref(),
                    &self.dirs,
                    key,
                    &m.version,
                    &v.asset,
                    progress,
                    &self.cancel,
                )?
            }
        };
        let mut report = Report::default();
        self.cancel.check()?;
        let mut tx = Tx::begin(&self.dirs, &t.install.id, "fix")?;
        let mut updated = m.clone();
        let disabled = disabled_files(&state);
        for f in updated.files.iter_mut() {
            let p = current_copy(&self.dirs, &state, &roots, &m, f, &disabled);
            if p.exists() {
                if f.from.is_empty() || may_differ(&m, &f.path) || sha256_file(&p)? == f.sha256 {
                    continue;
                }
                let src = item.file(&f.from);
                if !src.is_file() {
                    return Err(Error::NotFound(f.from.clone()));
                }
                let dest = self.dirs.backups().join(&state.install_id).join(format!(
                    "changed/{}/{}{}",
                    tx.id(),
                    f.path.root.dir_name(),
                    f.path.rel
                ));
                tx.mv(&p, &dest)?;
                tx.copy(&src, &p)?;
                crate::crypto::forget_hash(&p);
                if let Some(h) = item.meta.file_hashes.get(&f.from) {
                    f.sha256 = h.clone();
                }
                report.done.push(format!("replaced:{}", f.path));
                continue;
            }
            // A copy aVIary set aside by mistake as someone else's file (an earlier clash over a
            // shared name such as `ViceHook.dll`): it is this mod's own, so it goes back.
            let found = state.backups.iter().position(|b| {
                b.sha256 == f.sha256
                    && (lower(&b.original) == lower(&f.path)
                        || lower(&b.original) == format!("{}.off", lower(&f.path)))
            });
            if let Some(i) = found {
                let b = state.backups.remove(i);
                let src = self
                    .dirs
                    .backups()
                    .join(&state.install_id)
                    .join(b.stored.replace('/', std::path::MAIN_SEPARATOR_STR));
                if src.exists() {
                    tx.mv(&src, &p)?;
                    report.done.push(format!("restored:{}", f.path));
                    continue;
                }
            }
            if !f.from.is_empty() {
                let src = item.file(&f.from);
                if let Some(parent) = p.parent() {
                    for d in tx.mkdirs(parent)? {
                        if let Some(tp) = to_token(&roots, &d) {
                            state.created_dirs.push(tp);
                        }
                    }
                }
                tx.copy(&src, &p)?;
                f.sha256 = item
                    .meta
                    .file_hashes
                    .get(&f.from)
                    .cloned()
                    .unwrap_or_default();
                report.done.push(format!("restored:{}", f.path));
            }
        }
        state.mods.insert(key.into(), updated);
        tx.commit(&state)?;
        Ok(report)
    }

    // ----- mod lists ------------------------------------------------------------------------------

    /// The install's mod lists; the active one shows what is on now.
    pub fn lists(&self, t: Target) -> Result<crate::lists::ListsView> {
        Ok(crate::lists::view(&self.state(t)?))
    }

    /// Saves a list: `mods` given, or what is on right now. Changes no files.
    pub fn save_list(
        &self,
        t: Target,
        name: &str,
        mods: Option<Vec<String>>,
    ) -> Result<crate::lists::ListsView> {
        let name = crate::lists::check_name(name)?;
        let mut state = self.state(t)?; // no files change: fine while the game runs
        let mods = mods.unwrap_or_else(|| crate::lists::current(&state));
        Self::keep_active_list(&mut state);
        match state.lists.iter_mut().find(|l| l.name == name) {
            Some(l) => l.mods = mods,
            None => state.lists.push(crate::lists::ModList { name, mods }),
        }
        state.save(&self.dirs)?;
        Ok(crate::lists::view(&state))
    }

    pub fn rename_list(&self, t: Target, from: &str, to: &str) -> Result<crate::lists::ListsView> {
        let to = crate::lists::check_name(to)?;
        let mut state = self.state(t)?;
        Self::keep_active_list(&mut state);
        if state.lists.iter().any(|l| l.name == to) {
            return Err(Error::Conflict(format!(
                "there is already a list called {to}"
            )));
        }
        let l = state
            .lists
            .iter_mut()
            .find(|l| l.name == from)
            .ok_or_else(|| Error::NotFound(from.into()))?;
        l.name = to.clone();
        if crate::lists::active_name(&state) == from {
            state.active_list = Some(to);
        }
        state.save(&self.dirs)?;
        Ok(crate::lists::view(&state))
    }

    /// Deletes a list (not the active one; switch first). Mods stay installed.
    pub fn delete_list(&self, t: Target, name: &str) -> Result<crate::lists::ListsView> {
        let mut state = self.state(t)?;
        if crate::lists::active_name(&state) == name {
            return Err(Error::Invalid(
                "switch to another list before deleting this one".into(),
            ));
        }
        state.lists.retain(|l| l.name != name);
        state.save(&self.dirs)?;
        Ok(crate::lists::view(&state))
    }

    /// Keeps a mod at its version (no updates offered) or offers updates again. Changes no files.
    pub fn set_pinned(&self, t: Target, key: &str, pinned: bool) -> Result<()> {
        let mut state = self.state(t)?;
        if !state.mods.contains_key(key) {
            return Err(Error::NotFound(key.into()));
        }
        if pinned {
            state.pinned.insert(key.into());
        } else {
            state.pinned.remove(key);
        }
        state.save(&self.dirs)
    }

    /// Stores what is on now in the active list, so switching back restores it.
    fn keep_active_list(state: &mut InstallState) {
        let active = crate::lists::active_name(state);
        let now = crate::lists::current(state);
        match state.lists.iter_mut().find(|l| l.name == active) {
            Some(l) => l.mods = now,
            None => state.lists.insert(
                0,
                crate::lists::ModList {
                    name: active,
                    mods: now,
                },
            ),
        }
    }

    /// Switches to a list: its mods (and the helpers they need) on, every other switchable mod off.
    /// Mods in the list that are not installed are reported as `missing:<key>`.
    pub fn switch_list(&self, t: Target, name: &str) -> Result<Report> {
        let (roots, mut state) = self.prepare(t)?;
        if state.safe_mode.is_some() {
            return Err(Error::Invalid(
                "\"Play without mods\" is on; switch it off first".into(),
            ));
        }
        Self::keep_active_list(&mut state);
        let list = state
            .lists
            .iter()
            .find(|l| l.name == name)
            .cloned()
            .ok_or_else(|| Error::NotFound(name.into()))?;
        let mut report = Report::default();
        // What must be on: the list's mods and, recursively, what they need.
        let mut want: Vec<String> = vec![];
        let mut todo: Vec<String> = list.mods.clone();
        while let Some(k) = todo.pop() {
            if want.contains(&k) {
                continue;
            }
            match state.mods.get(&k) {
                Some(m) => {
                    todo.extend(m.requires.iter().cloned());
                    want.push(k);
                }
                // A helper that is not installed, but that an installed mod brings a copy of.
                None => match state
                    .mods
                    .values()
                    .find(|p| p.provides.iter().any(|x| x.key == k))
                {
                    Some(p) => todo.push(p.key.clone()),
                    None => report.done.push(format!("missing:{k}")),
                },
            }
        }
        let mut tx = Tx::begin(&self.dirs, &t.install.id, "switch_list")?;
        let keys: Vec<String> = crate::lists::switchable(&state)
            .map(|m| m.key.clone())
            .collect();
        for k in keys.iter().filter(|k| !want.contains(k)) {
            let mut m = state.mods[k].clone();
            if m.enabled {
                report
                    .changed_files
                    .extend(toggle(&mut tx, &roots, &mut m, false)?);
                report.done.push(format!("off:{k}"));
                state.mods.insert(k.clone(), m);
            }
        }
        for k in &want {
            let mut m = state.mods[k].clone();
            if !m.enabled {
                check_enable_conflicts(&state, &m)?;
                report
                    .changed_files
                    .extend(toggle(&mut tx, &roots, &mut m, true)?);
                report.done.push(format!("on:{k}"));
                state.mods.insert(k.clone(), m);
            }
        }
        state.active_list = Some(name.to_string());
        settle(&mut tx, &self.dirs, &mut state, &roots, &mut report)?;
        tx.commit(&state)?;
        Ok(report)
    }

    /// One of a mod's programs, ready to start: only a file aVIary placed for that mod, while the
    /// mod is on, and only if it is still the exact file that was placed.
    pub fn program(&self, t: Target, key: &str, index: usize) -> Result<RunProgram> {
        let roots = self.check_roots(t)?;
        let state = self.state(t)?;
        let m = state
            .mods
            .get(key)
            .ok_or_else(|| Error::NotFound(key.into()))?;
        if !m.enabled {
            return Err(Error::Invalid(format!("{} is switched off", m.name)));
        }
        let p = m
            .programs
            .get(index)
            .ok_or_else(|| Error::NotFound(format!("program {index} of {key}")))?;
        let f = m
            .files
            .iter()
            .find(|f| f.path == p.path)
            .ok_or_else(|| Error::NotFound(p.path.to_string()))?;
        let path = p.path.resolve(&roots);
        if !crate::archive::is_program(&path.to_string_lossy()) || sha256_file(&path)? != f.sha256 {
            return Err(Error::Invalid(format!(
                "{} changed since aVIary placed it; repair or reinstall {} first",
                p.path, m.name
            )));
        }
        Ok(RunProgram { path, args: vec![] })
    }

    /// The installer of a mod that its own installer puts in place, from aVIary's checked library
    /// copy: to install (`uninstall` false, the version in the catalog) or to take it out.
    pub fn installer(
        &self,
        t: Target,
        catalog: &Catalog,
        key: &str,
        uninstall: bool,
    ) -> Result<RunProgram> {
        let state = self.state(t)?;
        let m = state
            .mods
            .get(key)
            .ok_or_else(|| Error::NotFound(key.into()))?;
        let rec = m
            .installer
            .as_ref()
            .ok_or_else(|| Error::Invalid(format!("{} has no installer", m.name)))?;
        let item = library::get(&self.dirs, key, &m.version)
            .ok_or_else(|| Error::NotFound(format!("the download of {} {}", m.name, m.version)))?;
        let path = item.file(&rec.file);
        let want = item
            .meta
            .file_hashes
            .get(&rec.file)
            .cloned()
            .unwrap_or_default();
        if !archive_is_program(&rec.file) || want.is_empty() || sha256_file(&path)? != want {
            return Err(Error::Invalid(format!(
                "the installer of {} is not the file aVIary checked",
                m.name
            )));
        }
        let args = if uninstall {
            rec.uninstall_args.clone()
        } else {
            catalog
                .get(key)
                .and_then(|cm| cm.entry.version(&m.version))
                .and_then(|v| v.installer.as_ref())
                .map(|i| i.install_args.clone())
                .unwrap_or_default()
        };
        Ok(RunProgram { path, args })
    }

    /// Whether a mod that its own installer puts in place is there now: the installer can be closed
    /// halfway. `None` when the list does not say which files to look for.
    pub fn installer_placed(
        &self,
        t: Target,
        catalog: &Catalog,
        key: &str,
    ) -> Result<Option<bool>> {
        let state = self.state(t)?;
        let m = state
            .mods
            .get(key)
            .ok_or_else(|| Error::NotFound(key.into()))?;
        let placed = catalog
            .get(key)
            .and_then(|cm| cm.entry.version(&m.version))
            .and_then(|v| v.installer.as_ref())
            .map(|i| i.placed.as_slice())
            .unwrap_or_default();
        if placed.is_empty() {
            return Ok(None);
        }
        let roots = t.roots();
        for p in placed {
            if TokenPath::parse(p)?.resolve(&roots).exists() {
                return Ok(Some(true));
            }
        }
        Ok(Some(false))
    }

    /// Where the "Play" button should point: the build's own launcher when known.
    pub fn play_target(&self, t: Target) -> Option<PathBuf> {
        let play = t.build.play.as_ref()?;
        let roots = t.roots();
        let at = |p: &str| crate::paths::expand_build_template(p, &roots.exe, &roots.root);
        if play.unless.as_deref().is_some_and(|p| at(p).is_file()) {
            return None;
        }
        let p = at(&play.path);
        if p.is_file() {
            return Some(p);
        }
        fork_launcher(&t.install.exe).filter(|p| p.is_file())
    }
}

/// The launcher a renamed fork ships beside its program: `vodka-next.exe` → `vodka-next-launcher.exe`.
fn fork_launcher(exe: &Path) -> Option<PathBuf> {
    let stem = exe.file_stem()?.to_string_lossy();
    Some(exe.with_file_name(format!("{stem}-launcher.exe")))
}

/// Whether aVIary may switch or remove this file, which it did not place.
fn may_touch_foreign(t: Target, tp: &TokenPath) -> bool {
    let name = tp.file_name().to_lowercase();
    match tp.root {
        RootToken::Mods => name.ends_with(".dll") || name.ends_with(".asi"),
        RootToken::Exe => {
            t.build.exe_files && (PROXY_NAMES.contains(&name.as_str()) || vise_file(&tp.rel))
        }
        _ => false,
    }
}

/// Settings, logs and the like of a manually placed mod: files beside it with its own name.
fn beside(roots: &Roots, tp: &TokenPath, ours: &HashSet<String>) -> Vec<PathBuf> {
    const KINDS: [&str; 7] = ["json", "ini", "toml", "cfg", "txt", "log", "png"];
    let path = tp.resolve(roots);
    // A loader beside the game's exe has a name the game or the build uses too (`version.txt`).
    if tp.root == RootToken::Exe && !tp.rel.contains('/')
        || tp.file_name().eq_ignore_ascii_case("vise.mod.json")
    {
        return vec![];
    }
    KINDS
        .iter()
        .map(|k| path.with_extension(k))
        .filter(|p| p.is_file() && to_token(roots, p).is_some_and(|f| !ours.contains(&lower(&f))))
        .collect()
}

/// Files by hand in VISE's folders that aVIary may switch: a plugin right in `plugins`, a script right
/// in `scripts` (those in its subfolders are parts of one), or the manifest of a package
/// (`packages/<name>/vise.mod.json`; VISE skips a package folder without it).
fn vise_file(rel: &str) -> bool {
    let rel = rel.to_lowercase();
    let parts: Vec<&str> = rel.split('/').collect();
    match parts.as_slice() {
        ["plugins", f] => f.ends_with(".asi") || f.ends_with(".dll"),
        ["scripts", f] => f.ends_with(".luau") || f.ends_with(".lua"),
        ["packages", dir, "vise.mod.json"] => !dir.starts_with('.'),
        _ => false,
    }
}

fn archive_is_program(p: &str) -> bool {
    crate::archive::is_program(p)
}

/// The targets a version will claim, known before download: claimed files and literal `to` paths.
fn claimed_targets(cm: &CatalogMod, version: &str, state: &InstallState) -> Vec<String> {
    let mut out: Vec<String> = cm
        .entry
        .claims
        .files
        .iter()
        .filter_map(|c| TokenPath::parse(c).ok())
        .map(|t| lower(&t))
        .collect();
    if let Some(v) = cm.entry.version(version) {
        for r in &v.install {
            if let Ok(tp) = TokenPath::parse(&r.to)
                && !tp.is_dir()
            {
                out.push(lower(&tp));
            }
        }
    }
    // A mod already installed also claims what it has on disk.
    if let Some(m) = state.mods.get(&cm.key) {
        out.extend(m.claims.iter().map(lower));
    }
    out.sort();
    out.dedup();
    out
}

/// Whether the list says these two don't go together. Either one may say so: the entry of the mod
/// that was there first often doesn't know the newer one.
fn at_odds(catalog: &Catalog, new: &CatalogMod, there: &InstalledMod) -> bool {
    new.entry.conflicts.contains(&there.id)
        || catalog
            .get(&there.key)
            .is_some_and(|cm| cm.entry.conflicts.contains(&new.entry.id))
}

fn check_enable_conflicts(state: &InstallState, m: &InstalledMod) -> Result<()> {
    let mine: HashSet<String> = m
        .claims
        .iter()
        .map(lower)
        .chain(m.files.iter().map(|f| lower(&f.path)))
        .collect();
    for other in state.mods.values().filter(|o| o.enabled && o.key != m.key) {
        let clash = other
            .claims
            .iter()
            .map(lower)
            .chain(other.files.iter().map(|f| lower(&f.path)))
            .find(|p| mine.contains(p));
        if let Some(p) = clash {
            return Err(Error::Conflict(format!(
                "{} and {} use the same file ({p})",
                m.name, other.name
            )));
        }
    }
    Ok(())
}

/// Where a mod's own copy of a file is now: the name itself while the mod is on; while it is off,
/// `.off`, or its parked copy when `.off` holds another mod's copy (or is missing and a parked one exists).
/// For each lowercased token path, the keys of the disabled mods that have a file there.
type DisabledFiles = HashMap<String, Vec<String>>;

fn disabled_files(state: &InstallState) -> DisabledFiles {
    let mut map: DisabledFiles = HashMap::new();
    for m in state.mods.values().filter(|m| !m.enabled) {
        for f in &m.files {
            let owners = map.entry(lower(&f.path)).or_default();
            if !owners.iter().any(|k| k == &m.key) {
                owners.push(m.key.clone());
            }
        }
    }
    map
}

/// Where a mod's own copy of a file is now: the file itself while the mod is on; while the mod is
/// off, `.off`, or its parked copy when `.off` holds another mod's copy (or is missing and a
/// parked one exists). Also returns the metadata already read for the chosen path, when it was.
fn resolve_copy(
    dirs: &DataDirs,
    state: &InstallState,
    roots: &Roots,
    m: &InstalledMod,
    f: &FileRecord,
    disabled: &DisabledFiles,
) -> (PathBuf, Option<std::fs::Metadata>) {
    let on = f.path.resolve(roots);
    if m.enabled {
        return (on, None);
    }
    let off = off_path(&on);
    let parked = parked_path(dirs, &state.install_id, &m.key, &f.path);
    if let Ok(meta) = std::fs::metadata(&parked) {
        return (parked, Some(meta));
    }
    let off_meta = std::fs::metadata(&off).ok();
    if off_meta.is_some() && off_taken_by_other(disabled, m, f, &off) {
        return (parked, None);
    }
    (off, off_meta)
}

/// Drops cached hashes for a record whose copy is missing. For a disabled mod the resolved copy
/// may be `.off` or parked, so the other places its file could have been cached under are dropped
/// too; no files are statted here.
fn forget_missing(
    dirs: &DataDirs,
    state: &InstallState,
    roots: &Roots,
    m: &InstalledMod,
    f: &FileRecord,
    resolved: &Path,
) {
    crate::crypto::forget_hash(resolved);
    if !m.enabled {
        let on = f.path.resolve(roots);
        let parked = parked_path(dirs, &state.install_id, &m.key, &f.path);
        crate::crypto::forget_hash(&on);
        crate::crypto::forget_hash(&off_path(&on));
        crate::crypto::forget_hash(&parked);
    }
}

fn current_copy(
    dirs: &DataDirs,
    state: &InstallState,
    roots: &Roots,
    m: &InstalledMod,
    f: &FileRecord,
    disabled: &DisabledFiles,
) -> PathBuf {
    resolve_copy(dirs, state, roots, m, f, disabled).0
}

/// Whether the `.off` file at `off` is another switched-off mod's copy rather than `m`'s.
fn off_taken_by_other(
    disabled: &DisabledFiles,
    m: &InstalledMod,
    f: &FileRecord,
    off: &Path,
) -> bool {
    let taken = disabled
        .get(&lower(&f.path))
        .is_some_and(|owners| owners.iter().any(|k| k != &m.key));
    if !taken {
        return false;
    }
    let sha = sha256_file(off).ok();
    sha.as_deref() != Some(f.sha256.as_str())
}

/// Renames a mod's files to/from `.off`, checking each file's hash. Returns files left alone.
fn toggle(tx: &mut Tx, roots: &Roots, m: &mut InstalledMod, enable: bool) -> Result<Vec<String>> {
    let mut skipped = vec![];
    // A mod its own installer put in place cannot be switched; it stays as it is.
    if m.enabled == enable || m.installer.is_some() {
        return Ok(skipped);
    }
    m.off_with = None;
    if !enable {
        crate::ini::apply(tx, roots, &mut m.ini, false)?;
    }
    for f in &m.files {
        let on = f.path.resolve(roots);
        let off = off_path(&on);
        // When `.off` holds another mod's copy of the same file, this mod's copy is parked instead.
        let parked = tx.parked(&m.key, &f.path);
        let keep = may_differ(m, &f.path);
        let ours = |p: &Path| -> Result<bool> { Ok(keep || sha256_file(p)? == f.sha256) };
        if enable {
            let from = if off.exists() && ours(&off)? {
                Some(off)
            } else if parked.exists() {
                Some(parked)
            } else {
                None
            };
            let Some(from) = from else {
                if !on.exists() {
                    skipped.push(f.path.to_string());
                }
                continue;
            };
            if !ours(&from)? || on.exists() {
                skipped.push(f.path.to_string());
                continue;
            }
            tx.mv(&from, &on)?;
            seed_toggled(&on, f, keep);
        } else {
            if !on.exists() {
                if !off.exists() && !parked.exists() {
                    skipped.push(f.path.to_string());
                }
                continue;
            }
            let to = if off.exists() { parked } else { off };
            if !ours(&on)? || to.exists() {
                skipped.push(f.path.to_string());
                continue;
            }
            tx.mv(&on, &to)?;
            seed_toggled(&to, f, keep);
        }
    }
    if enable {
        crate::ini::apply(tx, roots, &mut m.ini, true)?;
    }
    m.enabled = enable;
    m.off_for = None;
    Ok(skipped)
}

/// Warms the hash cache for a file `toggle` just moved to `dest`. Only when `!keep` did `ours`
/// hash the source and compare it with the record, so the recorded sha is known to match what is
/// at `dest`; with `keep_on_update` the content may differ and seeding would hide that.
fn seed_toggled(dest: &Path, f: &FileRecord, keep: bool) {
    if !keep && !f.sha256.is_empty() {
        crate::crypto::remember_hash(dest, &f.sha256);
    }
}

/// Removes a mod's files (into the trash), except `keep`. Files whose hash changed go to backups.
fn remove_files(
    tx: &mut Tx,
    dirs: &DataDirs,
    state: &mut InstallState,
    roots: &Roots,
    m: &InstalledMod,
    keep: &HashSet<String>,
) -> Result<Vec<String>> {
    let mut changed = vec![];
    let mut ini = m.ini.clone();
    crate::ini::apply(tx, roots, &mut ini, false)?;
    for f in &m.files {
        if keep.contains(&lower(&f.path)) {
            continue;
        }
        let on = f.path.resolve(roots);
        let rel = format!("{}{}", f.path.root.dir_name(), f.path.rel);
        // A copy parked because `.off` was taken is only ever this mod's.
        let parked = tx.parked(&m.key, &f.path);
        if parked.exists() {
            tx.trash(&parked, &format!("parked/{rel}"))?;
            continue;
        }
        // Where this mod's file should be first, then the other name (a changed file that could not be
        // renamed) unless another mod holds that name and the file is not this mod's copy.
        let held_by_other = |p: &Path, at_on: bool| {
            let others: Vec<&FileRecord> = state
                .mods
                .values()
                .filter(|o| o.key != m.key && o.enabled == at_on)
                .flat_map(|o| o.files.iter())
                .filter(|g| lower(&g.path) == lower(&f.path))
                .collect();
            if others.is_empty() {
                return false;
            }
            // Ours only when it has our hash and no other owner's.
            let sha = sha256_file(p).ok();
            sha.as_deref() != Some(f.sha256.as_str())
                || others
                    .iter()
                    .any(|g| Some(g.sha256.as_str()) == sha.as_deref())
        };
        let candidates = if m.enabled {
            [(on.clone(), true), (off_path(&on), false)]
        } else {
            [(off_path(&on), false), (on.clone(), true)]
        };
        let Some(p) = candidates
            .into_iter()
            .find(|(p, at_on)| p.exists() && !held_by_other(p, *at_on))
            .map(|(p, _)| p)
        else {
            continue;
        };
        if updates_itself(m, &f.path) || sha256_file(&p)? == f.sha256 {
            tx.trash(&p, &rel)?;
        } else {
            let stored = format!("changed/{}/{}", tx.id(), rel);
            let dest = dirs
                .backups()
                .join(&state.install_id)
                .join(stored.replace('/', std::path::MAIN_SEPARATOR_STR));
            tx.mv(&p, &dest)?;
            changed.push(f.path.to_string());
        }
    }
    Ok(changed)
}

/// Takes an installed mod out: its files, what it had moved aside comes back, and it leaves the lists.
fn take_out(
    tx: &mut Tx,
    dirs: &DataDirs,
    state: &mut InstallState,
    roots: &Roots,
    m: &InstalledMod,
    report: &mut Report,
    extra_dirs: &mut Vec<PathBuf>,
) -> Result<()> {
    report
        .changed_files
        .extend(remove_files(tx, dirs, state, roots, m, &HashSet::new())?);
    restore_backups(tx, dirs, state, roots, &m.key)?;
    for mut x in m.extras.clone() {
        crate::ini::apply(tx, roots, &mut x.ini, false)?;
        extra_dirs.push(x.dir);
    }
    state.mods.remove(&m.key);
    for l in state.lists.iter_mut() {
        l.mods.retain(|x| *x != m.key);
    }
    state.pinned.remove(&m.key);
    Ok(())
}

/// Puts back the files a mod's install moved aside.
fn restore_backups(
    tx: &mut Tx,
    dirs: &DataDirs,
    state: &mut InstallState,
    roots: &Roots,
    key: &str,
) -> Result<()> {
    let mine: Vec<BackupRecord> = state
        .backups
        .iter()
        .filter(|b| b.for_mod == key)
        .cloned()
        .collect();
    for b in mine {
        let src = dirs
            .backups()
            .join(&state.install_id)
            .join(b.stored.replace('/', std::path::MAIN_SEPARATOR_STR));
        let dst = b.original.resolve(roots);
        if src.exists() && !dst.exists() {
            if let Some(parent) = dst.parent() {
                tx.mkdirs(parent)?;
            }
            tx.mv(&src, &dst)?;
            state.backups.retain(|x| x != &b);
        }
    }
    Ok(())
}

/// Removes folders aVIary created that are now empty, deepest first.
fn remove_empty_dirs(tx: &mut Tx, state: &mut InstallState, roots: &Roots) -> Result<()> {
    let mut dirs = state.created_dirs.clone();
    dirs.sort_by_key(|d| {
        std::cmp::Reverse((
            d.root == RootToken::Mods,
            d.rel.matches('/').count(),
            d.rel.len(),
        ))
    });
    // Folders under {mods} before {mods} itself, and {mods} before folders under {exe} that contain it.
    dirs.sort_by_key(|d| std::cmp::Reverse(d.resolve(roots).components().count()));
    for d in dirs {
        let p = d.resolve(roots);
        if !p.exists() || tx.rmdir_if_empty(&p)? {
            state.created_dirs.retain(|x| x != &d);
        }
    }
    Ok(())
}

/// Copies one version's files into the build and returns its state record.
#[allow(clippy::too_many_arguments)]
fn deploy(
    tx: &mut Tx,
    dirs: &DataDirs,
    state: &mut InstallState,
    roots: &Roots,
    build: &BuildDef,
    cm: &CatalogMod,
    v: &ModVersion,
    item: &Item,
    enabled: bool,
    keep: &HashSet<String>,
    report: &mut Report,
) -> Result<InstalledMod> {
    if let Some(i) = &v.installer {
        if !item.file(&i.file).is_file() {
            return Err(Error::Invalid(format!(
                "the installer of {} is not in its download",
                cm.entry.name
            )));
        }
        let mut m = record(cm, v, enabled, vec![], vec![]);
        m.installer = Some(InstallerRecord {
            file: i.file.clone(),
            uninstall_args: i.uninstall_args.clone(),
            uninstall_help: i.uninstall_help.clone(),
        });
        // Only its installer knows what it changes: there is nothing to switch off.
        m.enabled = true;
        return Ok(m);
    }
    let (rules_used, mut claims): (Vec<_>, Vec<TokenPath>) = if v.install.is_empty() {
        let g = item.placing().guess;
        if g.uncertain {
            let only_linux = item.meta.entries.iter().any(|e| e.path.ends_with(".so"))
                && !item.meta.entries.iter().any(|e| {
                    let p = e.path.to_lowercase();
                    p.ends_with(".dll") || p.ends_with(".asi")
                });
            return Err(Error::Invalid(if only_linux {
                format!(
                    "the download of {} only holds a Linux build (.so files)",
                    cm.entry.name
                )
            } else {
                format!("could not work out where the files of {} go", cm.entry.name)
            }));
        }
        (
            g.rules,
            g.claims
                .iter()
                .filter_map(|c| TokenPath::parse(c).ok())
                .collect(),
        )
    } else {
        (v.install.clone(), vec![])
    };
    claims.extend(
        cm.entry
            .claims
            .files
            .iter()
            .filter_map(|c| TokenPath::parse(c).ok()),
    );
    let placements: Vec<Placement> = rules::plan(&rules_used, &item.meta.entries)?;
    if !build.exe_files && placements.iter().any(|p| p.to.root == RootToken::Exe) {
        return Err(Error::Invalid(format!(
            "{} needs files beside the game, which is not possible with {}",
            cm.entry.name, build.name
        )));
    }
    let mut files = vec![];
    for p in &placements {
        // Another installed mod may own this path while it is switched off (its file is `.off`); then the
        // name without `.off` is free. Two mods can never sit on the same name at the same time.
        let other_owners: Vec<&InstalledMod> = state
            .mods
            .values()
            .filter(|m| m.key != cm.key && m.files.iter().any(|f| lower(&f.path) == lower(&p.to)))
            .collect();
        if let Some(owner) = other_owners.iter().find(|o| o.enabled == enabled) {
            return Err(Error::Conflict(format!(
                "{} and {} use the same file ({})",
                cm.entry.name, owner.name, p.to
            )));
        }
        let owned_on = other_owners.iter().any(|o| o.enabled);
        let owned_off = other_owners.iter().any(|o| !o.enabled);
        let on = p.to.resolve(roots);
        let dst = if enabled {
            on.clone()
        } else if owned_off && off_path(&on).exists() {
            tx.parked(&cm.key, &p.to)
        } else {
            off_path(&on)
        };
        let hash = item
            .meta
            .file_hashes
            .get(&p.from)
            .cloned()
            .unwrap_or_default();
        let size = item
            .meta
            .entries
            .iter()
            .find(|e| e.path == p.from)
            .map(|e| e.size)
            .unwrap_or(0);

        if keep.contains(&lower(&p.to)) && (on.exists() || off_path(&on).exists()) {
            // A settings file kept from the previous version: leave it, record what is there.
            let existing = if on.exists() {
                on.clone()
            } else {
                off_path(&on)
            };
            files.push(FileRecord {
                path: p.to.clone(),
                from: p.from.clone(),
                sha256: sha256_file(&existing)?,
                size,
            });
            continue;
        }
        // Something already there that is not ours: set it aside, to be put back on uninstall.
        for (existing, owned) in [(on.clone(), owned_on), (off_path(&on), owned_off)] {
            if existing.exists() && !owned {
                let actual_rel = if existing == on {
                    p.to.clone()
                } else {
                    TokenPath {
                        root: p.to.root,
                        rel: format!("{}.off", p.to.rel),
                    }
                };
                let stored = format!(
                    "foreign/{}/{}{}",
                    tx.id(),
                    p.to.root.dir_name(),
                    actual_rel.rel
                );
                let sha = sha256_file(&existing)?;
                // A switched-off mod's own copy left under the name (an earlier clash over a shared
                // name): it goes to that mod's parked place, not to the backups.
                let parked_owner = other_owners
                    .iter()
                    .filter(|o| !o.enabled)
                    .find(|o| {
                        o.files
                            .iter()
                            .any(|g| lower(&g.path) == lower(&p.to) && g.sha256 == sha)
                            && !parked_path(dirs, &state.install_id, &o.key, &p.to).exists()
                    })
                    .map(|o| o.key.clone());
                if let Some(owner) = parked_owner {
                    tx.mv(&existing, &tx.parked(&owner, &p.to))?;
                    continue;
                }
                let dest = dirs
                    .backups()
                    .join(&state.install_id)
                    .join(stored.replace('/', std::path::MAIN_SEPARATOR_STR));
                tx.mv(&existing, &dest)?;
                state.backups.push(BackupRecord {
                    original: actual_rel.clone(),
                    stored,
                    sha256: sha,
                    for_mod: cm.key.clone(),
                });
                state.foreign_disabled.retain(|x| lower(x) != lower(&p.to));
                report.backed_up.push(actual_rel.to_string());
            }
        }
        if let Some(parent) = dst.parent() {
            for d in tx.mkdirs(parent)? {
                if let Some(tp) = to_token(roots, &d) {
                    state.created_dirs.push(tp);
                }
            }
        }
        tx.copy(&item.file(&p.from), &dst)?;
        files.push(FileRecord {
            path: p.to.clone(),
            from: p.from.clone(),
            sha256: hash,
            size,
        });
    }
    claims.sort();
    claims.dedup();
    let mut m = record(cm, v, enabled, files, claims);
    m.programs = v
        .launch
        .iter()
        .filter_map(|l| {
            m.files
                .iter()
                .find(|f| f.from.eq_ignore_ascii_case(&l.from))
                .map(|f| ProgramRecord {
                    label: l.label.clone(),
                    path: f.path.clone(),
                })
        })
        .collect();
    m.ini = v
        .ini
        .iter()
        .filter_map(|s| {
            Some(IniRecord {
                file: TokenPath::parse(&s.file).ok()?,
                section: s.section.clone(),
                key: s.key.clone(),
                value: s.value.clone(),
                previous: None,
                applied: false,
            })
        })
        .collect();
    if enabled {
        crate::ini::apply(tx, roots, &mut m.ini, true)?;
    }
    Ok(m)
}

/// The state record of a mod about to be placed (files and claims already worked out).
fn record(
    cm: &CatalogMod,
    v: &ModVersion,
    enabled: bool,
    files: Vec<FileRecord>,
    claims: Vec<TokenPath>,
) -> InstalledMod {
    let requires = cm
        .entry
        .requires
        .iter()
        .map(|r| helper_key(&cm.source_id, &r.id))
        .collect::<Vec<_>>();
    let mut how = BTreeMap::new();
    for lang in ["en", "nl"] {
        let s = localized(&cm.entry.how_to_use, lang);
        if !s.is_empty() {
            how.insert(lang.to_string(), s.to_string());
        }
    }
    InstalledMod {
        key: cm.key.clone(),
        id: cm.entry.id.clone(),
        name: cm.entry.name.clone(),
        source: cm.source_id.clone(),
        version: v.version.clone(),
        enabled,
        kind: cm.entry.kind,
        files,
        claims,
        requires,
        extensions: vec![],
        keep_on_update: v
            .keep_on_update
            .iter()
            .filter_map(|k| TokenPath::parse(k).ok())
            .collect(),
        self_updates: self_updates(v),
        installed_at: now(),
        how_to_use: how,
        programs: vec![],
        installer: None,
        ini: vec![],
        extras: vec![],
        off_for: None,
        off_with: None,
        spec: Some(version_spec(v)),
        provides: v
            .provides
            .iter()
            .filter_map(|p| {
                Some(ProvideRecord {
                    key: helper_key(&cm.source_id, &p.id),
                    version: p.version.clone(),
                    plugins: TokenPath::parse(&p.plugins).ok().filter(|t| t.is_dir())?,
                    files: vec![],
                    moves: p
                        .moves
                        .iter()
                        .map(|mv| {
                            Some(MoveRecord {
                                from: TokenPath::parse(&mv.from).ok().filter(|t| t.is_dir())?,
                                to: TokenPath::parse(&mv.to).ok().filter(|t| t.is_dir())?,
                            })
                        })
                        .collect::<Option<Vec<_>>>()?,
                })
            })
            .collect(),
        host: None,
    }
}

/// A copy of a helper that a mod brings, for planning.
struct StandIn {
    helper: String,
    version: String,
    host: String,
}

/// The copies of helpers that mods that are on bring.
fn state_stand_ins(state: &InstallState) -> Vec<StandIn> {
    state
        .mods
        .values()
        .filter(|m| m.enabled)
        .flat_map(|m| {
            m.provides.iter().map(|p| StandIn {
                helper: p.key.clone(),
                version: p.version.clone(),
                host: m.name.clone(),
            })
        })
        .collect()
}

/// The files in the mods folder of each helper `m` brings its own copy of, from the helper's claims.
fn provide_files(m: &mut InstalledMod, catalog: &Catalog) {
    for p in &mut m.provides {
        if let Some(h) = catalog.get(&p.key) {
            p.files = h
                .entry
                .claims
                .files
                .iter()
                .filter_map(|f| TokenPath::parse(f).ok())
                .filter(|f| f.root == RootToken::Mods)
                .collect();
        }
    }
}

fn self_updates(v: &ModVersion) -> Vec<TokenPath> {
    v.self_updates
        .iter()
        .filter_map(|k| TokenPath::parse(k).ok())
        .collect()
}

/// Whether the mod itself puts newer versions of this file in place.
fn updates_itself(m: &InstalledMod, path: &TokenPath) -> bool {
    m.self_updates.iter().any(|k| lower(k) == lower(path))
}

/// Whether this file may be something else than what aVIary placed: a settings file, or one the mod
/// updates itself.
fn may_differ(m: &InstalledMod, path: &TokenPath) -> bool {
    updates_itself(m, path) || m.keep_on_update.iter().any(|k| lower(k) == lower(path))
}

/// Fingerprint of what decides where a version's files go: its rules, the files kept on update and
/// the helpers it brings a copy of.
fn version_spec(v: &ModVersion) -> String {
    let bytes =
        serde_json::to_vec(&(&v.install, &v.keep_on_update, &v.provides)).unwrap_or_default();
    crate::crypto::sha256_bytes(&bytes)
}

/// A project's home page reduced to what tells two links apart: `github.com/owner/repo`.
fn project_of(homepage: &str) -> Option<String> {
    let h = homepage.trim().to_lowercase();
    let h = h
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_start_matches("www.")
        .trim_end_matches('/')
        .trim_end_matches(".git");
    let mut parts = h.split('/');
    let (host, owner, repo) = (parts.next()?, parts.next()?, parts.next()?);
    (!owner.is_empty() && !repo.is_empty()).then(|| format!("{host}/{owner}/{repo}"))
}

/// An installed mod, under another key, of the same project as `dep`.
fn same_project<'a>(
    catalog: &Catalog,
    state: &'a InstallState,
    dep: &CatalogMod,
) -> Option<&'a InstalledMod> {
    let want = project_of(&dep.entry.homepage)?;
    state.mods.values().find(|m| {
        m.key != dep.key
            && catalog
                .get(&m.key)
                .and_then(|c| project_of(&c.entry.homepage))
                .is_some_and(|p| p == want)
    })
}

/// Installed mods that `cm` takes the place of. One kept at its version on purpose stays.
fn replaced_by(cm: &CatalogMod, state: &InstallState) -> Vec<String> {
    cm.entry
        .replaces
        .iter()
        .map(|id| helper_key(&cm.source_id, id))
        .filter(|k| *k != cm.key && state.mods.contains_key(k) && !state.pinned.contains(k))
        .collect()
}

/// The mod that makes `build` load mods, for every mod but that one itself.
fn loader_for<'c>(build: &BuildDef, catalog: &'c Catalog, key: &str) -> Option<&'c CatalogMod> {
    catalog
        .resolve_requirement(crate::catalog::OFFICIAL_ID, build.loader.as_deref()?)
        .filter(|l| l.key != key)
}

/// The key of helper `id` as `requires` holds it for a mod from `source`.
/// A mod the player added (a repo or a file) names helpers of the official list.
pub(crate) fn helper_key(source: &str, id: &str) -> String {
    if source == crate::catalog::OFFICIAL_ID || crate::own::is_own(source) {
        id.to_string()
    } else {
        format!("{source}/{id}")
    }
}

// ----- mods that run on another mod's copy of a helper ---------------------------------------------
//
// VISE brings a ViceHook of its own. While VISE is on, the ViceHook mods that are on run on it: their
// files for `{mods}` move to VISE's plugins folder, and ViceHook itself stays off, since only one
// `ViceHook.dll` can run in the game. Once VISE goes, they move back and ViceHook comes on again.

/// Whether a mod with these files can move to a plugins folder. A `.dll` straight in the mods folder is
/// loaded by the build itself, not by the helper, so a mod with one stays where it is.
fn movable<'a>(mut files: impl Iterator<Item = &'a TokenPath>) -> bool {
    !files.any(|p| {
        p.root == RootToken::Mods && !p.rel.contains('/') && p.rel.to_lowercase().ends_with(".dll")
    })
}

/// The copy of a helper a mod should run on now: one that a mod that is on brings, of a helper this mod
/// needs. An add-on goes where the mod it needs goes: Kerosene's add-ons name Kerosene, not ViceHook.
/// `None`: it runs on the helper itself.
fn wanted_host(state: &InstallState, m: &InstalledMod) -> Option<HostRecord> {
    host_of(state, m, &mut vec![])
}

/// [`wanted_host`]; `seen`: the mods on the way here, for mods that need each other.
fn host_of<'a>(
    state: &'a InstallState,
    m: &'a InstalledMod,
    seen: &mut Vec<&'a str>,
) -> Option<HostRecord> {
    if m.installer.is_some() || seen.contains(&m.key.as_str()) {
        return None;
    }
    seen.push(&m.key);
    let direct = m.requires.iter().find_map(|r| {
        let (p, pr) = state.provider(r)?;
        // A mod already on a copy was movable when it moved; its files are no longer where they were.
        if p.key == m.key || (m.host.is_none() && !can_move(m, pr)) {
            return None;
        }
        Some(HostRecord {
            key: p.key.clone(),
            helper: r.clone(),
            plugins: pr.plugins.clone(),
            files: vec![],
            moves: pr.moves.clone(),
        })
    });
    direct.or_else(|| {
        m.requires.iter().find_map(|r| {
            let h = host_of(state, state.mods.get(r).filter(|d| d.enabled)?, seen)?;
            let (p, pr) = state.provider(&h.helper)?;
            (p.key != m.key && (m.host.is_some() || can_move(m, pr))).then_some(h)
        })
    })
}

/// Whether mod `m` has files that copy `pr` takes. Into a plugins folder, a `.dll` straight in the
/// mods folder cannot go: the build loads those itself.
fn can_move(m: &InstalledMod, pr: &crate::state::ProvideRecord) -> bool {
    if pr.moves.is_empty() {
        m.files.iter().any(|f| f.path.root == RootToken::Mods)
            && movable(m.files.iter().map(|f| &f.path))
    } else {
        m.files.iter().any(|f| {
            pr.moves
                .iter()
                .any(|mv| rebase(&f.path, &mv.from, &mv.to).is_some())
        })
    }
}

/// `p` moved from folder `from` to folder `to`, when it lies in `from`.
fn rebase(p: &TokenPath, from: &TokenPath, to: &TokenPath) -> Option<TokenPath> {
    if p.root != from.root {
        return None;
    }
    let rest = p.rel.strip_prefix(from.rel.as_str())?;
    if rest.is_empty() {
        return None;
    }
    Some(TokenPath {
        root: to.root,
        rel: format!("{}{rest}", to.rel),
    })
}

/// Moves a mod's files onto a host's plugins folder (`to`), or back to the mods folder (`None`), whether
/// the mod is on or off. A file of someone else's in the way is set aside, to be put back when the mod
/// goes; a file of another mod there is a conflict.
fn relocate(
    tx: &mut Tx,
    dirs: &DataDirs,
    state: &mut InstallState,
    roots: &Roots,
    key: &str,
    to: Option<HostRecord>,
) -> Result<()> {
    let mut m = state
        .mods
        .get(key)
        .cloned()
        .ok_or_else(|| Error::NotFound(key.into()))?;
    let map = |p: &TokenPath| -> Option<TokenPath> {
        match (&m.host, &to) {
            (None, Some(h)) => MoveRecord::pairs(&h.moves, &h.plugins)
                .iter()
                .find_map(|mv| rebase(p, &mv.from, &mv.to)),
            (Some(old), None) if old.files.contains(p) => {
                MoveRecord::pairs(&old.moves, &old.plugins)
                    .iter()
                    .find_map(|mv| rebase(p, &mv.to, &mv.from))
            }
            _ => None,
        }
    };
    if m.host.is_some() == to.is_some() {
        return Ok(());
    }
    let mut files = vec![];
    let mut moved = vec![];
    let disabled = disabled_files(state);
    for f in &m.files {
        let Some(np) = map(&f.path) else {
            files.push(f.clone());
            continue;
        };
        let src = current_copy(dirs, state, roots, &m, f, &disabled);
        let on = np.resolve(roots);
        let dst = if m.enabled {
            on.clone()
        } else if off_path(&on).exists() {
            tx.parked(&m.key, &np)
        } else {
            off_path(&on)
        };
        if src.exists() {
            if dst.exists() {
                if let Some(o) = state.owner_of(&np).filter(|o| o.key != m.key) {
                    return Err(Error::Conflict(format!(
                        "{} and {} use the same file ({np})",
                        m.name, o.name
                    )));
                }
                let actual = if dst == on {
                    np.clone()
                } else {
                    TokenPath {
                        root: np.root,
                        rel: format!("{}.off", np.rel),
                    }
                };
                let stored = format!(
                    "foreign/{}/{}{}",
                    tx.id(),
                    actual.root.dir_name(),
                    actual.rel
                );
                let sha = sha256_file(&dst)?;
                let dest = dirs
                    .backups()
                    .join(&state.install_id)
                    .join(stored.replace('/', std::path::MAIN_SEPARATOR_STR));
                tx.mv(&dst, &dest)?;
                state.backups.push(BackupRecord {
                    original: actual,
                    stored,
                    sha256: sha,
                    for_mod: m.key.clone(),
                });
            }
            if let Some(parent) = dst.parent() {
                for d in tx.mkdirs(parent)? {
                    if let Some(tp) = to_token(roots, &d) {
                        state.created_dirs.push(tp);
                    }
                }
            }
            tx.mv(&src, &dst)?;
        }
        moved.push(np.clone());
        files.push(FileRecord {
            path: np,
            ..f.clone()
        });
    }
    let follow = |p: &TokenPath| map(p).unwrap_or_else(|| p.clone());
    let own: HashSet<String> = m.files.iter().map(|f| lower(&f.path)).collect();
    m.claims = m.claims.iter().map(follow).collect();
    m.keep_on_update = m.keep_on_update.iter().map(follow).collect();
    m.self_updates = m.self_updates.iter().map(follow).collect();
    for p in m.programs.iter_mut() {
        p.path = follow(&p.path);
    }
    // ini values in the mod's own files follow them; those in another mod's file stay.
    for i in m.ini.iter_mut().filter(|i| own.contains(&lower(&i.file))) {
        i.file = follow(&i.file);
    }
    m.files = files;
    m.host = to.map(|h| HostRecord { files: moved, ..h });
    state.mods.insert(key.to_string(), m);
    Ok(())
}

/// Puts every mod that is on where it should run, after any change: on a copy of a helper that a mod
/// that is on brings, or else on the helper itself. A helper never runs beside such a copy; without one,
/// a helper switched off for it comes back on for the mods that need it.
fn settle(
    tx: &mut Tx,
    dirs: &DataDirs,
    state: &mut InstallState,
    roots: &Roots,
    report: &mut Report,
) -> Result<()> {
    // A helper that comes back on can bring a copy of another helper with it (VISE, back once BBC
    // Mods goes, brings its ViceHook): the mods that need that one move onto it in the next round.
    for _ in 0..3 {
        if !settle_once(tx, dirs, state, roots, report)? {
            break;
        }
    }
    Ok(())
}

/// One round of [`settle`]; whether a helper came back on.
fn settle_once(
    tx: &mut Tx,
    dirs: &DataDirs,
    state: &mut InstallState,
    roots: &Roots,
    report: &mut Report,
) -> Result<bool> {
    let on: Vec<String> = state
        .mods
        .values()
        .filter(|m| m.enabled)
        .map(|m| m.key.clone())
        .collect();
    for k in &on {
        let m = &state.mods[k];
        let want = wanted_host(state, m);
        if want.as_ref().map(|h| &h.key) == m.host.as_ref().map(|h| &h.key) {
            continue;
        }
        let name = m.name.clone();
        if m.host.is_some() {
            relocate(tx, dirs, state, roots, k, None)?;
            if want.is_none() {
                report.moved_back.push(name.clone());
            }
        }
        if let Some(h) = want {
            let host = state.mods[&h.key].name.clone();
            relocate(tx, dirs, state, roots, k, Some(h))?;
            report.moved_on.entry(host).or_default().push(name);
        }
    }
    let stood_in: Vec<(String, String)> = state
        .mods
        .values()
        .filter(|m| m.enabled)
        .flat_map(|m| m.provides.iter().map(|p| (p.key.clone(), m.key.clone())))
        .collect();
    for (h, by) in &stood_in {
        if let Some(mut real) = state.mods.get(h).cloned().filter(|r| r.enabled) {
            report
                .changed_files
                .extend(toggle(tx, roots, &mut real, false)?);
            real.off_for = Some(by.clone());
            report.done.push(format!("off:{h}"));
            state.mods.insert(h.clone(), real);
        }
    }
    // Someone else's copy of such a helper (VIctory Bogdy ships its own ViceHook.dll in mods) goes
    // off too, and comes back on when the mod that stood in for it goes.
    let copies: Vec<(TokenPath, String)> = state
        .mods
        .values()
        .filter(|m| m.enabled)
        .flat_map(|m| {
            m.provides
                .iter()
                .flat_map(|p| p.files.iter().map(|f| (f.clone(), m.key.clone())))
        })
        .collect();
    for (f, by) in &copies {
        let key = f.to_string();
        if state.owner_of(f).is_some()
            || state
                .foreign_off_for
                .keys()
                .any(|k| k.eq_ignore_ascii_case(&key))
        {
            continue;
        }
        let on = f.resolve(roots);
        let off = off_path(&on);
        if on.is_file() && !off.exists() {
            tx.mv(&on, &off)?;
            if !state.foreign_disabled.iter().any(|p| lower(p) == lower(f)) {
                state.foreign_disabled.push(f.clone());
            }
            state.foreign_off_for.insert(key, by.clone());
            report.foreign_off.push(f.file_name().to_string());
        }
    }
    let back: Vec<String> = state
        .foreign_off_for
        .iter()
        .filter(|(_, by)| !state.mods.get(*by).is_some_and(|m| m.enabled))
        .map(|(p, _)| p.clone())
        .collect();
    for p in back {
        state.foreign_off_for.remove(&p);
        let Ok(f) = TokenPath::parse(&p) else {
            continue;
        };
        let on = f.resolve(roots);
        let off = off_path(&on);
        if off.is_file() && !on.exists() && state.owner_of(&f).is_none() {
            tx.mv(&off, &on)?;
            state.foreign_disabled.retain(|x| lower(x) != lower(&f));
            report.foreign_on.push(f.file_name().to_string());
        }
    }
    let needed: std::collections::BTreeSet<String> = state
        .mods
        .values()
        .filter(|m| m.enabled)
        .flat_map(|m| m.requires.iter().cloned())
        .filter(|r| !stood_in.iter().any(|(h, _)| h == r))
        .collect();
    let mut back_on = false;
    for h in needed {
        if let Some(mut real) = state
            .mods
            .get(&h)
            .cloned()
            .filter(|r| !r.enabled && r.off_for.is_some() && r.installer.is_none())
            && check_enable_conflicts(state, &real).is_ok()
        {
            report
                .changed_files
                .extend(toggle(tx, roots, &mut real, true)?);
            report.done.push(format!("on:{h}"));
            back_on |= !real.provides.is_empty();
            state.mods.insert(h, real);
        }
    }
    remove_empty_dirs(tx, state, roots)?;
    Ok(back_on)
}

#[cfg(test)]
mod startup_perf_tests {
    use super::*;
    use std::fs;

    fn rec(rel: &str, sha: &str) -> FileRecord {
        FileRecord {
            path: TokenPath {
                root: RootToken::Mods,
                rel: rel.into(),
            },
            from: String::new(),
            sha256: sha.into(),
            size: 1,
        }
    }

    fn mod_with(key: &str, enabled: bool, files: Vec<FileRecord>) -> InstalledMod {
        InstalledMod {
            key: key.into(),
            id: key.into(),
            name: key.into(),
            source: "test".into(),
            version: "1.0.0".into(),
            enabled,
            kind: ModKind::Mod,
            files,
            claims: vec![],
            requires: vec![],
            extensions: vec![],
            keep_on_update: vec![],
            self_updates: vec![],
            installed_at: "2026-01-01T00:00:00Z".into(),
            how_to_use: BTreeMap::new(),
            programs: vec![],
            installer: None,
            ini: vec![],
            extras: vec![],
            provides: vec![],
            host: None,
            off_for: None,
            off_with: None,
            spec: None,
        }
    }

    /// The old full-state scan, kept as the reference for `off_taken_by_other`.
    fn off_taken_old(state: &InstallState, m: &InstalledMod, f: &FileRecord, off: &Path) -> bool {
        let others: Vec<&FileRecord> = state
            .mods
            .values()
            .filter(|o| o.key != m.key && !o.enabled)
            .flat_map(|o| o.files.iter())
            .filter(|g| lower(&g.path) == lower(&f.path))
            .collect();
        if others.is_empty() {
            return false;
        }
        let sha = sha256_file(off).ok();
        sha.as_deref() != Some(f.sha256.as_str())
    }

    fn current_copy_old(
        dirs: &DataDirs,
        state: &InstallState,
        roots: &Roots,
        m: &InstalledMod,
        f: &FileRecord,
    ) -> PathBuf {
        let on = f.path.resolve(roots);
        if m.enabled {
            return on;
        }
        let off = off_path(&on);
        let parked = parked_path(dirs, &state.install_id, &m.key, &f.path);
        if parked.exists() || (off.exists() && off_taken_old(state, m, f, &off)) {
            parked
        } else {
            off
        }
    }

    fn assert_same(dirs: &DataDirs, state: &InstallState, roots: &Roots) {
        let index = disabled_files(state);
        for m in state.mods.values() {
            for f in &m.files {
                assert_eq!(
                    current_copy(dirs, state, roots, m, f, &index),
                    current_copy_old(dirs, state, roots, m, f),
                    "mod {} file {}",
                    m.key,
                    f.path
                );
            }
        }
    }

    #[test]
    fn conflict_index_matches_the_full_scan_for_parked_and_off() {
        let tmp = tempfile::tempdir().unwrap();
        let roots = Roots {
            exe: tmp.path().join("exe"),
            root: tmp.path().join("exe"),
            mods: tmp.path().join("exe").join("mods"),
        };
        fs::create_dir_all(roots.mods.join("shared")).unwrap();
        let dirs = DataDirs::new(tmp.path().join("home"));
        let install_id = "inst";

        let sha_a = crate::crypto::sha256_bytes(b"copy a");
        let sha_b = crate::crypto::sha256_bytes(b"copy b");
        let f_a = rec("shared/X.dll", &sha_a);
        let f_b = rec("shared/x.dll", &sha_b);
        let a = mod_with("a", false, vec![f_a.clone()]);
        let off_a = off_path(&f_a.path.resolve(&roots));
        let on_a = f_a.path.resolve(&roots);
        let parked_a = parked_path(&dirs, install_id, "a", &f_a.path);

        let mut state = InstallState::new(install_id);
        state.mods.insert("a".into(), a.clone());

        // Only disabled mod a owns the path: `.off` is a's own copy even with a different hash.
        fs::write(&off_a, b"copy b").unwrap();
        assert_eq!(
            current_copy(&dirs, &state, &roots, &a, &f_a, &disabled_files(&state)),
            off_a
        );
        assert_same(&dirs, &state, &roots);

        // Another disabled mod owns the same lowercased path, and `.off` has a's hash: a keeps it.
        state
            .mods
            .insert("b".into(), mod_with("b", false, vec![f_b.clone()]));
        fs::write(&off_a, b"copy a").unwrap();
        assert_eq!(
            current_copy(&dirs, &state, &roots, &a, &f_a, &disabled_files(&state)),
            off_a
        );
        assert_same(&dirs, &state, &roots);

        // Another disabled mod owns the path and `.off` is a different hash: taken by the other.
        fs::write(&off_a, b"copy b").unwrap();
        assert_eq!(
            current_copy(&dirs, &state, &roots, &a, &f_a, &disabled_files(&state)),
            parked_a
        );
        assert_same(&dirs, &state, &roots);

        // The other mod being on does not take the `.off` copy.
        state
            .mods
            .insert("b".into(), mod_with("b", true, vec![f_b.clone()]));
        assert_eq!(
            current_copy(&dirs, &state, &roots, &a, &f_a, &disabled_files(&state)),
            off_a
        );
        assert_same(&dirs, &state, &roots);

        // A parked copy wins regardless of the hash.
        state
            .mods
            .insert("b".into(), mod_with("b", false, vec![f_b.clone()]));
        fs::create_dir_all(parked_a.parent().unwrap()).unwrap();
        fs::write(&parked_a, b"parked").unwrap();
        assert_eq!(
            current_copy(&dirs, &state, &roots, &a, &f_a, &disabled_files(&state)),
            parked_a
        );
        assert_same(&dirs, &state, &roots);
        fs::remove_file(&parked_a).unwrap();

        // An enabled mod resolves to its active path.
        let a_on = mod_with("a", true, vec![f_a.clone()]);
        state.mods.insert("a".into(), a_on.clone());
        assert_eq!(
            current_copy(&dirs, &state, &roots, &a_on, &f_a, &disabled_files(&state)),
            on_a
        );
        assert_same(&dirs, &state, &roots);
    }
}

#[cfg(test)]
mod tests {
    use super::aggregate_progress;

    #[test]
    fn aggregate_progress_sums_known_totals() {
        assert_eq!(aggregate_progress(&[0, 0], &[10, 20]), Some((0, 30)));
        assert_eq!(aggregate_progress(&[10, 5], &[10, 20]), Some((15, 30)));
        assert_eq!(aggregate_progress(&[10, 20], &[10, 20]), Some((30, 30)));
    }

    #[test]
    fn aggregate_progress_falls_back_on_unknown_or_mismatched_totals() {
        // An unknown total (zero) means the aggregate cannot be computed.
        assert_eq!(aggregate_progress(&[10, 0], &[10, 0]), None);
        assert_eq!(aggregate_progress(&[0], &[0]), None);
        // A slot/total mismatch is refused rather than summed wrongly.
        assert_eq!(aggregate_progress(&[1, 2], &[10]), None);
    }
}
