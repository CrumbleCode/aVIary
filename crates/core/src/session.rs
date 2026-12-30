//! Everything a front end needs in one place: the config, the engine and the catalog. Shared by
//! `aviary-cli` and the desktop app so both behave the same.

use std::path::PathBuf;
use std::sync::Arc;

use crate::catalog::{self, Catalog, default_builds};
use crate::config::{AppConfig, Install, Origin, same_exe};
use crate::detect::{self, Detected};
use crate::engine::{Engine, ProcessProbe, SystemProbe, Target};
use crate::error::{Error, Result};
use crate::model::BuildDef;
use crate::net::{Http, Net};
use crate::paths::{DataDirs, Roots, data_home};
use crate::state::{InstallState, off_path};

/// Moves the files aVIary placed for an install along when its program went to another folder, so the
/// mods and the player's settings in them stay. Only files on record, and never over a file that is
/// there already; what cannot be moved shows up as missing and is put back by a repair.
fn carry_files(dirs: &DataDirs, install_id: &str, before: &Roots, after: &Roots) {
    let Ok(state) = InstallState::load(dirs, install_id) else {
        return;
    };
    let on_record = state
        .mods
        .values()
        .flat_map(|m| m.files.iter().map(|f| &f.path).chain(&m.keep_on_update));
    for path in on_record {
        let (from, to) = (path.resolve(before), path.resolve(after));
        for (from, to) in [(off_path(&from), off_path(&to)), (from, to)] {
            if same_exe(&from, &to) || !from.is_file() || to.exists() {
                continue;
            }
            let made = to
                .parent()
                .is_none_or(|p| std::fs::create_dir_all(p).is_ok());
            if made {
                let _ = std::fs::rename(&from, &to);
            }
        }
    }
    // Folders aVIary made there, deepest first; one that still holds something stays.
    let mut left: Vec<PathBuf> = state
        .created_dirs
        .iter()
        .map(|d| d.resolve(before))
        .collect();
    left.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for d in left {
        let _ = std::fs::remove_dir(d);
    }
}

pub struct Session {
    pub dirs: DataDirs,
    pub config: AppConfig,
    pub engine: Engine,
}

impl Session {
    /// Opens aVIary's data folder (`AVIARY_HOME` or `%LOCALAPPDATA%\aviary`).
    pub fn open() -> Result<Self> {
        Self::open_at(data_home(), Arc::new(Net::new()?), Arc::new(SystemProbe))
    }

    pub fn open_at(
        home: PathBuf,
        http: Arc<dyn Http>,
        probe: Arc<dyn ProcessProbe>,
    ) -> Result<Self> {
        let dirs = DataDirs::new(home);
        let config = AppConfig::load(&dirs.config_file())?;
        let engine = Engine::new(dirs.clone(), http, probe);
        let mut s = Self {
            dirs,
            config,
            engine,
        };
        s.refine_builds();
        Ok(s)
    }

    /// Re-identifies forks and known in-place upgrades. Keep the install id so its mods stay.
    fn refine_builds(&mut self) {
        let builds = self.builds_offline();
        // The in-place VODKA update renames both programs. Never merge two profiles
        // or pick another build (e.g. Darner) just because it shares this folder.
        let claimed: Vec<_> = self
            .config
            .installs
            .iter()
            .filter(|i| i.build_id == "vodka-continued")
            .map(|i| Install::id_for(&i.exe))
            .collect();
        let resolved: Vec<Option<Detected>> = self
            .config
            .installs
            .iter()
            .map(|i| {
                detect::identify(&i.exe, &builds).or_else(|| {
                    // Legacy hosted `bin\larp.exe` beside a native 0.9+ root: move to the root exe.
                    if let Some(native) = detect::native_lmb_for(&i.exe) {
                        return detect::identify(&native, &builds);
                    }
                    // A runner that went native in place: the exe its install points at is only the
                    // launcher now, and the generated program sits in the native folder below it.
                    if let Some(d) =
                        i.exe
                            .parent()
                            .zip(i.exe.file_name())
                            .and_then(|(dir, name)| {
                                builds
                                    .iter()
                                    .filter_map(|b| {
                                        b.native.as_ref().map(|n| dir.join(&n.dir).join(name))
                                    })
                                    .find_map(|exe| detect::identify(&exe, &builds))
                            })
                    {
                        return Some(d);
                    }
                    if i.build_id != "vodka"
                        || !i.exe.file_name()?.eq_ignore_ascii_case("vodka.exe")
                        || i.exe.try_exists().ok()?
                    {
                        return None;
                    }
                    let next = i.exe.with_file_name("vodka-continued.exe");
                    if claimed.contains(&Install::id_for(&next)) {
                        return None;
                    }
                    detect::identify(&next, &builds).filter(|d| d.build_id == "vodka-continued")
                })
            })
            .collect();
        let taken: Vec<PathBuf> = self.config.installs.iter().map(|i| i.exe.clone()).collect();
        for (i, d) in self.config.installs.iter_mut().zip(&resolved) {
            let Some(d) = d else { continue };
            let Some(old) = builds.iter().find(|b| b.id == i.build_id) else {
                continue;
            };
            if d.build_id == old.id && d.exe == i.exe {
                continue;
            }
            if i.label == detect::label_for(&i.exe, old) {
                i.label = d.label.clone();
            }
            // larp-more-better 0.9 over 0.8: the program went from `bin\\` to the folder above it, and so
            // do the mods. Not when that folder is set up as an install already: it has its own.
            let moved = detect::native_lmb_for(&i.exe).is_some_and(|n| same_exe(&n, &d.exe))
                && !taken.iter().any(|e| same_exe(e, &d.exe));
            let before = moved.then(|| i.roots(old));
            if i.exe != d.exe {
                i.exe = d.exe.clone();
                i.version = None;
            }
            i.build_id = d.build_id.clone();
            if let Some((before, new)) = before.zip(builds.iter().find(|b| b.id == i.build_id)) {
                carry_files(&self.dirs, &i.id, &before, &i.roots(new));
            }
        }

        // Repointing can leave two records on one exe (e.g. a legacy id moved to the native root
        // beside an existing native record). Keep one; prefer the record whose id matches its exe.
        let mut drop_idx = vec![false; self.config.installs.len()];
        let mut remap: Vec<(String, String)> = Vec::new();
        for a in 0..self.config.installs.len() {
            if drop_idx[a] {
                continue;
            }
            for b in (a + 1)..self.config.installs.len() {
                if drop_idx[b]
                    || !same_exe(&self.config.installs[a].exe, &self.config.installs[b].exe)
                {
                    continue;
                }
                let canon_a =
                    self.config.installs[a].id == Install::id_for(&self.config.installs[a].exe);
                let canon_b =
                    self.config.installs[b].id == Install::id_for(&self.config.installs[b].exe);
                let (keep, drop_) = if !canon_a && canon_b { (b, a) } else { (a, b) };
                drop_idx[drop_] = true;
                remap.push((
                    self.config.installs[drop_].id.clone(),
                    self.config.installs[keep].id.clone(),
                ));
                if drop_ == a {
                    break;
                }
            }
        }
        if drop_idx.iter().any(|d| *d) {
            self.config.installs = std::mem::take(&mut self.config.installs)
                .into_iter()
                .enumerate()
                .filter_map(|(idx, i)| (!drop_idx[idx]).then_some(i))
                .collect();
            if let Some(mut active) = self.config.active.clone() {
                for _ in 0..=remap.len() {
                    match remap.iter().find(|(from, _)| from == &active) {
                        Some((_, to)) => active = to.clone(),
                        None => break,
                    }
                }
                if self.config.installs.iter().any(|i| i.id == active) {
                    self.config.active = Some(active);
                } else {
                    self.config.active = self.config.installs.first().map(|i| i.id.clone());
                }
            }
        }
    }

    /// What "Play" opens: the build's own launcher, else Americas Launcher when that set the build up.
    pub fn play_target(&self, t: Target) -> Option<PathBuf> {
        self.engine.play_target(t).or_else(|| {
            let from_al = t.install.origin == Origin::AmericasLauncher
                || crate::americas::detect().is_some_and(|i| i.has_exe(&t.install.exe));
            from_al.then(crate::americas::launcher_exe).flatten()
        })
    }

    pub fn save(&self) -> Result<()> {
        self.config.save(&self.dirs.config_file())
    }

    /// Loads every source. Never fails: problems are listed in the catalog.
    pub fn catalog(&self) -> Catalog {
        let build = self.config.active_install().map(|i| i.build_id.clone());
        catalog::load(
            self.engine.http.as_ref(),
            &self.dirs,
            &self.config,
            build.as_deref(),
        )
    }

    /// What is already known of the catalog, without the network: the official list as an earlier
    /// run last accepted it. `None` before the first good load. Own sources come with [`Session::catalog`].
    pub fn catalog_cached(&self) -> Option<Catalog> {
        catalog::load_cached(&self.dirs, Some(&catalog::official_key()))
    }

    /// Build definitions without going online (cached index, else built-in).
    pub fn builds_offline(&self) -> Vec<BuildDef> {
        let cached = self.dirs.cache().join("official-index.json");
        if let Ok(bytes) = std::fs::read(cached)
            && let Ok(index) = serde_json::from_slice::<crate::model::Index>(&bytes)
            && !index.builds.is_empty()
        {
            let mut b = default_builds();
            catalog::merge_builds(&mut b, index.builds);
            return b;
        }
        default_builds()
    }

    pub fn install(&self, id: Option<&str>) -> Result<&Install> {
        match id {
            Some(id) => self
                .config
                .installs
                .iter()
                .find(|i| i.id == id || i.label.eq_ignore_ascii_case(id)),
            None => self.config.active_install(),
        }
        .ok_or_else(|| Error::NotFound("no game chosen yet".into()))
    }

    /// Resolves an install and its build definition.
    pub fn target<'a>(&'a self, builds: &'a [BuildDef], id: Option<&str>) -> Result<Target<'a>> {
        let install = self.install(id)?;
        let build = builds
            .iter()
            .find(|b| b.id == install.build_id)
            .ok_or_else(|| Error::NotFound(format!("unknown build '{}'", install.build_id)))?;
        Ok(Target { install, build })
    }

    /// Adds a detected build as an install and returns its id.
    pub fn add_detected(
        &mut self,
        d: &Detected,
        origin: Origin,
        mods_dir: Option<PathBuf>,
        version: Option<String>,
    ) -> String {
        let id = Install::id_for(&d.exe);
        // Updated in place while aVIary was open: the record in `bin` moves first, with its mods.
        if detect::is_native_lmb(&d.exe) {
            self.refine_builds();
        }
        if d.build_id == "vodka-continued" {
            // The update may have happened while aVIary was open. Re-selecting the
            // folder must reuse the original id and its settings on every scan.
            self.refine_builds();
            if let Some(i) =
                self.config.installs.iter().find(|i| {
                    i.id != id && i.build_id == d.build_id && Install::id_for(&i.exe) == id
                })
            {
                return i.id.clone();
            }
            // Picked by hand while vodka.exe is still there: both programs use this folder's mods,
            // so the VODKA profile moves along. A second, empty one would hide them.
            let known = self.config.installs.iter().any(|i| i.id == id);
            if origin == Origin::Manual
                && !known
                && let Some(i) = self.config.installs.iter_mut().find(|i| {
                    i.build_id == "vodka"
                        && Install::id_for(&i.exe.with_file_name("vodka-continued.exe")) == id
                })
            {
                i.build_id = d.build_id.clone();
                i.exe = d.exe.clone();
                i.label = d.label.clone();
                i.version = version;
                return i.id.clone();
            }
        }
        let id = self
            .config
            .installs
            .iter()
            .find(|i| {
                same_exe(&i.exe, &d.exe)
                    || detect::native_lmb_for(&i.exe).is_some_and(|n| same_exe(&n, &d.exe))
            })
            .map(|i| i.id.clone())
            .unwrap_or(id);
        let install = Install {
            id,
            build_id: d.build_id.clone(),
            exe: d.exe.clone(),
            label: d.label.clone(),
            origin,
            mods_dir,
            version,
        };
        self.config.upsert_install(install)
    }

    /// Imports the builds Americas Launcher set up. Returns the ids added; makes the launcher's preferred
    /// build active. Takes the launcher's language when aVIary has none yet.
    pub fn import_americas(&mut self) -> Result<Vec<String>> {
        let imp = crate::americas::detect()
            .ok_or_else(|| Error::NotFound("Americas Launcher settings".into()))?;
        let builds = self.builds_offline();
        let mut ids = vec![];
        let mut preferred = None;
        for c in &imp.candidates {
            let Some(b) = builds.iter().find(|b| b.id == c.build_id) else {
                continue;
            };
            let label = format!("{} (Americas Launcher)", c.label);
            let d = Detected {
                build_id: c.build_id.clone(),
                build_name: b.name.clone(),
                exe: c.exe.clone(),
                label,
                has_mods_dir: false,
            };
            let id = self.add_detected(
                &d,
                Origin::AmericasLauncher,
                c.mods_dir.clone(),
                c.version.clone(),
            );
            if c.preferred && preferred.is_none() {
                preferred = Some(id.clone());
            }
            ids.push(id);
        }
        if let Some(p) = preferred.or_else(|| ids.first().cloned()) {
            self.config.active = Some(p);
        }
        if self.config.language.is_none()
            && let Some(l) = imp.language.filter(|l| {
                matches!(
                    l.as_str(),
                    "nl" | "en" | "ru" | "de" | "es" | "fr" | "pt" | "pl" | "zh" | "ja"
                )
            })
        {
            self.config.language = Some(l);
        }
        self.config.americas_import = Some(crate::config::ImportChoice::Imported);
        self.refine_builds();
        Ok(ids)
    }

    /// Finds builds in a folder the user picked.
    pub fn resolve_folder(&self, folder: &std::path::Path) -> Vec<Detected> {
        detect::resolve_folder(folder, &self.builds_offline())
    }

    /// Removes an install from aVIary (its mods stay in the game unless removed first).
    pub fn remove_install(&mut self, id: &str) -> Result<()> {
        self.config.installs.retain(|i| i.id != id);
        if self.config.active.as_deref() == Some(id) {
            self.config.active = self.config.installs.first().map(|i| i.id.clone());
        }
        crate::state::forget(&self.dirs, id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn corrects_a_fork_saved_as_larpcity() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("my-larp");
        let exe = root.join("bin").join("larp.exe");
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::write(&exe, b"x").unwrap();
        fs::write(root.join("larp-launcher.exe"), b"x").unwrap();
        let home = t.path().join("home");
        let mut config = AppConfig::default();
        let id = config.upsert_install(Install {
            id: Install::id_for(&exe),
            build_id: "larpcity".into(),
            exe: exe.clone(),
            label: "my-larp (LarpCity)".into(),
            origin: Origin::Manual,
            mods_dir: None,
            version: None,
        });
        config
            .save(&DataDirs::new(home.clone()).config_file())
            .unwrap();

        let s =
            Session::open_at(home, Arc::new(Net::new().unwrap()), Arc::new(SystemProbe)).unwrap();
        let i = s.install(None).unwrap();
        assert_eq!(
            (i.id.as_str(), i.build_id.as_str()),
            (id.as_str(), "larp-more-better")
        );
        assert_eq!(i.label, "my-larp (larp-more-better)");
        let builds = s.builds_offline();
        assert_eq!(
            s.play_target(s.target(&builds, None).unwrap()),
            Some(root.join("larp-launcher.exe"))
        );
    }

    #[test]
    fn continued_beside_vodka_shares_its_profile_when_picked_by_hand() {
        let t = tempfile::tempdir().unwrap();
        let open = || {
            Session::open_at(
                t.path().join("home"),
                Arc::new(Net::new().unwrap()),
                Arc::new(SystemProbe),
            )
            .unwrap()
        };
        let mut s = open();
        let builds = s.builds_offline();
        let detected = |name: &str| {
            let path = t.path().join(name);
            fs::write(&path, b"program").unwrap();
            detect::identify(&path, &builds).unwrap()
        };
        let old = detected("vodka.exe");
        let new = detected("vodka-continued.exe");
        let id = s.add_detected(&old, Origin::Manual, None, None);
        assert_eq!(s.add_detected(&new, Origin::Manual, None, None), id);
        assert_eq!(s.config.installs.len(), 1);
        assert_eq!(s.install(None).unwrap().exe, new.exe);
        // Going back to VODKA is the same profile again.
        assert_eq!(s.add_detected(&old, Origin::Manual, None, None), id);
        assert_eq!(s.install(None).unwrap().exe, old.exe);
        assert_eq!(s.config.installs.len(), 1);
    }

    #[test]
    fn a_separate_continued_profile_never_takes_over_vodka() {
        let t = tempfile::tempdir().unwrap();
        let open = || {
            Session::open_at(
                t.path().join("home"),
                Arc::new(Net::new().unwrap()),
                Arc::new(SystemProbe),
            )
            .unwrap()
        };
        let mut s = open();
        let builds = s.builds_offline();
        // A scan only lists what it finds; it never moves a profile.
        let mut add = |name: &str| {
            let path = t.path().join(name);
            fs::write(&path, b"program").unwrap();
            let d = detect::identify(&path, &builds).unwrap();
            s.add_detected(&d, Origin::Scan, None, None)
        };
        let old = add("vodka.exe");
        let new = add("vodka-continued.exe");
        assert_ne!(old, new);
        s.save().unwrap();
        fs::remove_file(t.path().join("vodka.exe")).unwrap();
        assert_eq!(open().config.installs, s.config.installs);
    }

    #[test]
    fn a_darner_install_follows_darner_into_its_native_folder() {
        let t = tempfile::tempdir().unwrap();
        let game = t.path().join("Game");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("darner.exe"), b"x").unwrap();
        let open = || {
            Session::open_at(
                t.path().join("home"),
                Arc::new(Net::new().unwrap()),
                Arc::new(SystemProbe),
            )
            .unwrap()
        };
        let mut s = open();
        let builds = s.builds_offline();
        let d = detect::identify(&game.join("darner.exe"), &builds).unwrap();
        assert_eq!(d.build_id, "darner");
        let id = s.add_detected(&d, Origin::Manual, None, None);
        s.save().unwrap();

        // Darner updates in place to Native: darner.exe stays as its launcher, the generated
        // game program appears in native\ beside darner_native.dll.
        fs::create_dir_all(game.join("native")).unwrap();
        fs::write(game.join("native/darner.exe"), b"x").unwrap();
        fs::write(game.join("native/darner_native.dll"), b"x").unwrap();

        let s2 = open();
        let got = s2.config.installs.iter().find(|i| i.id == id).unwrap();
        assert_eq!(got.build_id, "darner-native");
        assert_eq!(got.exe, game.join("native/darner.exe"));
    }

    #[test]
    fn mods_and_their_settings_move_along_when_lmb_goes_native() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("LarpMoreBetter");
        let put = |p: &str, text: &str| {
            let p = root.join(p);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        put("larp-launcher.exe", "x");
        put("bin/larp.exe", "x");
        let home = t.path().join("home");
        let open = || {
            Session::open_at(
                home.clone(),
                Arc::new(Net::new().unwrap()),
                Arc::new(SystemProbe),
            )
            .unwrap()
        };
        let mut s = open();
        let builds = s.builds_offline();
        let d = detect::identify(&root.join("bin/larp.exe"), &builds).unwrap();
        let id = s.add_detected(&d, Origin::Manual, None, None);
        s.save().unwrap();
        let file = |p: &str| serde_json::json!({"path": p, "from": "x", "sha256": "", "size": 1});
        let m = |key: &str, on: bool, files: &[&str], keep: &[&str]| {
            serde_json::json!({"key": key, "id": key, "name": key, "source": "official",
                "version": "1", "enabled": on, "installed_at": "",
                "files": files.iter().map(|p| file(p)).collect::<Vec<_>>(), "keep_on_update": keep})
        };
        let state: InstallState = serde_json::from_value(serde_json::json!({
            "schema": 1, "install_id": id,
            "created_dirs": ["{exe}/plugins", "{exe}/scripts", "{exe}/scripts/.data"],
            "mods": {
                "a": m("a", true, &["{exe}/plugins/a.asi", "{exe}/plugins/a.ini", "{exe}/vise.ini"],
                    &["{exe}/scripts/.data/a.json"]),
                "b": m("b", false, &["{exe}/scripts/b.luau"], &[]),
            }
        }))
        .unwrap();
        state.save(&s.dirs).unwrap();
        put("bin/plugins/a.asi", "mod");
        put("bin/plugins/a.ini", "my settings");
        put("bin/scripts/.data/a.json", "my progress");
        put("bin/scripts/b.luau.off", "switched off");
        put("bin/plugins/by-hand.asi", "not ours");
        put("bin/vise.ini", "old");

        put("larp.exe", "x");
        put("larp_runtime.dll", "x");
        put("vise.ini", "came with 0.9");
        let s = open();
        assert_eq!(s.install(None).unwrap().exe, root.join("larp.exe"));
        let read = |p: &str| fs::read_to_string(root.join(p)).ok();
        assert_eq!(read("plugins/a.asi").as_deref(), Some("mod"));
        assert_eq!(read("plugins/a.ini").as_deref(), Some("my settings"));
        assert_eq!(read("scripts/.data/a.json").as_deref(), Some("my progress"));
        assert_eq!(read("scripts/b.luau.off").as_deref(), Some("switched off"));
        assert_eq!(read("vise.ini").as_deref(), Some("came with 0.9"));
        assert_eq!(read("bin/vise.ini").as_deref(), Some("old"));
        // What aVIary did not place is left alone, with its folder; empty folders of ours go.
        assert_eq!(read("bin/plugins/by-hand.asi").as_deref(), Some("not ours"));
        assert!(!root.join("bin/scripts").exists());
    }

    #[test]
    fn legacy_bin_lmb_record_moves_to_the_native_root_keeping_its_id() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("LarpMoreBetter");
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::write(root.join("bin/larp.exe"), b"x").unwrap();
        fs::write(root.join("larp.exe"), b"x").unwrap();
        fs::write(root.join("larp-launcher.exe"), b"x").unwrap();
        fs::write(root.join("release-manifest.json"), b"{}").unwrap();
        let old_exe = root.join("bin/larp.exe");
        let id = Install::id_for(&old_exe);
        let home = t.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let cfg = AppConfig {
            installs: vec![Install {
                id: id.clone(),
                build_id: "larp-more-better".into(),
                exe: old_exe,
                label: "LarpMoreBetter".into(),
                origin: Origin::Manual,
                mods_dir: None,
                version: None,
            }],
            active: Some(id.clone()),
            ..AppConfig::default()
        };
        cfg.save(&home.join("config.json")).unwrap();
        let mut s =
            Session::open_at(home, Arc::new(Net::new().unwrap()), Arc::new(SystemProbe)).unwrap();
        let i = s.install(None).unwrap();
        assert_eq!(i.id, id);
        assert_eq!(i.exe, root.join("larp.exe"));
        assert_eq!(i.build_id, "larp-more-better-native");
        let builds = s.builds_offline();
        let roots = s.target(&builds, None).unwrap().roots();
        assert_eq!(roots.exe, root);
        assert_eq!(roots.root, root);
        // Re-scanning or reselecting the folder must reuse the repointed record, not duplicate it.
        let d = detect::identify(&root.join("larp.exe"), &builds).unwrap();
        assert_eq!(s.add_detected(&d, Origin::Manual, None, None), id);
        assert_eq!(s.config.installs.len(), 1);
        assert_eq!(s.install(None).unwrap().id, id);
    }

    #[test]
    fn open_merges_legacy_and_native_records_and_remaps_active() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("LarpMoreBetter");
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::write(root.join("bin/larp.exe"), b"x").unwrap();
        fs::write(root.join("larp.exe"), b"x").unwrap();
        fs::write(root.join("larp-launcher.exe"), b"x").unwrap();
        fs::write(root.join("larp_runtime.dll"), b"x").unwrap();
        let legacy_exe = root.join("bin/larp.exe");
        let legacy_id = Install::id_for(&legacy_exe);
        let native_id = Install::id_for(&root.join("larp.exe"));
        let home = t.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let cfg = AppConfig {
            installs: vec![
                Install {
                    id: legacy_id.clone(),
                    build_id: "larp-more-better".into(),
                    exe: legacy_exe,
                    label: "LarpMoreBetter".into(),
                    origin: Origin::Manual,
                    mods_dir: None,
                    version: None,
                },
                Install {
                    id: native_id.clone(),
                    build_id: "larp-more-better".into(),
                    exe: root.join("larp.exe"),
                    label: "LarpMoreBetter".into(),
                    origin: Origin::Manual,
                    mods_dir: None,
                    version: None,
                },
            ],
            active: Some(legacy_id),
            ..AppConfig::default()
        };
        cfg.save(&home.join("config.json")).unwrap();
        let mut s =
            Session::open_at(home, Arc::new(Net::new().unwrap()), Arc::new(SystemProbe)).unwrap();
        assert_eq!(s.config.installs.len(), 1);
        let i = s.install(None).unwrap();
        assert_eq!(i.id, native_id);
        assert_eq!(i.exe, root.join("larp.exe"));
        assert_eq!(s.config.active.as_deref(), Some(native_id.as_str()));
        let builds = s.builds_offline();
        let d = detect::identify(&root.join("larp.exe"), &builds).unwrap();
        assert_eq!(s.add_detected(&d, Origin::Scan, None, None), native_id);
        assert_eq!(s.config.installs.len(), 1);
    }

    #[test]
    fn play_starts_suspect_native_unless_its_launcher_manages_it() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("Suspect/native");
        fs::create_dir_all(root.join("native")).unwrap();
        for f in [
            "suspect-native.exe",
            "native/suspect-native.exe",
            "native/suspect_native.dll",
        ] {
            fs::write(root.join(f), b"x").unwrap();
        }
        let mut s = Session::open_at(
            t.path().join("home"),
            Arc::new(Net::new().unwrap()),
            Arc::new(SystemProbe),
        )
        .unwrap();
        let builds = s.builds_offline();
        let d = detect::identify(&root.join("native/suspect-native.exe"), &builds).unwrap();
        assert_eq!(d.build_id, "suspect-native");
        s.add_detected(&d, Origin::Manual, None, None);
        let play = || s.play_target(s.target(&builds, None).unwrap());
        // The starter, not the program it made: that one does not start by itself.
        assert_eq!(play(), Some(root.join("suspect-native.exe")));
        // Also with the online list an earlier run kept, which names no starter for this build.
        let mut online = builds.clone();
        online.iter_mut().for_each(|b| b.play = None);
        let index = serde_json::json!({
            "schema": 1, "generated": "2026-12-30T00:00:00Z", "builds": online, "mods": []
        });
        let cached = s.dirs.cache().join("official-index.json");
        fs::create_dir_all(s.dirs.cache()).unwrap();
        fs::write(&cached, index.to_string()).unwrap();
        assert!(serde_json::from_str::<crate::model::Index>(&index.to_string()).is_ok());
        let offline = s.builds_offline();
        assert_eq!(
            s.play_target(s.target(&offline, None).unwrap()),
            Some(root.join("suspect-native.exe"))
        );
        let launcher = t.path().join("Suspect/launcher");
        fs::create_dir_all(&launcher).unwrap();
        fs::write(launcher.join("config.json"), b"{}").unwrap();
        assert_eq!(play(), None);
    }

    #[test]
    fn play_opens_americas_launcher_only_for_its_own_builds() {
        let t = tempfile::tempdir().unwrap();
        let exe = t.path().join("darner.exe");
        fs::write(&exe, b"x").unwrap();
        let mut s = Session::open_at(
            t.path().join("home"),
            Arc::new(Net::new().unwrap()),
            Arc::new(SystemProbe),
        )
        .unwrap();
        let builds = s.builds_offline();
        let d = detect::identify(&exe, &builds).unwrap();
        s.add_detected(&d, Origin::Manual, None, None);
        assert_eq!(s.play_target(s.target(&builds, None).unwrap()), None);
        s.add_detected(&d, Origin::AmericasLauncher, None, None);
        assert_eq!(
            s.play_target(s.target(&builds, None).unwrap()),
            crate::americas::launcher_exe()
        );
    }
}
