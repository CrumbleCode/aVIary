//! Kills `aviary-cli` in the middle of an install and checks that `repair` leaves a consistent state
//! (handoff M2). Uses a locally signed index and fake build folders only.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use aviary_core::config::{AppConfig, Install, Origin};
use aviary_core::crypto;
use aviary_core::model::*;
use aviary_core::net::file_url;

const BIN: &str = env!("CARGO_BIN_EXE_aviary-cli");

struct Fixture {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    build: PathBuf,
    public_key: String,
}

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
                crypto::sha256_file(e.path()).unwrap()
            } else {
                "<dir>".into()
            };
            (rel, v)
        })
        .collect()
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_path_buf();
    let build = root.join("Crashy");
    fs::create_dir_all(build.join("bin")).unwrap();
    fs::write(build.join("bin/larp.exe"), b"fake").unwrap();
    fs::write(build.join("bin/xinput1_4.dll"), b"foreign loader").unwrap();

    let zp = root.join("mod.zip");
    {
        let mut z = zip::ZipWriter::new(fs::File::create(&zp).unwrap());
        for (n, d) in [
            ("bin/xinput1_4.dll", &b"our loader"[..]),
            ("mods/Big/a.asi", b"a"),
            ("mods/Big/b.asi", b"b"),
            ("mods/Big/c.json", b"{}"),
        ] {
            z.start_file(n, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(d).unwrap();
        }
        z.finish().unwrap();
    }
    let entry = ModEntry {
        schema: 1,
        id: "big".into(),
        name: "Big".into(),
        author: "t".into(),
        homepage: "https://github.com/t/big".into(),
        license: "MIT".into(),
        kind: ModKind::Mod,
        category: vec![],
        summary: BTreeMap::from([("en".into(), "big".into())]),
        description: Text::new(),
        how_to_use: Text::new(),
        images: vec![],
        claims: Claims {
            files: vec!["{exe}/xinput1_4.dll".into()],
            hotkeys: vec![],
        },
        requires: vec![],
        conflicts: vec![],
        extensions: vec![],
        replaces: vec![],
        versions: vec![ModVersion {
            version: "1.0.0".into(),
            released: String::new(),
            asset: Asset {
                url: file_url(&zp),
                sha256: crypto::sha256_file(&zp).unwrap(),
                size: fs::metadata(&zp).unwrap().len(),
            },
            fallback_assets: vec![],
            builds: BTreeMap::new(),
            install: vec![
                InstallRule {
                    from: "bin/xinput1_4.dll".into(),
                    to: "{exe}/xinput1_4.dll".into(),
                    program: false,
                    web: false,
                },
                InstallRule {
                    from: "mods/**".into(),
                    to: "{mods}/".into(),
                    program: false,
                    web: false,
                },
            ],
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
        }],
        downloads: None,
        repo_created: None,
        stars: None,
        forks: None,
        external_stats: None,
    };
    let index = Index {
        schema: 1,
        generated: "2026-12-12T00:00:00Z".into(),
        builds: aviary_core::catalog::default_builds(),
        mods: vec![entry],
    };
    let (sk, pk) = crypto::generate_keypair();
    aviary_core::catalog::write_signed_index(&index, &sk, &root.join("dist")).unwrap();

    let home = root.join("home");
    let exe = build.join("bin/larp.exe");
    let mut cfg = AppConfig {
        official_index_url: Some(file_url(&root.join("dist/index.json"))),
        ..Default::default()
    };
    cfg.upsert_install(Install {
        id: Install::id_for(&exe),
        build_id: "larpcity".into(),
        exe,
        label: "Crashy".into(),
        origin: Origin::Manual,
        mods_dir: None,
        version: None,
    });
    cfg.save(&home.join("config.json")).unwrap();
    Fixture {
        _tmp: tmp,
        home,
        build,
        public_key: pk,
    }
}

fn cli(f: &Fixture, args: &[&str], failpoint: Option<&str>) -> (i32, String) {
    let mut c = Command::new(BIN);
    c.args(args)
        .env("AVIARY_HOME", &f.home)
        .env("AVIARY_OFFICIAL_KEY", &f.public_key)
        .env_remove("AVIARY_FAILPOINT");
    if let Some(n) = failpoint {
        c.env("AVIARY_FAILPOINT", n);
    }
    let out = c.output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    )
}

#[test]
fn killed_mid_deploy_rolls_back_cleanly() {
    let f = fixture();
    let before = snapshot(&f.build);
    // The first steps make backup folders and move the foreign dll aside; step 9 is mid-copy.
    let (code, out) = cli(&f, &["install", "big"], Some("9"));
    assert_eq!(code, 99, "{out}");
    assert_ne!(
        snapshot(&f.build),
        before,
        "the crash should leave a half-done install behind"
    );

    let (code, out) = cli(&f, &["repair"], None);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("RolledBack"), "{out}");
    assert_eq!(snapshot(&f.build), before);
    let (_, out) = cli(&f, &["installed"], None);
    assert!(!out.contains("big"), "{out}");

    // After the repair a normal install works.
    let (code, out) = cli(&f, &["install", "big"], None);
    assert_eq!(code, 0, "{out}");
    assert_eq!(
        fs::read(f.build.join("bin/xinput1_4.dll")).unwrap(),
        b"our loader"
    );
}

#[test]
fn killed_while_committing_is_finished_by_repair() {
    let f = fixture();
    let (code, out) = cli(&f, &["install", "big"], Some("10000"));
    assert_eq!(code, 99, "{out}");
    let (code, out) = cli(&f, &["repair"], None);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("Finished"), "{out}");
    let (_, out) = cli(&f, &["installed"], None);
    assert!(out.contains("on  big"), "{out}");
    assert!(f.build.join("bin/mods/Big/c.json").is_file());

    // And uninstall puts the foreign loader back.
    let (code, out) = cli(&f, &["uninstall", "big"], None);
    assert_eq!(code, 0, "{out}");
    assert_eq!(
        fs::read(f.build.join("bin/xinput1_4.dll")).unwrap(),
        b"foreign loader"
    );
}

#[test]
fn wrong_signature_is_refused() {
    let f = fixture();
    let idx = f._tmp.path().join("dist/index.json");
    let mut bytes = fs::read(&idx).unwrap();
    let pos = bytes.iter().position(|b| *b == b'B').unwrap();
    bytes[pos] = b'X';
    fs::write(&idx, bytes).unwrap();
    let (code, out) = cli(&f, &["install", "big"], None);
    assert_ne!(code, 0);
    let (_, out2) = cli(&f, &["list"], None);
    assert!(out2.contains("bad_signature"), "{out}\n{out2}");
}
