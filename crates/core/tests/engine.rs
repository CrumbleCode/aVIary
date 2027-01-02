//! End-to-end engine tests on fake build folders. No network, no real game or build files.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use aviary_core::catalog::{Catalog, CatalogMod, Trust, default_builds};
use aviary_core::config::{Install, Origin};
use aviary_core::crypto::sha256_file;
use aviary_core::engine::{Action, Engine, PlanWarning, ProblemKind, ProcessProbe, Target};
use aviary_core::model::*;
use aviary_core::net::{Cancel, Net, file_url};
use aviary_core::paths::DataDirs;

struct FakeProbe(AtomicBool);
impl ProcessProbe for FakeProbe {
    fn running(&self, names: &[String]) -> Vec<String> {
        if self.0.load(Ordering::Relaxed) {
            vec![names[0].clone()]
        } else {
            vec![]
        }
    }
}

fn zip(path: &Path, files: &[(&str, &[u8])]) -> Asset {
    let f = fs::File::create(path).unwrap();
    let mut z = zip::ZipWriter::new(f);
    for (n, d) in files {
        z.start_file(*n, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(d).unwrap();
    }
    z.finish().unwrap();
    Asset {
        url: file_url(path),
        sha256: sha256_file(path).unwrap(),
        size: fs::metadata(path).unwrap().len(),
    }
}

fn text(s: &str) -> Text {
    BTreeMap::from([("en".to_string(), s.to_string())])
}

fn version(v: &str, asset: Asset, install: &[(&str, &str)], keep: &[&str]) -> ModVersion {
    ModVersion {
        version: v.into(),
        released: "2026-12-12".into(),
        asset,
        fallback_assets: vec![],
        builds: BTreeMap::new(),
        install: install
            .iter()
            .map(|(f, t)| InstallRule {
                from: (*f).into(),
                to: (*t).into(),
                program: false,
                web: false,
            })
            .collect(),
        keep_on_update: keep.iter().map(|s| s.to_string()).collect(),
        self_updates: vec![],
        launch: vec![],
        installer: None,
        ini: vec![],
        extras: vec![],
        reviewed: None,
        changelog: None,
        provides: vec![],
        available: true,
    }
}

fn entry(
    id: &str,
    kind: ModKind,
    claims: &[&str],
    requires: &[&str],
    versions: Vec<ModVersion>,
) -> CatalogMod {
    CatalogMod {
        fit: Default::default(),
        key: id.into(),
        source_id: "official".into(),
        source_name: "aVIary".into(),
        trust: Trust::Checked,
        entry: ModEntry {
            schema: 1,
            id: id.into(),
            name: id.to_uppercase(),
            author: "test".into(),
            homepage: format!("https://github.com/test/{id}"),
            license: "MIT".into(),
            kind,
            category: vec![],
            summary: text("test mod"),
            description: Text::new(),
            how_to_use: text("Press F4"),
            images: vec![],
            claims: Claims {
                files: claims.iter().map(|s| s.to_string()).collect(),
                hotkeys: vec![],
            },
            requires: requires
                .iter()
                .map(|r| Requirement {
                    id: (*r).into(),
                    min: None,
                })
                .collect(),
            conflicts: vec![],
            extensions: vec![],
            replaces: vec![],
            versions,
            downloads: None,
            repo_created: None,
            stars: None,
            forks: None,
            external_stats: None,
        },
    }
}

/// Every file under `dir` with its hash: a byte-for-byte picture of a folder.
fn snapshot(dir: &Path) -> BTreeMap<String, String> {
    walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_map(|e| e.ok())
        .map(|e| {
            let rel = e
                .path()
                .strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let v = if e.file_type().is_file() {
                sha256_file(e.path()).unwrap()
            } else {
                "<dir>".into()
            };
            (rel, v)
        })
        .collect()
}

struct World {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    engine: Engine,
    catalog: Catalog,
    install: Install,
    probe: Arc<FakeProbe>,
}

impl World {
    fn new(build_id: &str) -> World {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        // SAFETY of the test env: each test sets the same value; mods dirs that use {localappdata} stay in tmp.
        let build_dir = root.join("Builds").join("MyBuild");
        let exe_name = match build_id {
            "larpcity" => "bin/larp.exe",
            "vodka" => "vodka.exe",
            "clancy" => "bin/clancy.exe",
            "cnf" => "bin/cnf.exe",
            "darner-native" => "native/darner.exe",
            _ => "darner.exe",
        };
        let exe = build_dir.join(exe_name);
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"fake exe").unwrap();
        if build_id == "darner-native" {
            // The launcher at the root and the generated program's library beside it.
            fs::write(build_dir.join("darner.exe"), b"darner launcher").unwrap();
            fs::write(build_dir.join("native/darner_native.dll"), b"darner native").unwrap();
        }
        fs::write(
            exe.parent().unwrap().join("vcruntime140.dll"),
            b"build file",
        )
        .unwrap();
        // A manually placed proxy dll that a mod will replace.
        fs::write(
            exe.parent().unwrap().join("xinput1_4.dll"),
            b"someone else's loader",
        )
        .unwrap();

        let z = root.join("zips");
        fs::create_dir_all(&z).unwrap();
        let k1 = zip(
            &z.join("k1.zip"),
            &[
                ("bin/xinput1_4.dll", b"kerosene loader v1"),
                ("mods/Kerosene/kerosene.asi", b"kerosene v1"),
                ("mods/Kerosene/settings.json", b"{\"default\":1}"),
                ("install.bat", b"echo never run"),
            ],
        );
        let k2 = zip(
            &z.join("k2.zip"),
            &[
                ("bin/xinput1_4.dll", b"kerosene loader v2"),
                ("mods/Kerosene/kerosene.asi", b"kerosene v2"),
                ("mods/Kerosene/settings.json", b"{\"default\":2}"),
                ("mods/Kerosene/new-in-v2.dat", b"new"),
            ],
        );
        let vise = zip(
            &z.join("vise.zip"),
            &[
                ("xinput1_4.dll", b"vise loader"),
                ("vise_core.dll", b"core"),
                ("vise.ini", b"[vise]"),
            ],
        );
        let interiors = zip(
            &z.join("oai.zip"),
            &[("plugins/open_interiors.dll", b"oai")],
        );
        let cam = zip(&z.join("cam.zip"), &[("camera.asi", b"cam")]);

        let kero_rules: &[(&str, &str)] = &[
            ("bin/xinput1_4.dll", "{exe}/xinput1_4.dll"),
            ("mods/**", "{mods}/"),
        ];
        let catalog = Catalog {
            builds: default_builds(),
            mods: vec![
                entry(
                    "kerosene",
                    ModKind::Mod,
                    &["{exe}/xinput1_4.dll"],
                    &[],
                    vec![
                        version("0.10.1", k1, kero_rules, &["{mods}/Kerosene/settings.json"]),
                        version("0.10.2", k2, kero_rules, &["{mods}/Kerosene/settings.json"]),
                    ],
                ),
                entry(
                    "vise",
                    ModKind::Framework,
                    &["{exe}/xinput1_4.dll"],
                    &[],
                    vec![version(
                        "1.3.0",
                        vise,
                        &[
                            ("xinput1_4.dll", "{exe}/"),
                            ("vise_core.dll", "{exe}/"),
                            ("vise.ini", "{exe}/"),
                        ],
                        &[],
                    )],
                ),
                entry(
                    "open-all-interiors",
                    ModKind::Mod,
                    &[],
                    &["vise"],
                    vec![version(
                        "1.0.0",
                        interiors,
                        &[("plugins/**", "{exe}/plugins/")],
                        &[],
                    )],
                ),
                entry(
                    "camera",
                    ModKind::Mod,
                    &[],
                    &[],
                    vec![version("1.0.0", cam, &[("camera.asi", "{mods}/")], &[])],
                ),
            ],
            problems: vec![],
            offline: false,
            generated: None,
        };
        let probe = Arc::new(FakeProbe(AtomicBool::new(false)));
        let engine = Engine::new(
            DataDirs::new(root.join("aviary-home")),
            Arc::new(Net::new().unwrap()),
            probe.clone(),
        );
        let install = Install {
            id: Install::id_for(&exe),
            build_id: build_id.into(),
            exe,
            label: "MyBuild".into(),
            origin: Origin::Manual,
            // Builds whose mods folder lives in %LOCALAPPDATA% get a temp folder instead.
            mods_dir: build_id
                .starts_with("darner")
                .then(|| root.join("lad-darner-mods")),
            version: None,
        };
        World {
            _tmp: tmp,
            root,
            engine,
            catalog,
            install,
            probe,
        }
    }

    fn build(&self) -> BuildDef {
        self.catalog.build(&self.install.build_id).unwrap().clone()
    }

    fn builds_dir(&self) -> PathBuf {
        self.root.join("Builds")
    }
}

fn noop(_: u64, _: Option<u64>) {}

#[test]
fn vodka_continued_keeps_the_profile_on_an_in_place_upgrade() {
    use aviary_core::session::Session;
    let mut w = World::new("vodka");
    let dir = w.install.exe_dir();
    w.install.mods_dir = Some(dir.join("custom-mods"));
    w.install.version = Some("0.9.2".into());
    let open = || {
        Session::open_at(
            w.engine.dirs.home.clone(),
            w.engine.http.clone(),
            w.probe.clone(),
        )
        .unwrap()
    };
    let mut s = open();
    let id = s.config.upsert_install(w.install.clone());
    s.save().unwrap();
    let builds = s.builds_offline();
    let t = s.target(&builds, None).unwrap();
    s.engine
        .install(t, &w.catalog, "kerosene", Some("0.10.1"), &noop)
        .unwrap();
    let settings = t.roots().mods.join("Kerosene/settings.json");
    fs::write(&settings, b"mine").unwrap();
    let state = s.engine.state(t).unwrap();
    assert!(!state.backups.is_empty());

    // The update replaces the two programs. Mods and the other build in the folder stay put.
    let exe = dir.join("vodka-continued.exe");
    let launcher = dir.join("vodka-continued-launcher.exe");
    fs::write(&exe, b"continued").unwrap();
    fs::write(&launcher, b"launcher").unwrap();
    fs::write(dir.join("darner.exe"), b"unrelated").unwrap();
    assert_eq!(open().install(None).unwrap().exe, w.install.exe);
    fs::remove_file(&w.install.exe).unwrap();
    let before = snapshot(&dir);
    // Re-selecting in the open session and restarting with the old config both work.
    let d = s
        .resolve_folder(&dir)
        .into_iter()
        .find(|d| d.exe == exe)
        .unwrap();
    assert_eq!(s.add_detected(&d, Origin::Manual, None, None), id);
    assert_eq!(s.install(None).unwrap().exe, exe);

    let mut s = open();
    let i = s.install(None).unwrap();
    assert_eq!(i.exe, exe);
    assert_eq!(i.label, "MyBuild");
    assert_eq!(i.version, None);
    assert_eq!(i.mods_dir, w.install.mods_dir);
    assert_eq!(s.add_detected(&d, Origin::Scan, None, None), id);
    assert_eq!(s.config.installs.len(), 1);
    s.save().unwrap();

    let s = open();
    let builds = s.builds_offline();
    let t = s.target(&builds, None).unwrap();
    assert_eq!(t.install.id, id);
    assert_eq!(t.build.id, "vodka-continued");
    assert_eq!(s.play_target(t), Some(launcher));
    assert!(t.build.processes.contains(&"vodka-continued.exe".into()));
    assert_eq!(s.engine.state(t).unwrap(), state);
    assert_eq!(snapshot(&dir), before);
    assert_eq!(
        fs::read(t.roots().mods.join("Kerosene/settings.json")).unwrap(),
        b"mine"
    );

    s.engine.uninstall(t, "kerosene", false).unwrap();
    assert_eq!(
        fs::read(dir.join("xinput1_4.dll")).unwrap(),
        b"someone else's loader"
    );
}

#[test]
fn full_cycle_leaves_folder_byte_for_byte() {
    let w = World::new("larpcity");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let before = snapshot(&w.builds_dir());
    let exe_dir = w.install.exe_dir();

    // Install 0.10.1: the foreign xinput1_4.dll is moved aside, install.bat is never placed.
    let r = w
        .engine
        .install(t, &w.catalog, "kerosene", Some("0.10.1"), &noop)
        .unwrap();
    assert_eq!(r.backed_up, vec!["{exe}/xinput1_4.dll"]);
    assert_eq!(
        fs::read(exe_dir.join("xinput1_4.dll")).unwrap(),
        b"kerosene loader v1"
    );
    assert!(exe_dir.join("mods/Kerosene/kerosene.asi").is_file());
    assert!(!exe_dir.join("install.bat").exists());
    assert_eq!(r.how_to_use["kerosene"]["en"], "Press F4");

    // Off: every file renamed to .off.
    w.engine
        .set_enabled(t, "kerosene", false, false, &[])
        .unwrap();
    assert!(exe_dir.join("xinput1_4.dll.off").is_file());
    assert!(exe_dir.join("mods/Kerosene/kerosene.asi.off").is_file());
    assert!(!exe_dir.join("mods/Kerosene/kerosene.asi").exists());

    // On again.
    w.engine
        .set_enabled(t, "kerosene", true, false, &[])
        .unwrap();
    assert!(exe_dir.join("mods/Kerosene/kerosene.asi").is_file());

    // The user changes the settings file; update keeps it.
    fs::write(
        exe_dir.join("mods/Kerosene/settings.json"),
        b"{\"mine\":true}",
    )
    .unwrap();
    w.engine
        .update(t, &w.catalog, "kerosene", None, &noop)
        .unwrap();
    assert_eq!(
        fs::read(exe_dir.join("mods/Kerosene/kerosene.asi")).unwrap(),
        b"kerosene v2"
    );
    assert_eq!(
        fs::read(exe_dir.join("mods/Kerosene/settings.json")).unwrap(),
        b"{\"mine\":true}"
    );
    assert!(exe_dir.join("mods/Kerosene/new-in-v2.dat").is_file());

    // Restore previous version.
    let prev = w
        .engine
        .previous_version(t, &w.catalog, "kerosene")
        .unwrap()
        .unwrap();
    assert_eq!(prev, "0.10.1");
    w.engine
        .update(t, &w.catalog, "kerosene", Some(&prev), &noop)
        .unwrap();
    assert_eq!(
        fs::read(exe_dir.join("mods/Kerosene/kerosene.asi")).unwrap(),
        b"kerosene v1"
    );
    assert!(!exe_dir.join("mods/Kerosene/new-in-v2.dat").exists());
    // Going back on purpose keeps that version: no update is offered for it.
    assert!(w.engine.state(t).unwrap().pinned.contains("kerosene"));
    w.engine.set_pinned(t, "kerosene", false).unwrap();
    assert!(w.engine.state(t).unwrap().pinned.is_empty());
    w.engine.set_pinned(t, "kerosene", true).unwrap();

    // Put the settings back as shipped so the final folder can match byte for byte.
    fs::write(
        exe_dir.join("mods/Kerosene/settings.json"),
        b"{\"default\":1}",
    )
    .unwrap();

    // Uninstall: everything gone, the foreign dll is back.
    w.engine.uninstall(t, "kerosene", false).unwrap();
    assert_eq!(snapshot(&w.builds_dir()), before);
    assert!(w.engine.state(t).unwrap().mods.is_empty());
    assert!(w.engine.state(t).unwrap().pinned.is_empty());
}

#[test]
fn changed_files_are_never_deleted() {
    let w = World::new("larpcity");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let exe_dir = w.install.exe_dir();
    w.engine
        .install(t, &w.catalog, "camera", None, &noop)
        .unwrap();
    fs::write(exe_dir.join("mods/camera.asi"), b"user edited").unwrap();

    // Switching off leaves the changed file alone and says so.
    let r = w
        .engine
        .set_enabled(t, "camera", false, false, &[])
        .unwrap();
    assert_eq!(r.changed_files, vec!["{mods}/camera.asi"]);
    assert!(exe_dir.join("mods/camera.asi").is_file());

    // Uninstall moves it to backups instead of deleting.
    let r = w.engine.uninstall(t, "camera", false).unwrap();
    assert_eq!(r.changed_files, vec!["{mods}/camera.asi"]);
    assert!(!exe_dir.join("mods/camera.asi").exists());
    let backups = snapshot(&w.engine.dirs.backups());
    assert!(
        backups
            .values()
            .any(|h| h == &aviary_core::crypto::sha256_bytes(b"user edited")),
        "{backups:?}"
    );
}

/// VC Network names PandaMart; PandaMart's own entry knew nothing of VC Network, so it went in beside it.
#[test]
fn a_conflict_named_by_either_mod_counts() {
    for (named_by, other) in [("kerosene", "vise"), ("vise", "kerosene")] {
        let mut w = World::new("larpcity");
        for m in &mut w.catalog.mods {
            // Without the shared file, only the named conflict is left.
            m.entry.claims.files.clear();
            for r in m.entry.versions.iter_mut().flat_map(|v| &mut v.install) {
                if m.key == "vise" {
                    r.to = "{mods}/vise-apart/".into();
                }
            }
            if m.key == named_by {
                m.entry.conflicts = vec![other.into()];
            }
        }
        let build = w.build();
        let t = Target {
            install: &w.install,
            build: &build,
        };
        w.engine
            .install(t, &w.catalog, "kerosene", None, &noop)
            .unwrap();
        let plan = w.engine.plan_install(t, &w.catalog, "vise", None).unwrap();
        assert_eq!(plan.conflicts.len(), 1, "named by {named_by}");
        assert_eq!(plan.conflicts[0].other_key, "kerosene");
        assert!(plan.conflicts[0].path.is_empty());
    }
}

#[test]
fn conflicts_are_blocked_and_resolvable() {
    let w = World::new("larpcity");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    w.engine
        .install(t, &w.catalog, "kerosene", None, &noop)
        .unwrap();

    // VISE claims the same file: install refuses, plan names the conflict.
    let err = w
        .engine
        .install(t, &w.catalog, "vise", None, &noop)
        .unwrap_err();
    assert_eq!(err.kind(), "conflict");
    let plan = w.engine.plan_install(t, &w.catalog, "vise", None).unwrap();
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(plan.conflicts[0].other_key, "kerosene");

    // "Use VISE": Kerosene goes off, VISE goes in.
    w.engine
        .apply(t, &w.catalog, &plan.steps, &["kerosene".into()], &noop)
        .unwrap();
    let st = w.engine.state(t).unwrap();
    assert!(!st.mods["kerosene"].enabled);
    assert!(st.mods["vise"].enabled);
    assert_eq!(
        fs::read(w.install.exe_dir().join("xinput1_4.dll")).unwrap(),
        b"vise loader"
    );

    // Switching Kerosene back on while VISE is on is refused.
    assert_eq!(
        w.engine
            .set_enabled(t, "kerosene", true, false, &[])
            .unwrap_err()
            .kind(),
        "conflict"
    );
}

#[test]
fn dependencies_come_along_and_cascade() {
    let w = World::new("larpcity");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let plan = w
        .engine
        .plan_install(t, &w.catalog, "open-all-interiors", None)
        .unwrap();
    let keys: Vec<(&str, Action)> = plan
        .steps
        .iter()
        .map(|s| (s.key.as_str(), s.action))
        .collect();
    assert_eq!(
        keys,
        [
            ("vise", Action::Install),
            ("open-all-interiors", Action::Install)
        ]
    );
    w.engine
        .apply(t, &w.catalog, &plan.steps, &[], &noop)
        .unwrap();
    assert!(
        w.install
            .exe_dir()
            .join("plugins/open_interiors.dll")
            .is_file()
    );

    // Switching VISE off needs confirmation; with cascade both go off.
    assert_eq!(
        w.engine
            .set_enabled(t, "vise", false, false, &[])
            .unwrap_err()
            .kind(),
        "conflict"
    );
    w.engine.set_enabled(t, "vise", false, true, &[]).unwrap();
    let st = w.engine.state(t).unwrap();
    assert!(!st.mods["vise"].enabled && !st.mods["open-all-interiors"].enabled);

    // Switching the mod on brings its helper back.
    w.engine
        .set_enabled(t, "open-all-interiors", true, false, &[])
        .unwrap();
    assert!(w.engine.state(t).unwrap().mods["vise"].enabled);

    // Uninstalling the helper with cascade removes both and leaves no plugins folder.
    w.engine.uninstall(t, "vise", true).unwrap();
    assert!(!w.install.exe_dir().join("plugins").exists());
    assert!(!w.install.exe_dir().join("vise.ini").exists());
}

#[test]
fn game_running_blocks_changes() {
    let w = World::new("vodka");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    w.probe.0.store(true, Ordering::Relaxed);
    assert_eq!(
        w.engine
            .install(t, &w.catalog, "camera", None, &noop)
            .unwrap_err()
            .kind(),
        "game_running"
    );
    w.probe.0.store(false, Ordering::Relaxed);
    w.engine
        .install(t, &w.catalog, "camera", None, &noop)
        .unwrap();
}

#[test]
fn a_framework_can_sit_beside_the_program_on_darner_native() {
    let w = World::new("darner-native");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let roots = w.install.roots(&build);
    assert_eq!(roots.exe, w.root.join("Builds/MyBuild/native"));
    assert_eq!(roots.root, w.root.join("Builds/MyBuild"));
    // VISE is placed beside the generated game program: xinput1_4.dll, its core and its ini.
    w.engine
        .install(t, &w.catalog, "vise", None, &noop)
        .unwrap();
    assert!(roots.exe.join("xinput1_4.dll").is_file());
    assert!(roots.exe.join("vise_core.dll").is_file());
    assert!(roots.exe.join("vise.ini").is_file());
    // Ordinary mods go into the mods folder.
    w.engine
        .install(t, &w.catalog, "camera", None, &noop)
        .unwrap();
    assert!(roots.mods.join("camera.asi").is_file());
}

/// Passes on to the real downloads, slowly, and counts how many run at the same time.
struct SlowHttp {
    inner: Arc<dyn aviary_core::net::Http>,
    busy: std::sync::atomic::AtomicUsize,
    most: std::sync::atomic::AtomicUsize,
    downloads: std::sync::atomic::AtomicUsize,
}

impl aviary_core::net::Http for SlowHttp {
    fn get(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        etag: Option<&str>,
    ) -> aviary_core::error::Result<aviary_core::net::Fetched> {
        self.inner.get(url, headers, etag)
    }
    fn download(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        dest: &Path,
        max_bytes: u64,
        progress: aviary_core::net::Progress,
    ) -> aviary_core::error::Result<()> {
        use std::sync::atomic::Ordering::SeqCst;
        self.downloads.fetch_add(1, SeqCst);
        let now = self.busy.fetch_add(1, SeqCst) + 1;
        self.most.fetch_max(now, SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(150));
        let r = self.inner.download(url, headers, dest, max_bytes, progress);
        self.busy.fetch_sub(1, SeqCst);
        r
    }
}

#[test]
fn fetching_ahead_and_installing_the_same_mod_download_it_once() {
    let w = World::new("larpcity");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let http = Arc::new(SlowHttp {
        inner: w.engine.http.clone(),
        busy: Default::default(),
        most: Default::default(),
        downloads: Default::default(),
    });
    let ahead = Engine::new(w.engine.dirs.clone(), http.clone(), w.engine.probe.clone());
    let now = Engine::new(w.engine.dirs.clone(), http.clone(), w.engine.probe.clone());
    std::thread::scope(|sc| {
        let a = sc.spawn(|| ahead.prefetch(t, &w.catalog, "camera", None, &noop));
        let b = sc.spawn(|| now.install(t, &w.catalog, "camera", None, &noop));
        a.join().unwrap().unwrap();
        b.join().unwrap().unwrap();
    });
    let read = |n: &std::sync::atomic::AtomicUsize| n.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!((read(&http.most), read(&http.downloads)), (1, 1));
}

#[test]
fn the_downloads_for_one_apply_run_side_by_side() {
    let w = World::new("larpcity");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let http = Arc::new(SlowHttp {
        inner: w.engine.http.clone(),
        busy: Default::default(),
        most: Default::default(),
        downloads: Default::default(),
    });
    let engine = Engine::new(w.engine.dirs.clone(), http.clone(), w.engine.probe.clone());
    // Installing a mod that needs a helper is one apply with two install steps.
    let plan = engine
        .plan_install(t, &w.catalog, "open-all-interiors", None)
        .unwrap();
    let to_fetch = plan
        .steps
        .iter()
        .filter(|s| matches!(s.action, Action::Install | Action::Update))
        .count();
    assert_eq!(to_fetch, 2);
    engine
        .apply(t, &w.catalog, &plan.steps, &[], &noop)
        .unwrap();
    let read = |n: &std::sync::atomic::AtomicUsize| n.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(read(&http.most), 2, "both downloads should run at once");
    // Both mods actually landed.
    let state = engine.state(t).unwrap();
    assert!(state.mods.contains_key("vise"));
    assert!(state.mods.contains_key("open-all-interiors"));
}

/// A step that downloads nothing ("Enable vise") before a step that downloads: the progress
/// callback indexes one slot per download, so the step position must not be used as the slot.
#[test]
fn progress_of_a_download_after_a_step_without_one_stays_in_its_slot() {
    let w = World::new("larpcity");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    // Install the framework, then switch it off: installing the mod that needs it starts with
    // an Enable step and has one download after it.
    let plan = w.engine.plan_install(t, &w.catalog, "vise", None).unwrap();
    w.engine
        .apply(t, &w.catalog, &plan.steps, &[], &noop)
        .unwrap();
    w.engine.set_enabled(t, "vise", false, false, &[]).unwrap();
    let plan = w
        .engine
        .plan_install(t, &w.catalog, "open-all-interiors", None)
        .unwrap();
    let actions: Vec<Action> = plan.steps.iter().map(|s| s.action).collect();
    assert_eq!(actions, vec![Action::Enable, Action::Install]);

    // The real file:// download reports progress per chunk.
    let calls = AtomicUsize::new(0);
    let progress = |d: u64, total: Option<u64>| {
        assert!(
            total.is_none_or(|t| d <= t),
            "done {d} is within the total {total:?}"
        );
        calls.fetch_add(1, Ordering::SeqCst);
    };
    w.engine
        .apply(t, &w.catalog, &plan.steps, &[], &progress)
        .unwrap();
    assert!(calls.load(Ordering::SeqCst) > 0, "progress was reported");
    let state = w.engine.state(t).unwrap();
    assert!(state.mods.get("vise").is_some_and(|m| m.enabled));
    assert!(state.mods.contains_key("open-all-interiors"));
}

#[test]
fn darner_refuses_files_beside_the_game() {
    let w = World::new("darner");
    let build = w.build();
    assert!(!build.exe_files);
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let plan = w
        .engine
        .plan_install(t, &w.catalog, "kerosene", None)
        .unwrap();
    assert!(plan.blocked.is_some());
    let err = w
        .engine
        .install(t, &w.catalog, "kerosene", None, &noop)
        .unwrap_err();
    assert_eq!(err.kind(), "invalid");
}

#[test]
fn foreign_files_and_safe_mode() {
    let w = World::new("larpcity");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let exe_dir = w.install.exe_dir();
    fs::create_dir_all(exe_dir.join("mods")).unwrap();
    fs::write(exe_dir.join("mods/manual.asi"), b"hand placed").unwrap();
    w.engine
        .install(t, &w.catalog, "camera", None, &noop)
        .unwrap();

    let foreign = w.engine.foreign(t).unwrap();
    let paths: Vec<&str> = foreign.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        ["{exe}/xinput1_4.dll", "{mods}/manual.asi"],
        "build files like vcruntime140.dll are never listed"
    );

    w.engine
        .set_foreign_enabled(t, "{mods}/manual.asi", false)
        .unwrap();
    assert!(exe_dir.join("mods/manual.asi.off").is_file());
    assert!(
        !w.engine
            .foreign(t)
            .unwrap()
            .iter()
            .find(|f| f.name == "manual.asi")
            .unwrap()
            .enabled
    );
    assert!(
        w.engine
            .set_foreign_enabled(t, "{exe}/vcruntime140.dll", false)
            .is_err()
    );
    w.engine
        .set_foreign_enabled(t, "{mods}/manual.asi", true)
        .unwrap();

    // Safe mode switches everything off and back on.
    let sm = w.engine.safe_mode_on(t).unwrap();
    assert_eq!(sm.ours, vec!["camera"]);
    assert_eq!(sm.foreign.len(), 2);
    assert!(exe_dir.join("mods/camera.asi.off").is_file());
    assert!(exe_dir.join("xinput1_4.dll.off").is_file());
    w.engine.safe_mode_off(t).unwrap();
    assert!(exe_dir.join("mods/camera.asi").is_file());
    assert!(exe_dir.join("mods/manual.asi").is_file());
    assert!(exe_dir.join("xinput1_4.dll").is_file());
}

#[test]
fn hand_placed_vise_plugins_and_packages_are_listed_and_switched() {
    let w = World::new("vodka");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let exe_dir = w.install.exe_dir();
    for (f, body) in [
        ("plugins/speedo.asi", "p"),
        ("plugins/speedo.ini", "settings, not a mod file"),
        ("plugins/.disabled/old.asi", "VISE's own off folder"),
        ("packages/pets/vise.mod.json", "{}"),
        ("packages/pets/scripts/main.luau", "x"),
        ("packages/notes/readme.txt", "no package"),
        ("scripts/taxi.luau", "a script"),
        ("scripts/taxi.json", "its settings"),
        ("scripts/lib/part.luau", "part of a script"),
    ] {
        let p = exe_dir.join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
    let before = snapshot(&exe_dir);
    let seen: Vec<(String, String)> = w
        .engine
        .foreign(t)
        .unwrap()
        .into_iter()
        .filter(|f| f.path != "{exe}/xinput1_4.dll")
        .map(|f| (f.path, f.name))
        .collect();
    assert_eq!(
        seen,
        [
            ("{exe}/packages/pets/vise.mod.json".into(), "pets".into()),
            ("{exe}/plugins/speedo.asi".into(), "speedo.asi".into()),
            ("{exe}/scripts/taxi.luau".into(), "taxi.luau".into()),
        ]
    );

    for (path, file) in [
        (
            "{exe}/packages/pets/vise.mod.json",
            "packages/pets/vise.mod.json",
        ),
        ("{exe}/plugins/speedo.asi", "plugins/speedo.asi"),
        ("{exe}/scripts/taxi.luau", "scripts/taxi.luau"),
    ] {
        w.engine.set_foreign_enabled(t, path, false).unwrap();
        assert!(!exe_dir.join(file).exists());
        assert!(exe_dir.join(format!("{file}.off")).is_file());
        let f = w.engine.foreign(t).unwrap();
        assert!(!f.iter().find(|f| f.path == path).unwrap().enabled);
        w.engine.set_foreign_enabled(t, path, true).unwrap();
    }
    assert_eq!(snapshot(&exe_dir), before);

    // Nothing else in those folders may be touched.
    for path in [
        "{exe}/plugins/speedo.ini",
        "{exe}/packages/pets/scripts/main.luau",
        "{exe}/plugins/.disabled/old.asi",
        "{exe}/scripts/lib/part.luau",
        "{exe}/scripts/taxi.json",
    ] {
        assert!(
            w.engine.set_foreign_enabled(t, path, false).is_err(),
            "{path}"
        );
    }

    // "Play without mods" takes them along and puts them back.
    w.engine.safe_mode_on(t).unwrap();
    assert!(!exe_dir.join("plugins/speedo.asi").exists());
    assert!(!exe_dir.join("packages/pets/vise.mod.json").exists());
    w.engine.safe_mode_off(t).unwrap();
    assert_eq!(snapshot(&exe_dir), before);
}

#[test]
fn hand_placed_mods_are_removed_with_their_own_files() {
    let w = World::new("larpcity");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let exe_dir = w.install.exe_dir();
    for f in [
        "mods/manual.asi",
        "mods/manual.json",
        "mods/other.json",
        "packages/pets/vise.mod.json",
        "packages/pets/scripts/main.luau",
    ] {
        let p = exe_dir.join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, b"x").unwrap();
    }
    w.engine
        .install(t, &w.catalog, "camera", None, &noop)
        .unwrap();
    let f = w.engine.foreign(t).unwrap();
    let manual = f.iter().find(|f| f.name == "manual.asi").unwrap();
    assert_eq!(manual.beside, ["manual.json"]);
    assert!(manual.added.is_some());

    let delete = |files: &[std::path::PathBuf]| -> aviary_core::Result<()> {
        for f in files {
            if f.is_dir() {
                fs::remove_dir_all(f).unwrap();
            } else {
                fs::remove_file(f).unwrap();
            }
        }
        Ok(())
    };
    // One that is off goes as well, and is forgotten.
    w.engine
        .set_foreign_enabled(t, "{mods}/manual.asi", false)
        .unwrap();
    w.engine
        .remove_foreign(t, "{mods}/manual.asi", &delete)
        .unwrap();
    assert!(!exe_dir.join("mods/manual.asi.off").exists());
    assert!(!exe_dir.join("mods/manual.json").exists());
    assert!(exe_dir.join("mods/other.json").is_file());
    assert!(w.engine.state(t).unwrap().foreign_disabled.is_empty());

    w.engine
        .remove_foreign(t, "{exe}/packages/pets/vise.mod.json", &delete)
        .unwrap();
    assert!(!exe_dir.join("packages/pets").exists());

    // Never a mod aVIary installed, a file of the build, or something that is not there.
    for path in [
        "{mods}/camera.asi",
        "{exe}/vcruntime140.dll",
        "{mods}/gone.asi",
    ] {
        assert!(
            w.engine.remove_foreign(t, path, &|_| panic!()).is_err(),
            "{path}"
        );
    }
}

/// Says yes to every name in a fixed list of running programs.
struct Running(&'static str);
impl ProcessProbe for Running {
    fn running(&self, names: &[String]) -> Vec<String> {
        names.iter().filter(|n| *n == self.0).cloned().collect()
    }
}

#[test]
fn a_renamed_vodka_fork_is_seen_running_and_opens_its_own_launcher() {
    let mut w = World::new("vodka");
    let dir = w.install.exe_dir();
    let exe = dir.join("vodka-next.exe");
    fs::rename(&w.install.exe, &exe).unwrap();
    w.install.exe = exe;
    let _ = fs::remove_file(dir.join("vodka-launcher.exe"));
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    assert_eq!(w.engine.play_target(t), None);
    let launcher = dir.join("vodka-next-launcher.exe");
    fs::write(&launcher, b"x").unwrap();
    assert_eq!(w.engine.play_target(t), Some(launcher));

    assert!(w.engine.guard(t).is_ok());
    for name in ["vodka-next.exe", "vodka-next-launcher.exe", "vodka.exe"] {
        w.engine.probe = std::sync::Arc::new(Running(name));
        assert!(w.engine.guard(t).is_err(), "{name}");
    }
}

struct Offline;

impl aviary_core::net::Http for Offline {
    fn get(
        &self,
        _: &str,
        _: &[(&str, &str)],
        _: Option<&str>,
    ) -> aviary_core::error::Result<aviary_core::net::Fetched> {
        Err(aviary_core::error::Error::Network("offline".into()))
    }
    fn download(
        &self,
        _: &str,
        _: &[(&str, &str)],
        _: &Path,
        _: u64,
        _: aviary_core::net::Progress,
    ) -> aviary_core::error::Result<()> {
        Err(aviary_core::error::Error::Network("offline".into()))
    }
}

#[test]
fn prefetch_fetches_the_next_mod_into_the_library_without_touching_the_build() {
    let mut w = World::new("clancy");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    w.engine
        .install(t, &w.catalog, "kerosene", Some("0.10.1"), &noop)
        .unwrap();
    let before = snapshot(&w.install.exe_dir());
    assert!(aviary_core::library::get(&w.engine.dirs, "kerosene", "0.10.2").is_none());

    w.engine
        .prefetch(t, &w.catalog, "kerosene", None, &noop)
        .unwrap();
    assert!(aviary_core::library::get(&w.engine.dirs, "kerosene", "0.10.2").is_some());
    // A mod that is not installed either: fetched, not placed.
    w.engine
        .prefetch(t, &w.catalog, "camera", None, &noop)
        .unwrap();
    assert!(aviary_core::library::get(&w.engine.dirs, "camera", "1.0.0").is_some());
    assert!(!w.engine.state(t).unwrap().mods.contains_key("camera"));
    assert_eq!(snapshot(&w.install.exe_dir()), before);

    // The update that follows has its files already and needs no network.
    w.engine.http = Arc::new(Offline);
    w.engine
        .update(t, &w.catalog, "kerosene", None, &noop)
        .unwrap();
    assert!(
        w.install
            .exe_dir()
            .join("mods/Kerosene/kerosene.asi")
            .is_file()
    );
    assert_eq!(
        w.engine.state(t).unwrap().mods["kerosene"].version,
        "0.10.2"
    );
}

#[test]
fn health_matches_the_separate_checks() {
    let w = World::new("clancy");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    w.engine
        .install(t, &w.catalog, "kerosene", None, &noop)
        .unwrap();
    let dir = w.install.exe_dir();
    // One file gone, one changed, one file aVIary did not put there.
    fs::remove_file(dir.join("mods/Kerosene/kerosene.asi")).unwrap();
    fs::write(dir.join("mods/Kerosene/new-in-v2.dat"), b"tampered").unwrap();
    fs::write(dir.join("mods/loose.dll"), b"someone else's").unwrap();
    let health = w.engine.health(t).unwrap();
    let repair = w.engine.repair(t).unwrap();
    assert_eq!(health.repair.problems, repair.problems);
    assert_eq!(health.repair.problems.len(), 2);
    assert!(
        health
            .repair
            .problems
            .iter()
            .any(|p| p.kind == ProblemKind::Missing)
    );
    assert!(
        health
            .repair
            .problems
            .iter()
            .any(|p| p.kind == ProblemKind::Changed)
    );
    // The same order as the mods and their files: the list does not jump when hashing runs side by side.
    let mut sorted = health.repair.problems.clone();
    sorted
        .sort_by(|a, b| (a.key.as_str(), a.path.as_str()).cmp(&(b.key.as_str(), b.path.as_str())));
    assert_eq!(health.repair.problems, sorted);
    assert_eq!(health.foreign, w.engine.foreign(t).unwrap());
    assert!(health.foreign.iter().any(|f| f.name == "loose.dll"));
    assert_eq!(
        health.state.mods.len(),
        w.engine.state(t).unwrap().mods.len()
    );
    assert!(!health.repair.roots_missing);
}

#[test]
fn repair_finds_and_fixes_missing_files() {
    let w = World::new("clancy");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    w.engine
        .install(t, &w.catalog, "kerosene", None, &noop)
        .unwrap();
    let asi = w.install.exe_dir().join("mods/Kerosene/kerosene.asi");
    fs::remove_file(&asi).unwrap();
    let r = w.engine.repair(t).unwrap();
    assert_eq!(r.problems.len(), 1);
    w.engine.fix(t, &w.catalog, "kerosene", &noop).unwrap();
    assert!(asi.is_file());
    assert!(w.engine.repair(t).unwrap().problems.is_empty());
}

#[test]
fn bad_hash_is_refused_before_extracting() {
    let mut w = World::new("larpcity");
    let build = w.build();
    w.catalog
        .mods
        .iter_mut()
        .find(|m| m.key == "camera")
        .unwrap()
        .entry
        .versions[0]
        .asset
        .sha256 = "0".repeat(64);
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let err = w
        .engine
        .install(t, &w.catalog, "camera", None, &noop)
        .unwrap_err();
    assert_eq!(err.kind(), "download_changed");
    assert!(!w.install.exe_dir().join("mods").exists());
}

#[test]
fn large_downloads_are_named_with_their_disk_space() {
    let mut w = World::new("larpcity");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let plan = w
        .engine
        .plan_install(t, &w.catalog, "camera", None)
        .unwrap();
    assert!(
        !plan
            .warnings
            .iter()
            .any(|x| matches!(x, PlanWarning::LargeDownload { .. }))
    );
    // A texture pack of 600 MB: said beforehand, with about twice that on disk.
    let big = 600 * 1024 * 1024;
    w.catalog
        .mods
        .iter_mut()
        .find(|m| m.key == "camera")
        .unwrap()
        .entry
        .versions[0]
        .asset
        .size = big;
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let plan = w
        .engine
        .plan_install(t, &w.catalog, "camera", None)
        .unwrap();
    let found = plan.warnings.iter().find_map(|x| match x {
        PlanWarning::LargeDownload { bytes, need, .. } => Some((*bytes, *need)),
        _ => None,
    });
    assert_eq!(found, Some((big, 2 * big)));
}

#[test]
fn moved_build_folder_is_reported() {
    let w = World::new("larpcity");
    let build = w.build();
    let mut gone = w.install.clone();
    gone.exe = w.root.join("nowhere/bin/larp.exe");
    let t = Target {
        install: &gone,
        build: &build,
    };
    assert_eq!(
        w.engine
            .install(t, &w.catalog, "camera", None, &noop)
            .unwrap_err()
            .kind(),
        "folder_missing"
    );
    assert!(w.engine.repair(t).unwrap().roots_missing);
}

#[test]
fn programs_ini_single_files_and_installers() {
    let mut w = World::new("larpcity");
    let z = w.root.join("zips");
    // A co-op mod: a dll for the mods folder plus its launcher program and a helper script.
    let coop = zip(
        &z.join("coop.zip"),
        &[
            ("coop/coop.dll", b"coop"),
            ("coop/coop-launcher.exe", b"MZ launcher"),
            ("coop/host.bat", b"echo never"),
        ],
    );
    let mut coop_v = version("1.0.0", coop, &[], &[]);
    coop_v.install = vec![
        InstallRule {
            from: "coop/*.dll".into(),
            to: "{mods}/".into(),
            program: false,
            web: false,
        },
        InstallRule {
            from: "coop/coop-launcher.exe".into(),
            to: "{mods}/".into(),
            program: true,
            web: false,
        },
    ];
    coop_v.launch = vec![Launch {
        from: "coop/coop-launcher.exe".into(),
        label: text("Open co-op"),
    }];
    // A script mod that needs a value in VISE's ini.
    let patrol = zip(
        &z.join("patrol.zip"),
        &[("scripts/patrol.luau", b"-- patrol")],
    );
    let mut patrol_v = version("1.0.0", patrol, &[("scripts/**", "{exe}/scripts/")], &[]);
    patrol_v.ini = vec![IniSetting {
        file: "{exe}/vise.ini".into(),
        section: "vise".into(),
        key: "max_source_bytes".into(),
        value: "262144".into(),
    }];
    // A single dll download (not a zip).
    let dll = z.join("dxgi.dll");
    fs::write(&dll, b"MZ ultrawide").unwrap();
    let uw = Asset {
        url: file_url(&dll),
        sha256: sha256_file(&dll).unwrap(),
        size: fs::metadata(&dll).unwrap().len(),
    };
    // A mod only its own installer can place: a single .exe download.
    let setup = z.join("Radio-Setup.exe");
    fs::write(&setup, b"MZ setup").unwrap();
    let mut radio_v = version(
        "2.0.0",
        Asset {
            url: file_url(&setup),
            sha256: sha256_file(&setup).unwrap(),
            size: fs::metadata(&setup).unwrap().len(),
        },
        &[],
        &[],
    );
    radio_v.installer = Some(Installer {
        file: "Radio-Setup.exe".into(),
        install_args: vec![],
        uninstall_args: vec!["-Uninstall".into()],
        uninstall_help: Text::new(),
        placed: vec!["{mods}/radio.json".into(), "{exe}/radio.dll".into()],
    });
    w.catalog.mods.extend([
        entry("coop", ModKind::Mod, &[], &[], vec![coop_v]),
        entry("patrol", ModKind::Mod, &[], &["vise"], vec![patrol_v]),
        entry(
            "ultrawide",
            ModKind::Mod,
            &[],
            &[],
            vec![version("0.1.0", uw, &[("dxgi.dll", "{exe}/")], &[])],
        ),
        entry("radio", ModKind::Mod, &[], &[], vec![radio_v]),
    ]);
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let before = snapshot(&w.builds_dir());
    let exe_dir = w.install.exe_dir();
    let mods_dir = exe_dir.join("mods");
    for key in ["coop", "patrol", "ultrawide", "radio"] {
        let plan = w.engine.plan_install(t, &w.catalog, key, None).unwrap();
        assert!(plan.blocked.is_none(), "{key}: {:?}", plan.blocked);
        let r = w
            .engine
            .apply(t, &w.catalog, &plan.steps, &[], &noop)
            .unwrap();
        assert_eq!(
            r.run_installers,
            if key == "radio" {
                vec!["radio"]
            } else {
                vec![]
            }
        );
    }

    // The program is placed and can be started; the script never is.
    assert!(mods_dir.join("coop-launcher.exe").is_file());
    assert!(!mods_dir.join("host.bat").exists());
    let p = w.engine.program(t, "coop", 0).unwrap();
    assert_eq!(p.path, mods_dir.join("coop-launcher.exe"));
    // A changed program is refused.
    fs::write(mods_dir.join("coop-launcher.exe"), b"MZ evil").unwrap();
    assert_eq!(
        w.engine.program(t, "coop", 0).unwrap_err().kind(),
        "invalid"
    );
    fs::write(mods_dir.join("coop-launcher.exe"), b"MZ launcher").unwrap();
    // Switched off, it cannot be started.
    w.engine.set_enabled(t, "coop", false, false, &[]).unwrap();
    assert!(w.engine.program(t, "coop", 0).is_err());
    w.engine.set_enabled(t, "coop", true, false, &[]).unwrap();

    // The ini value is set while the mod is on and taken out when it is off.
    let ini = || fs::read_to_string(exe_dir.join("vise.ini")).unwrap();
    assert!(ini().contains("max_source_bytes = 262144"), "{}", ini());
    w.engine
        .set_enabled(t, "patrol", false, false, &[])
        .unwrap();
    assert!(!ini().contains("max_source_bytes"), "{}", ini());
    w.engine.set_enabled(t, "patrol", true, false, &[]).unwrap();
    assert!(ini().contains("max_source_bytes = 262144"));

    // The single dll landed under its own name.
    assert_eq!(fs::read(exe_dir.join("dxgi.dll")).unwrap(), b"MZ ultrawide");

    // The installer mod places nothing, cannot be switched, and its installer comes from the library.
    let st = w.engine.state(t).unwrap();
    assert!(st.mods["radio"].files.is_empty() && st.mods["radio"].installer.is_some());
    assert_eq!(
        w.engine
            .set_enabled(t, "radio", false, false, &[])
            .unwrap_err()
            .kind(),
        "invalid"
    );
    let un = w.engine.installer(t, &w.catalog, "radio", true).unwrap();
    assert_eq!(un.args, vec!["-Uninstall"]);
    assert_eq!(fs::read(&un.path).unwrap(), b"MZ setup");
    // aVIary sees whether that installer did its work; for a mod without known files it cannot tell.
    let placed = |c: &Catalog| w.engine.installer_placed(t, c, "radio").unwrap();
    assert_eq!(placed(&w.catalog), Some(false));
    fs::write(exe_dir.join("radio.dll"), b"MZ radio").unwrap();
    assert_eq!(placed(&w.catalog), Some(true));
    fs::remove_file(exe_dir.join("radio.dll")).unwrap();
    assert_eq!(placed(&w.catalog), Some(false));
    let mut unknown = w.catalog.clone();
    for m in unknown.mods.iter_mut().filter(|m| m.key == "radio") {
        m.entry.versions[0].installer.as_mut().unwrap().placed = vec![];
    }
    assert_eq!(placed(&unknown), None);
    // Safe mode leaves it alone.
    w.engine.safe_mode_on(t).unwrap();
    assert!(w.engine.state(t).unwrap().mods["radio"].enabled);
    w.engine.safe_mode_off(t).unwrap();

    // Everything out again: the folder is exactly as before (vise.ini went with VISE).
    for key in ["radio", "ultrawide", "coop", "vise"] {
        w.engine.uninstall(t, key, true).unwrap();
    }
    assert_eq!(snapshot(&w.builds_dir()), before);
}

#[test]
fn mod_lists_switch_sets_and_share() {
    let w = World::new("larpcity");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let before = snapshot(&w.root.join("builds"));
    for key in ["open-all-interiors", "camera"] {
        let plan = w.engine.plan_install(t, &w.catalog, key, None).unwrap();
        w.engine
            .apply(t, &w.catalog, &plan.steps, &[], &noop)
            .unwrap();
    }
    let on = |k: &str| w.engine.state(t).unwrap().mods[k].enabled;
    // The default list holds what is on now.
    let v = w.engine.lists(t).unwrap();
    assert_eq!(v.active, "Default");
    assert_eq!(v.lists[0].mods, ["camera", "open-all-interiors", "vise"]);

    // A list with only the camera, switched to: the rest goes off.
    w.engine
        .save_list(t, "Photo mode", Some(vec!["camera".into()]))
        .unwrap();
    let r = w.engine.switch_list(t, "Photo mode").unwrap();
    assert!(r.done.contains(&"off:vise".to_string()));
    assert!(on("camera") && !on("vise") && !on("open-all-interiors"));

    // Switching mods by hand while a list is active changes that list.
    w.engine
        .set_enabled(t, "open-all-interiors", true, false, &[])
        .unwrap();
    assert!(on("vise"), "helpers come along");
    w.engine.switch_list(t, "Default").unwrap();
    let v = w.engine.lists(t).unwrap();
    let photo = v.lists.iter().find(|l| l.name == "Photo mode").unwrap();
    assert_eq!(photo.mods, ["camera", "open-all-interiors", "vise"]);

    // Lists name helpers they need; switching brings them back.
    w.engine.set_enabled(t, "vise", false, true, &[]).unwrap();
    w.engine
        .save_list(t, "Interiors", Some(vec!["open-all-interiors".into()]))
        .unwrap();
    w.engine.switch_list(t, "Interiors").unwrap();
    assert!(on("open-all-interiors") && on("vise") && !on("camera"));

    // Rename, refuse deleting the active one, delete another.
    w.engine.rename_list(t, "Interiors", "Inside").unwrap();
    assert_eq!(w.engine.lists(t).unwrap().active, "Inside");
    assert!(w.engine.delete_list(t, "Inside").is_err());
    w.engine.delete_list(t, "Photo mode").unwrap();
    assert!(w.engine.switch_list(t, "Photo mode").is_err());

    // Sharing and reading back: everything is already installed here.
    let st = w.engine.state(t).unwrap();
    let shared = aviary_core::lists::share(
        "Inside",
        &aviary_core::lists::current(&st),
        &w.catalog,
        &[],
        &st,
        "larp",
    );
    let code = aviary_core::lists::encode(&shared);
    let p = aviary_core::lists::preview(
        aviary_core::lists::decode(&code).unwrap(),
        &w.catalog,
        &[],
        &st,
    );
    assert!(
        p.items
            .iter()
            .all(|i| i.status == aviary_core::lists::ImportStatus::Installed)
    );
    assert!(p.missing_sources.is_empty());

    // Uninstalling drops the mod from every list; the folder ends as it began.
    let keys: Vec<String> = st.mods.keys().cloned().collect();
    for k in keys {
        let _ = w.engine.uninstall(t, &k, true);
    }
    assert!(
        w.engine
            .lists(t)
            .unwrap()
            .lists
            .iter()
            .all(|l| l.mods.is_empty())
    );
    assert_eq!(snapshot(&w.root.join("builds")), before);
}

#[test]
fn another_installs_active_list_can_be_taken_over_here() {
    let w = World::new("larpcity");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    for key in ["open-all-interiors", "camera"] {
        let plan = w.engine.plan_install(t, &w.catalog, key, None).unwrap();
        w.engine
            .apply(t, &w.catalog, &plan.steps, &[], &noop)
            .unwrap();
    }
    // A second install of the same build in another folder: nothing installed there yet.
    let exe = w
        .root
        .join("Builds")
        .join("Second")
        .join("bin")
        .join("larp.exe");
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::write(&exe, b"fake exe").unwrap();
    let other = Install {
        id: Install::id_for(&exe),
        build_id: "larpcity".into(),
        exe,
        label: "Second".into(),
        origin: Origin::Manual,
        mods_dir: None,
        version: None,
    };
    let t2 = Target {
        install: &other,
        build: &build,
    };

    // What the first install has on, as a shared list: the same as clicking Share.
    let from = w.engine.state(t).unwrap();
    let shared = aviary_core::lists::active_shared(&from, &w.catalog, &[], "larp");
    assert_eq!(
        (&shared.name, &shared.build),
        (&"Default".to_string(), &"larp".to_string())
    );
    let ids: Vec<&str> = shared.mods.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["camera", "open-all-interiors", "vise"]);
    let code = aviary_core::lists::encode(&shared);

    // On the second install every one of them is yet to come.
    let here = w.engine.state(t2).unwrap();
    let p = aviary_core::lists::preview(
        aviary_core::lists::decode(&code).unwrap(),
        &w.catalog,
        &[],
        &here,
    );
    assert!(p.missing_sources.is_empty());
    assert!(
        p.items
            .iter()
            .all(|i| i.status == aviary_core::lists::ImportStatus::Install),
        "{:?}",
        p.items.iter().map(|i| &i.status).collect::<Vec<_>>()
    );

    // Install only what is ticked (everything but the camera) ...
    for item in p.items.iter().filter(|i| i.id != "camera") {
        let plan = w
            .engine
            .plan_install(t2, &w.catalog, item.key.as_deref().unwrap(), None)
            .unwrap();
        w.engine
            .apply(t2, &w.catalog, &plan.steps, &[], &noop)
            .unwrap();
    }
    let now = w.engine.state(t2).unwrap();
    let p2 = aviary_core::lists::preview(
        aviary_core::lists::decode(&code).unwrap(),
        &w.catalog,
        &[],
        &now,
    );
    let status = |id: &str| p2.items.iter().find(|i| i.id == id).unwrap().status.clone();
    assert_eq!(status("camera"), aviary_core::lists::ImportStatus::Install);
    assert_eq!(
        status("open-all-interiors"),
        aviary_core::lists::ImportStatus::Installed
    );
    assert_eq!(status("vise"), aviary_core::lists::ImportStatus::Installed);
}

#[test]
fn mods_that_ship_the_same_file_each_keep_their_copy() {
    // Several mods ship their own ViceHook.dll; only one can be on, but every switched-off copy must
    // survive and none may be taken for a stranger's file.
    let mut w = World::new("vodka");
    let z = w.root.join("zips");
    for (id, body) in [
        ("hook-a", "hook A"),
        ("hook-b", "hook B"),
        ("hook-c", "hook C"),
    ] {
        let a = zip(
            &z.join(format!("{id}.zip")),
            &[
                ("mods/ViceHook.dll", body.as_bytes()),
                (&format!("mods/{id}.asi"), b"plugin"),
            ],
        );
        w.catalog.mods.push(entry(
            id,
            ModKind::Mod,
            &["{mods}/ViceHook.dll"],
            &[],
            vec![version("1.0.0", a, &[("mods/**", "{mods}/")], &[])],
        ));
    }
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let mods = w.install.exe_dir().join("mods");
    let hook = || fs::read_to_string(mods.join("ViceHook.dll")).ok();
    let clean = || {
        let r = w.engine.repair(t).unwrap();
        assert!(r.problems.is_empty(), "{:?}", r.problems);
    };
    w.engine
        .install(t, &w.catalog, "hook-a", None, &noop)
        .unwrap();
    for (id, other) in [("hook-b", "hook-a"), ("hook-c", "hook-b")] {
        let plan = w.engine.plan_install(t, &w.catalog, id, None).unwrap();
        w.engine
            .apply(t, &w.catalog, &plan.steps, &[other.into()], &noop)
            .unwrap();
        clean();
    }
    assert_eq!(hook().as_deref(), Some("hook C"));
    assert!(w.engine.state(t).unwrap().backups.is_empty());

    w.engine
        .set_enabled(t, "hook-c", false, false, &[])
        .unwrap();
    clean();
    assert_eq!(hook(), None);

    for (on, off) in [
        ("hook-b", None),
        ("hook-a", Some("hook-b")),
        ("hook-c", Some("hook-a")),
    ] {
        if let Some(off) = off {
            w.engine.set_enabled(t, off, false, false, &[]).unwrap();
        }
        w.engine.set_enabled(t, on, true, false, &[]).unwrap();
        clean();
        let want = format!("hook {}", on.chars().last().unwrap().to_ascii_uppercase());
        assert_eq!(hook().as_deref(), Some(want.as_str()));
    }

    for id in ["hook-a", "hook-b", "hook-c"] {
        w.engine.uninstall(t, id, false).unwrap();
        clean();
    }
    assert!(!mods.join("ViceHook.dll").exists());
    assert!(!mods.join("ViceHook.dll.off").exists());
    let st = w.engine.state(t).unwrap();
    assert!(st.backups.is_empty() && st.mods.is_empty());
}

#[test]
fn fix_brings_back_copies_set_aside_by_an_earlier_clash() {
    // State left by aVIary 0.1.5: two switched-off owners of one name, the second one's copy in the
    // backups as if it were a stranger's file.
    let mut w = World::new("vodka");
    let z = w.root.join("zips");
    for (id, body) in [("hook-a", "hook A"), ("hook-b", "hook B")] {
        let a = zip(
            &z.join(format!("{id}.zip")),
            &[("ViceHook.dll", body.as_bytes())],
        );
        w.catalog.mods.push(entry(
            id,
            ModKind::Mod,
            &["{mods}/ViceHook.dll"],
            &[],
            vec![version("1.0.0", a, &[("ViceHook.dll", "{mods}/")], &[])],
        ));
    }
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let mods = w.install.exe_dir().join("mods");
    w.engine
        .install(t, &w.catalog, "hook-a", None, &noop)
        .unwrap();
    w.engine
        .set_enabled(t, "hook-a", false, false, &[])
        .unwrap();
    w.engine
        .install(t, &w.catalog, "hook-b", None, &noop)
        .unwrap();
    w.engine
        .set_enabled(t, "hook-b", false, false, &[])
        .unwrap();
    // Make it look like the old clash: hook-b's parked copy went to the backups instead.
    let home = w.root.join("aviary-home");
    let parked: Vec<_> = walkdir::WalkDir::new(home.join("parked"))
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .map(|e| e.path().to_path_buf())
        .collect();
    assert_eq!(parked.len(), 1);
    let stored = "foreign/old/mods/ViceHook.dll";
    let dest = home
        .join("backups")
        .join(&w.install.id)
        .join("foreign/old/mods/ViceHook.dll");
    fs::create_dir_all(dest.parent().unwrap()).unwrap();
    fs::rename(&parked[0], &dest).unwrap();
    let sf = home.join("state").join(format!("{}.json", w.install.id));
    let mut st: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&sf).unwrap()).unwrap();
    st["backups"] = serde_json::json!([{
        "original": "{mods}/ViceHook.dll",
        "stored": stored,
        "sha256": sha256_file(&dest).unwrap(),
        "for_mod": "hook-a"
    }]);
    fs::write(&sf, serde_json::to_string(&st).unwrap()).unwrap();
    let r = w.engine.repair(t).unwrap();
    assert_eq!(r.problems.len(), 1);
    assert_eq!(r.problems[0].key, "hook-b");
    w.engine.fix(t, &w.catalog, "hook-b", &noop).unwrap();
    assert!(w.engine.repair(t).unwrap().problems.is_empty());
    assert!(w.engine.state(t).unwrap().backups.is_empty());
    assert!(!dest.exists());
    w.engine.set_enabled(t, "hook-b", true, false, &[]).unwrap();
    assert_eq!(
        fs::read_to_string(mods.join("ViceHook.dll")).unwrap(),
        "hook B"
    );
}

/// Live (network): sets up a small Python extra with uv, then removes it with the mod.
#[test]
#[ignore]
fn extra_python_env_live() {
    let mut w = World::new("vodka");
    let z = w.root.join("zips");
    let a = zip(
        &z.join("voices.zip"),
        &[
            ("mods/Voices.asi", b"plugin"),
            ("mods/Voices/service/server.py", b"print('hi')\n"),
        ],
    );
    let mut v = version("1.0.0", a, &[("mods/**", "{mods}/")], &[]);
    v.extras = vec![Extra {
        id: "local-voices".into(),
        label: text("Local voices"),
        about: text("test"),
        disk_mb: 1,
        copy: vec![ExtraCopy {
            from: "{mods}/Voices/service/server.py".into(),
            to: "server.py".into(),
        }],
        python: Some(PythonEnv {
            version: "3.12".into(),
            venv: "venv".into(),
            groups: vec![PackageGroup {
                index: "https://pypi.org/simple".into(),
                packages: vec![
                    "six==1.17.0 --hash=sha256:4721f391ed90541fddacab5acf947aa0d3dc7d27b2e1e8eda2be8970586c3274".into(),
                ],
            }],
        }),
        files: vec![ExtraFile {
            url: "https://huggingface.co/rhasspy/piper-voices/resolve/8906ee338f2b6ae9049217f711d93875525f4eb6/en/en_US/amy/medium/en_US-amy-medium.onnx.json".into(),
            sha256: "27490c2197e3e7b566b051fc0b1dae21200e72b44c209731419effdbbe0789e5".into(),
            size: 6289,
            to: "piper/en_US-amy-medium.onnx.json".into(),
        }],
        ini: vec![
            IniSetting {
                file: "{mods}/Voices.ini".into(),
                section: "voice".into(),
                key: "engine".into(),
                value: "local".into(),
            },
            IniSetting {
                file: "{mods}/Voices.ini".into(),
                section: "local".into(),
                key: "home".into(),
                value: "{extra}".into(),
            },
        ],
    }];
    let problems = aviary_core::validate::check_entry(
        &entry("voices", ModKind::Mod, &[], &[], vec![v.clone()]).entry,
        &[],
        None,
    );
    let problems: Vec<_> = problems.iter().filter(|p| p.contains("extra")).collect();
    assert!(problems.is_empty(), "{problems:?}");
    w.catalog
        .mods
        .push(entry("voices", ModKind::Mod, &[], &[], vec![v]));
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    w.engine
        .install(t, &w.catalog, "voices", None, &noop)
        .unwrap();
    let plan = w
        .engine
        .extra_plan(t, &w.catalog, "voices", "local-voices")
        .unwrap();
    assert!(plan.enough_space, "{plan:?}");
    let cancel = AtomicBool::new(false);
    let log = |l: &str| eprintln!("  | {l}");
    w.engine
        .install_extra(t, &w.catalog, "voices", "local-voices", &log, &cancel)
        .unwrap();
    let st = w.engine.state(t).unwrap();
    let rec = &st.mods["voices"].extras[0];
    let py = rec.dir.join("venv").join("Scripts").join("python.exe");
    let out = std::process::Command::new(&py)
        .args([
            "-c",
            "import six, sys; print(six.__version__, sys.version_info[:2])",
        ])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(
        said.contains("1.17.0") && said.contains("(3, 12)"),
        "{said}"
    );
    assert!(rec.dir.join("server.py").is_file());
    assert!(rec.dir.join("piper/en_US-amy-medium.onnx.json").is_file());
    let ini_path = w.install.exe_dir().join("mods/Voices.ini");
    let ini = fs::read_to_string(&ini_path).unwrap();
    assert!(ini.contains("engine = local"), "{ini}");
    assert!(
        ini.contains(&format!("home = {}", rec.dir.display())),
        "{ini}"
    );

    let dir = rec.dir.clone();
    w.engine.uninstall(t, "voices", false).unwrap();
    assert!(!dir.exists());
    let ini = fs::read_to_string(&ini_path).unwrap_or_default();
    assert!(!ini.contains("engine = local"), "{ini}");
}

#[test]
fn a_github_mod_whose_zip_cannot_be_placed_falls_back_to_its_lone_plugin() {
    // NSFWear's release: a zip that only holds the Linux build, and the Windows plugin on its own.
    let mut w = World::new("vodka");
    let z = w.root.join("zips");
    let linux = zip(
        &z.join("NSFWear.zip"),
        &[("NSFWear/libnsfwear.so", b"linux build")],
    );
    let dll_path = z.join("nsfwear.dll");
    fs::write(&dll_path, b"windows plugin").unwrap();
    let dll = Asset {
        url: file_url(&dll_path),
        sha256: sha256_file(&dll_path).unwrap(),
        size: fs::metadata(&dll_path).unwrap().len(),
    };
    let mut v = version("v0.2.0", linux.clone(), &[], &[]);
    v.fallback_assets = vec![dll];
    let mut m = entry("nsfwear", ModKind::Mod, &[], &[], vec![v]);
    m.trust = Trust::Unverified;
    w.catalog.mods.push(m);
    let mut only_linux = entry(
        "linux-only",
        ModKind::Mod,
        &[],
        &[],
        vec![version("1.0.0", linux, &[], &[])],
    );
    only_linux.trust = Trust::Unverified;
    w.catalog.mods.push(only_linux);
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    w.engine
        .install(t, &w.catalog, "nsfwear", None, &noop)
        .unwrap();
    let state = w.engine.state(t).unwrap();
    let placed: Vec<String> = state.mods["nsfwear"]
        .files
        .iter()
        .map(|f| f.path.rel.to_lowercase())
        .collect();
    assert_eq!(placed, ["nsfwear.dll"]);
    // Placed again from the library, without a download of the zip that did not fit.
    w.engine.uninstall(t, "nsfwear", false).unwrap();
    w.engine
        .install(t, &w.catalog, "nsfwear", None, &noop)
        .unwrap();
    // A zip with nothing for Windows says so.
    let err = w
        .engine
        .install(t, &w.catalog, "linux-only", None, &noop)
        .unwrap_err()
        .to_string();
    assert!(err.contains("Linux"), "{err}");
}

#[test]
fn a_helper_added_from_its_github_link_counts_for_a_list_mod_that_needs_it() {
    let mut w = World::new("vodka");
    // The user's own copy of camera, added from its GitHub link: another source, the same repo.
    let mut own = w.catalog.get("camera").unwrap().clone();
    own.key = "gh-test-camera/camera".into();
    own.source_id = "gh-test-camera".into();
    own.trust = Trust::Unverified;
    w.catalog.mods.push(own);
    let addon = zip(
        &w.root.join("zips").join("addon.zip"),
        &[("addon.asi", b"addon")],
    );
    w.catalog.mods.push(entry(
        "addon",
        ModKind::Mod,
        &[],
        &["camera"],
        vec![version("1.0.0", addon, &[("addon.asi", "{mods}/")], &[])],
    ));
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    w.engine
        .install(t, &w.catalog, "gh-test-camera/camera", None, &noop)
        .unwrap();
    w.engine
        .install(t, &w.catalog, "addon", None, &noop)
        .unwrap();
    let state = w.engine.state(t).unwrap();
    assert!(
        !state.mods.contains_key("camera"),
        "no second copy of camera"
    );
    assert_eq!(state.mods["addon"].requires, ["gh-test-camera/camera"]);
}

/// A mod with extensions: `homes` needs it, `homes-new` a newer version of it.
fn with_extensions(w: &mut World) {
    let mut add = |id: &str, requires: &[&str], versions: &[&str]| {
        let vs = versions
            .iter()
            .map(|v| {
                let file = format!("{id}-{v}.asi");
                let z = zip(
                    &w.root.join("zips").join(format!("{id}-{v}.zip")),
                    &[(file.as_str(), v.as_bytes())],
                );
                version(v, z, &[(file.as_str(), "{mods}/")], &[])
            })
            .collect();
        w.catalog
            .mods
            .push(entry(id, ModKind::Mod, &[], requires, vs));
    };
    add("inside", &[], &["1.0.0", "2.0.0"]);
    add("homes", &["inside"], &["1.0.0"]);
    add("homes-new", &["inside"], &["1.0.0"]);
    for m in &mut w.catalog.mods {
        if m.key == "inside" {
            m.entry.extensions = vec!["homes".into(), "homes-new".into(), "not-there".into()];
        }
        if m.key == "homes-new" {
            m.entry.requires[0].min = Some("2.0.0".into());
        }
    }
}

#[test]
fn extensions_come_along_and_stay_a_choice() {
    let mut w = World::new("larpcity");
    with_extensions(&mut w);
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let on = |w: &World| -> Vec<String> {
        let s = w.engine.state(t).unwrap();
        s.mods
            .values()
            .filter(|m| m.enabled)
            .map(|m| m.key.clone())
            .collect()
    };
    // An older version: only the extension that works with it, after the mod itself.
    let plan = w
        .engine
        .plan_install(t, &w.catalog, "inside", Some("1.0.0"))
        .unwrap();
    let keys: Vec<_> = plan.steps.iter().map(|s| s.key.as_str()).collect();
    assert_eq!(keys, ["inside", "homes"]);
    assert!(!plan.steps[1].dependency);
    assert_eq!(plan.steps[1].extension_of.as_deref(), Some("inside"));
    let r = w
        .engine
        .apply(t, &w.catalog, &plan.steps, &[], &noop)
        .unwrap();
    assert_eq!(r.extensions, ["HOMES"]);
    assert_eq!(on(&w), ["homes", "inside"]);

    // Switched off by the player, it stays off; the update brings the one that was not there yet.
    w.engine.set_enabled(t, "homes", false, false, &[]).unwrap();
    let r = w
        .engine
        .update(t, &w.catalog, "inside", None, &noop)
        .unwrap();
    assert_eq!(r.extensions, ["HOMES-NEW"]);
    assert_eq!(on(&w), ["homes-new", "inside"]);

    // The mod off and on again: what went off with it comes back, what the player had off does not.
    w.engine.set_enabled(t, "inside", false, true, &[]).unwrap();
    assert!(on(&w).is_empty());
    w.engine.set_enabled(t, "inside", true, false, &[]).unwrap();
    assert_eq!(on(&w), ["homes-new", "inside"]);

    // Removed on purpose: neither another version nor the same one again brings it back.
    w.engine.uninstall(t, "homes", false).unwrap();
    w.engine.uninstall(t, "homes-new", false).unwrap();
    for v in ["1.0.0", "2.0.0"] {
        w.engine
            .update(t, &w.catalog, "inside", Some(v), &noop)
            .unwrap();
        assert_eq!(on(&w), ["inside"]);
    }

    // Everything gone, and installed anew: all of it again.
    w.engine.uninstall(t, "inside", false).unwrap();
    w.engine
        .install(t, &w.catalog, "inside", None, &noop)
        .unwrap();
    assert_eq!(on(&w), ["homes", "homes-new", "inside"]);
}

#[test]
fn an_extension_never_stops_the_mod() {
    let mut w = World::new("larpcity");
    with_extensions(&mut w);
    // One download is not what the list says; the other one is known not to work here.
    let build = w.build();
    for m in &mut w.catalog.mods {
        if m.key == "homes" {
            m.entry.versions[0].asset.sha256 = "0".repeat(64);
        }
        if m.key == "homes-new" {
            m.entry.versions[0]
                .builds
                .insert(build.id.clone(), aviary_core::model::BuildStatus::Broken);
        }
    }
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let r = w
        .engine
        .install(t, &w.catalog, "inside", None, &noop)
        .unwrap();
    assert_eq!(r.extensions_failed, ["HOMES"]);
    assert!(r.extensions.is_empty());
    let s = w.engine.state(t).unwrap();
    assert!(s.mods.contains_key("inside") && !s.mods.contains_key("homes"));
    assert!(s.mods["inside"].extensions.is_empty(), "tried again later");
}

/// Two packs of homes that became one, with a pack of shops beside it: `inside` 2.0.0 names the new two.
fn with_replaced(w: &mut World) {
    let mut add = |id: &str, requires: &[&str], v: &str, files: &[&str]| {
        let data: Vec<(&str, &[u8])> = files.iter().map(|f| (*f, v.as_bytes())).collect();
        let z = zip(&w.root.join("zips").join(format!("{id}-{v}.zip")), &data);
        let rules: Vec<(&str, &str)> = files.iter().map(|f| (*f, "{mods}/homes/")).collect();
        let ver = version(v, z, &rules, &[]);
        match w.catalog.mods.iter_mut().find(|m| m.key == id) {
            Some(m) => m.entry.versions.push(ver),
            None => w
                .catalog
                .mods
                .push(entry(id, ModKind::Mod, &[], requires, vec![ver])),
        }
    };
    add("inside", &[], "1.0.0", &["inside.asi"]);
    add("homes-2", &["inside"], "1.2.0", &["a.json", "b.json"]);
    add("homes-3", &["inside"], "1.0.0", &["c.json", "gone.json"]);
}

fn replace_them(catalog: &mut Catalog, root: &Path) {
    let z = |n: &str, d: &[(&str, &[u8])]| zip(&root.join("zips").join(n), d);
    let i = z("inside-2.zip", &[("inside.asi", b"2.0.0")]);
    let h = z(
        "homes-1.zip",
        &[("a.json", b"new"), ("b.json", b"new"), ("c.json", b"new")],
    );
    let s = z("shops-1.zip", &[("shop.json", b"shop")]);
    let to = "{mods}/homes/";
    catalog.mods.retain(|m| m.key == "inside");
    let m = &mut catalog.mods[0].entry;
    m.versions
        .push(version("2.0.0", i, &[("inside.asi", to)], &[]));
    m.extensions = vec!["homes".into(), "shops".into()];
    let rules = [("a.json", to), ("b.json", to), ("c.json", to)];
    let mut homes = entry(
        "homes",
        ModKind::Mod,
        &[],
        &["inside"],
        vec![version("1.1.0", h, &rules, &[])],
    );
    homes.entry.requires[0].min = Some("2.0.0".into());
    homes.entry.conflicts = vec!["homes-2".into(), "homes-3".into()];
    homes.entry.replaces = homes.entry.conflicts.clone();
    catalog.mods.push(homes);
    catalog.mods.push(entry(
        "shops",
        ModKind::Mod,
        &[],
        &["inside"],
        vec![version("1.0.0", s, &[("shop.json", to)], &[])],
    ));
}

#[test]
fn an_update_brings_what_took_the_place_of_old_extensions() {
    // By the mod itself, by one of the old ones, or by "Update all" in either order.
    for keys in [
        vec!["inside"],
        vec!["homes-2"],
        vec!["inside", "homes-2", "homes-3"],
        vec!["homes-3", "homes-2", "inside"],
    ] {
        let mut w = World::new("larpcity");
        with_replaced(&mut w);
        let build = w.build();
        let t = Target {
            install: &w.install,
            build: &build,
        };
        let dir = w.install.roots(&build).mods.join("homes");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.json"), "the player's own").unwrap();
        for k in ["homes-2", "homes-3"] {
            w.engine.install(t, &w.catalog, k, None, &noop).unwrap();
        }
        w.engine.save_list(t, "Mine", None).unwrap();
        replace_them(&mut w.catalog, &w.root);
        let mut replaced = vec![];
        let mut came = vec![];
        for k in &keys {
            let r = w.engine.update(t, &w.catalog, k, None, &noop).unwrap();
            replaced.extend(r.replaced.values().flatten().cloned());
            came.extend(r.extensions);
        }
        assert_eq!(replaced, ["HOMES-2", "HOMES-3"], "{keys:?}");
        assert_eq!(came, ["SHOPS"], "{keys:?}");
        let s = w.engine.state(t).unwrap();
        let on: Vec<_> = s
            .mods
            .values()
            .filter(|m| m.enabled)
            .map(|m| &m.key)
            .collect();
        assert_eq!(on, ["homes", "inside", "shops"], "{keys:?}");
        assert!(
            s.lists
                .iter()
                .all(|l| !l.mods.iter().any(|k| k == "homes-2" || k == "homes-3"))
        );
        assert!(s.lists[0].mods.contains(&"homes".to_string()));
        for f in ["a.json", "b.json", "c.json"] {
            assert_eq!(std::fs::read_to_string(dir.join(f)).unwrap(), "new", "{f}");
        }
        assert!(!dir.join("gone.json").exists(), "only the old pack had it");
        // Everything out again: the player's own file is back.
        w.engine.uninstall(t, "inside", true).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("a.json")).unwrap(),
            "the player's own"
        );
        assert!(!dir.join("c.json").exists());
    }
}

#[test]
fn what_takes_the_place_of_mods_keeps_the_players_choices() {
    let start = || {
        let mut w = World::new("larpcity");
        with_replaced(&mut w);
        w
    };
    // Both off: the new one comes in off as well.
    let mut w = start();
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    for k in ["homes-2", "homes-3"] {
        w.engine.install(t, &w.catalog, k, None, &noop).unwrap();
        w.engine.set_enabled(t, k, false, false, &[]).unwrap();
    }
    replace_them(&mut w.catalog, &w.root);
    w.engine
        .update(t, &w.catalog, "inside", None, &noop)
        .unwrap();
    let s = w.engine.state(t).unwrap();
    assert!(!s.mods["homes"].enabled && s.mods["shops"].enabled);
    assert!(!s.mods.contains_key("homes-2") && !s.mods.contains_key("homes-3"));

    // The new one does not come in: the old ones stay as they are.
    let mut w = start();
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    for k in ["homes-2", "homes-3"] {
        w.engine.install(t, &w.catalog, k, None, &noop).unwrap();
    }
    replace_them(&mut w.catalog, &w.root);
    for m in &mut w.catalog.mods {
        if m.key == "homes" {
            m.entry.versions[0].asset.sha256 = "0".repeat(64);
        }
    }
    let r = w
        .engine
        .update(t, &w.catalog, "inside", None, &noop)
        .unwrap();
    assert_eq!(r.extensions_failed, ["HOMES"]);
    assert!(r.replaced.is_empty());
    let s = w.engine.state(t).unwrap();
    assert!(s.mods["homes-2"].enabled && s.mods["homes-3"].enabled);
    assert!(
        w.engine
            .update(t, &w.catalog, "homes-2", None, &noop)
            .is_err()
    );
}

#[test]
fn apply_with_a_cancelled_engine_touches_nothing() {
    let w = World::new("larpcity");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let before = snapshot(&w.builds_dir());
    let plan = w
        .engine
        .plan_install(t, &w.catalog, "camera", None)
        .unwrap();
    let cancel = Cancel::new();
    cancel.cancel();
    let engine = Engine::new(
        w.engine.dirs.clone(),
        w.engine.http.clone(),
        w.engine.probe.clone(),
    )
    .with_cancel(cancel);
    let err = engine
        .apply(t, &w.catalog, &plan.steps, &[], &noop)
        .unwrap_err();
    assert_eq!(err.kind(), "cancelled");
    assert_eq!(
        snapshot(&w.builds_dir()),
        before,
        "the build folder is untouched"
    );
}

/// `fix` with a cancel already tripped leaves the build alone, also when there is nothing to
/// download (the file is in the library) and only placing work remains.
#[test]
fn fix_with_a_cancelled_engine_touches_nothing() {
    let w = World::new("larpcity");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    w.engine
        .install(t, &w.catalog, "camera", None, &noop)
        .unwrap();
    let placed = t.roots().mods.join("camera.asi");
    assert!(placed.is_file());
    fs::remove_file(&placed).unwrap();
    let before = snapshot(&w.builds_dir());
    let cancel = Cancel::new();
    cancel.cancel();
    let engine = Engine::new(
        w.engine.dirs.clone(),
        w.engine.http.clone(),
        w.engine.probe.clone(),
    )
    .with_cancel(cancel);
    let err = engine.fix(t, &w.catalog, "camera", &noop).unwrap_err();
    assert_eq!(err.kind(), "cancelled");
    assert!(!placed.exists(), "the missing file must not have come back");
    assert_eq!(
        snapshot(&w.builds_dir()),
        before,
        "the build folder is untouched"
    );
}

/// A second install of `build_id` beside the one of `w`, with nothing in it.
fn second_install(w: &World, build_id: &str, exe: &str) -> Install {
    let exe = w.root.join("Builds").join("Second").join(exe);
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::write(&exe, b"fake exe").unwrap();
    Install {
        id: Install::id_for(&exe),
        build_id: build_id.into(),
        exe,
        label: "Second".into(),
        origin: Origin::Manual,
        mods_dir: None,
        version: None,
    }
}

fn add_cnf_loader(w: &mut World) {
    let z = zip(
        &w.root.join("zips/cnf-loader.zip"),
        &[("avrt.dll", b"loader")],
    );
    w.catalog.mods.push(entry(
        "cnf-loader",
        ModKind::Framework,
        &["{exe}/avrt.dll"],
        &[],
        vec![version("0.3.5", z, &[("avrt.dll", "{exe}/")], &[])],
    ));
}

#[test]
fn a_build_without_a_mod_loader_gets_one_with_its_first_mod() {
    let mut w = World::new("cnf");
    let build = w.build();
    let install = w.install.clone();
    let t = Target {
        install: &install,
        build: &build,
    };
    // A list that does not have the loader yet does not stand in the way.
    let plan = w
        .engine
        .plan_install(t, &w.catalog, "camera", None)
        .unwrap();
    assert_eq!(plan.steps.len(), 1);

    add_cnf_loader(&mut w);
    let plan = w
        .engine
        .plan_install(t, &w.catalog, "open-all-interiors", None)
        .unwrap();
    let keys: Vec<&str> = plan.steps.iter().map(|s| s.key.as_str()).collect();
    assert_eq!(keys, ["cnf-loader", "vise", "open-all-interiors"]);
    assert!(plan.steps[0].dependency);
    w.engine
        .install(t, &w.catalog, "camera", None, &noop)
        .unwrap();
    let exe = w.install.exe_dir();
    assert!(exe.join("avrt.dll").is_file());
    assert!(exe.join("mods/camera.asi").is_file());
    let state = w.engine.state(t).unwrap();
    assert_eq!(state.mods["camera"].requires, ["cnf-loader"]);
    assert!(state.mods["cnf-loader"].requires.is_empty());
    // Without the loader no mod loads, so it does not go on its own.
    assert!(
        w.engine
            .set_enabled(t, "cnf-loader", false, false, &[])
            .is_err()
    );
}

#[test]
fn installs_are_kept_the_same_and_keep_their_own_loader() {
    let mut w = World::new("larpcity");
    add_cnf_loader(&mut w);
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let other = second_install(&w, "cnf", "bin/cnf.exe");
    let cnf = w.catalog.build("cnf").unwrap().clone();
    let t2 = Target {
        install: &other,
        build: &cnf,
    };
    let same = |from: Target, to: Target, leave: &[String]| {
        let from = w.engine.state(from).unwrap();
        w.engine
            .match_to(&from, to, &w.catalog, leave, &noop)
            .unwrap()
    };
    let on = |t: Target| -> Vec<(String, String)> {
        w.engine
            .state(t)
            .unwrap()
            .mods
            .values()
            .filter(|m| m.enabled)
            .map(|m| (m.key.clone(), m.version.clone()))
            .collect()
    };
    let pair = |k: &str, v: &str| (k.to_string(), v.to_string());

    // An older version on purpose, and a mod with a helper.
    w.engine
        .install(t, &w.catalog, "kerosene", Some("0.10.1"), &noop)
        .unwrap();
    w.engine
        .install(t, &w.catalog, "camera", None, &noop)
        .unwrap();
    let r = same(t, t2, &[]);
    assert_eq!(r.changed, ["CAMERA", "KEROSENE"]);
    assert!(r.skipped.is_empty());
    assert_eq!(
        on(t2),
        [
            pair("camera", "1.0.0"),
            pair("cnf-loader", "0.3.5"),
            pair("kerosene", "0.10.1")
        ]
    );
    assert!(w.engine.state(t2).unwrap().pinned.contains("kerosene"));
    assert_eq!(same(t, t2, &[]), Default::default());

    // An update goes along, and so does a mod that is switched off; the files stay there.
    w.engine
        .update(t, &w.catalog, "kerosene", None, &noop)
        .unwrap();
    w.engine.uninstall(t, "camera", false).unwrap();
    let r = same(t, t2, &[]);
    assert_eq!(r.changed, ["CAMERA", "KEROSENE"]);
    let state = w.engine.state(t2).unwrap();
    assert!(!state.mods["camera"].enabled);
    assert_eq!(state.mods["kerosene"].version, "0.10.2");
    assert!(!state.pinned.contains("kerosene"));

    // The other way round: the loader stays where it belongs, and a mod the other one could not get
    // is not switched off here.
    w.engine
        .install(t, &w.catalog, "camera", None, &noop)
        .unwrap();
    let r = same(t2, t, &["camera".to_string()]);
    assert_eq!(r, Default::default());
    assert_eq!(on(t), [pair("camera", "1.0.0"), pair("kerosene", "0.10.2")]);
    let d = aviary_core::same::differences(
        &w.catalog,
        &w.engine.state(t2).unwrap(),
        &w.engine.state(t).unwrap(),
        &[],
    );
    assert_eq!((d.on.len(), d.off), (0, vec!["CAMERA".to_string()]));
}

#[test]
fn a_mod_that_does_not_work_on_the_other_build_is_named_and_left_out() {
    let mut w = World::new("larpcity");
    add_cnf_loader(&mut w);
    for m in w.catalog.mods.iter_mut().filter(|m| m.key == "camera") {
        m.entry.versions[0]
            .builds
            .insert("cnf".into(), BuildStatus::Broken);
    }
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let other = second_install(&w, "cnf", "bin/cnf.exe");
    let cnf = w.catalog.build("cnf").unwrap().clone();
    let t2 = Target {
        install: &other,
        build: &cnf,
    };
    for k in ["camera", "open-all-interiors"] {
        w.engine.install(t, &w.catalog, k, None, &noop).unwrap();
    }
    let from = w.engine.state(t).unwrap();
    let r = w
        .engine
        .match_to(&from, t2, &w.catalog, &[], &noop)
        .unwrap();
    assert_eq!(r.skipped.len(), 1);
    assert_eq!(
        (r.skipped[0].key.as_str(), &r.skipped[0].why),
        ("camera", &aviary_core::same::Why::Broken)
    );
    let there = w.engine.state(t2).unwrap();
    assert!(there.mods["open-all-interiors"].enabled && there.mods["vise"].enabled);
    assert!(!there.mods.contains_key("camera"));

    // While the other game is open nothing changes there, and that is an error of its own.
    w.engine.uninstall(t, "open-all-interiors", false).unwrap();
    let from = w.engine.state(t).unwrap();
    w.probe.0.store(true, Ordering::Relaxed);
    let e = w
        .engine
        .match_to(&from, t2, &w.catalog, &[], &noop)
        .unwrap_err();
    assert_eq!(e.kind(), "game_running");
}

#[test]
fn mods_for_one_build_stay_with_it() {
    let mut w = World::new("cnf");
    add_cnf_loader(&mut w);
    let z = zip(&w.root.join("zips/starter.zip"), &[("starter.dll", b"s")]);
    w.catalog.mods.push(entry(
        "cnf-starter",
        ModKind::Mod,
        &[],
        &["cnf-loader"],
        vec![version("1.0.0", z, &[("starter.dll", "{mods}/")], &[])],
    ));
    let cnf = w.build();
    let t = Target {
        install: &w.install,
        build: &cnf,
    };
    let other = second_install(&w, "larpcity", "bin/larp.exe");
    let larp = w.catalog.build("larpcity").unwrap().clone();
    let t2 = Target {
        install: &other,
        build: &larp,
    };
    use aviary_core::compat::{Fit, Impossible, fit};
    for id in ["cnf-loader", "cnf-starter"] {
        let m = w.catalog.get(id).unwrap();
        assert_eq!(
            fit(&w.catalog, m, &larp),
            Fit::Impossible {
                reason: Impossible::OtherBuild
            }
        );
        assert_eq!(fit(&w.catalog, m, &cnf), Fit::Untested);
    }

    for k in ["cnf-starter", "camera"] {
        w.engine.install(t, &w.catalog, k, None, &noop).unwrap();
    }
    let from = w.engine.state(t).unwrap();
    let r = w
        .engine
        .match_to(&from, t2, &w.catalog, &[], &noop)
        .unwrap();
    assert!(r.skipped.is_empty());
    let there = w.engine.state(t2).unwrap();
    assert_eq!(there.mods.keys().collect::<Vec<_>>(), ["camera"]);

    // The other way around they stay on.
    w.engine.uninstall(t2, "camera", false).unwrap();
    let from = w.engine.state(t2).unwrap();
    w.engine.match_to(&from, t, &w.catalog, &[], &noop).unwrap();
    let here = w.engine.state(t).unwrap();
    assert!(here.mods["cnf-starter"].enabled && here.mods["cnf-loader"].enabled);
    assert!(!here.mods["camera"].enabled);
}

#[test]
fn repair_puts_a_changed_file_back_and_keeps_the_changed_copy() {
    let w = World::new("larpcity");
    let build = w.build();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    w.engine
        .install(t, &w.catalog, "kerosene", None, &noop)
        .unwrap();
    let asi = w.install.exe_dir().join("mods/Kerosene/kerosene.asi");
    let good = fs::read(&asi).unwrap();
    fs::write(&asi, b"something else").unwrap();
    assert_eq!(w.engine.repair(t).unwrap().problems.len(), 1);
    w.engine.fix(t, &w.catalog, "kerosene", &noop).unwrap();
    assert_eq!(fs::read(&asi).unwrap(), good);
    assert!(w.engine.repair(t).unwrap().problems.is_empty());
    let kept = walk(&w.engine.dirs.backups());
    assert!(
        kept.iter()
            .any(|p| fs::read(p).is_ok_and(|b| b == b"something else"))
    );
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.path().is_dir() {
            out.extend(walk(&e.path()));
        } else {
            out.push(e.path());
        }
    }
    out
}

#[test]
fn a_mod_that_updates_itself_is_no_problem() {
    let mut w = World::new("larpcity");
    let build = w.build();
    let install = w.install.clone();
    let t = Target {
        install: &install,
        build: &build,
    };
    for v in ["1.0.0", "1.1.0"] {
        let z = zip(
            &w.root.join(format!("zips/online-{v}.zip")),
            &[("online.dll", v.as_bytes())],
        );
        let ver = version(v, z, &[("online.dll", "{mods}/")], &[]);
        if v == "1.0.0" {
            w.catalog
                .mods
                .push(entry("online", ModKind::Mod, &[], &[], vec![ver]));
        } else {
            let m = w.catalog.mods.iter_mut().find(|m| m.key == "online");
            m.unwrap().entry.versions.push(ver);
        }
    }
    w.engine
        .install(t, &w.catalog, "online", Some("1.0.0"), &noop)
        .unwrap();
    let dll = install.exe_dir().join("mods/online.dll");
    fs::write(&dll, b"its own newer version").unwrap();
    assert_eq!(w.engine.repair(t).unwrap().problems.len(), 1);

    // The list says so later: an installed copy learns it without being placed again.
    for m in w.catalog.mods.iter_mut().filter(|m| m.key == "online") {
        for v in m.entry.versions.iter_mut() {
            v.self_updates = vec!["{mods}/online.dll".into()];
        }
    }
    let r = w.engine.refresh_installed(t, &w.catalog, &noop).unwrap();
    assert!(r.refreshed.is_empty());
    assert_eq!(r.done, ["self_updates:online"]);
    let r = w.engine.refresh_installed(t, &w.catalog, &noop).unwrap();
    assert!(r.done.is_empty());
    assert_eq!(fs::read(&dll).unwrap(), b"its own newer version");
    assert!(w.engine.repair(t).unwrap().problems.is_empty());

    // Repair leaves it, and it can go off and on.
    w.engine.fix(t, &w.catalog, "online", &noop).unwrap();
    for on in [false, true] {
        w.engine.set_enabled(t, "online", on, false, &[]).unwrap();
        assert_eq!(dll.exists(), on);
        assert!(w.engine.repair(t).unwrap().problems.is_empty());
    }
    assert_eq!(fs::read(&dll).unwrap(), b"its own newer version");

    // An update through aVIary replaces it, and removing takes it out.
    let r = w
        .engine
        .install(t, &w.catalog, "online", Some("1.1.0"), &noop)
        .unwrap();
    assert!(r.changed_files.is_empty());
    assert_eq!(fs::read(&dll).unwrap(), b"1.1.0");
    fs::write(&dll, b"newer again").unwrap();
    w.engine.uninstall(t, "online", false).unwrap();
    assert!(!dll.exists());
}
