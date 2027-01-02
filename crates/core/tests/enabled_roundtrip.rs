//! Disable -> health -> enable -> health roundtrip on the active install state.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use aviary_core::catalog::{Catalog, CatalogMod, Trust, default_builds};
use aviary_core::config::{Install, Origin};
use aviary_core::crypto::sha256_file;
use aviary_core::engine::{Engine, ProcessProbe, Target};
use aviary_core::model::*;
use aviary_core::net::{Net, file_url};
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

fn version(v: &str, asset: Asset, install: &[(&str, &str)]) -> ModVersion {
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
        keep_on_update: vec![],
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

fn entry(id: &str, claims: &[&str], versions: Vec<ModVersion>) -> CatalogMod {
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
            kind: ModKind::Mod,
            category: vec![],
            summary: text("test mod"),
            description: Text::new(),
            how_to_use: text("Press F4"),
            images: vec![],
            claims: Claims {
                files: claims.iter().map(|s| s.to_string()).collect(),
                hotkeys: vec![],
            },
            requires: vec![],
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

fn noop(_: u64, _: Option<u64>) {}

struct World {
    _tmp: tempfile::TempDir,
    engine: Engine,
    catalog: Catalog,
    install: Install,
}

impl World {
    fn new() -> World {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let exe = root.join("Builds").join("MyBuild").join("bin/larp.exe");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"fake exe").unwrap();

        let z = root.join("zips");
        fs::create_dir_all(&z).unwrap();
        let cam = zip(&z.join("cam.zip"), &[("camera.asi", b"cam")]);
        let catalog = Catalog {
            builds: default_builds(),
            mods: vec![entry(
                "camera",
                &["{mods}/camera.asi"],
                vec![version("1.0.0", cam, &[("camera.asi", "{mods}/")])],
            )],
            problems: vec![],
            offline: false,
            generated: None,
        };
        let engine = Engine::new(
            DataDirs::new(root.join("data")),
            Arc::new(Net::new().unwrap()),
            Arc::new(FakeProbe(AtomicBool::new(false))),
        );
        let install = Install {
            id: Install::id_for(&exe),
            build_id: "larpcity".into(),
            exe,
            label: "MyBuild".into(),
            origin: Origin::Manual,
            mods_dir: None,
            version: None,
        };
        World {
            _tmp: tmp,
            engine,
            catalog,
            install,
        }
    }
}

#[test]
fn disable_health_enable_health_roundtrip() {
    let w = World::new();
    let build = w.catalog.build(&w.install.build_id).unwrap().clone();
    let t = Target {
        install: &w.install,
        build: &build,
    };
    let key = "camera";
    let mods = t.roots().mods;
    let active = mods.join("camera.asi");
    let off = mods.join("camera.asi.off");

    w.engine.install(t, &w.catalog, key, None, &noop).unwrap();
    assert!(active.is_file());

    // Off: state says disabled, files are renamed to .off and health reports no problem.
    w.engine.set_enabled(t, key, false, false, &[]).unwrap();
    assert!(off.is_file());
    assert!(!active.exists());
    let health = w.engine.health(t).unwrap();
    assert!(!health.state.mods[key].enabled);
    assert!(!health.repair.roots_missing);
    assert!(health.repair.problems.iter().all(|p| p.key != key));

    // On again: state says enabled, files are back and health stays clean.
    w.engine.set_enabled(t, key, true, false, &[]).unwrap();
    assert!(active.is_file());
    assert!(!off.exists());
    let health = w.engine.health(t).unwrap();
    assert!(health.state.mods[key].enabled);
    assert!(!health.repair.roots_missing);
    assert!(health.repair.problems.is_empty());
}
