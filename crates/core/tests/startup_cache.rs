//! Tests for the startup hash cache: save skipping when nothing changed, lazy pruning of missing
//! entries, and warming the cache when toggling a mod renames its files.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use aviary_core::catalog::default_builds;
use aviary_core::config::{Install, Origin};
use aviary_core::crypto::{load_hash_memory, save_hash_memory, sha256_file, sha256_file_seen};
use aviary_core::engine::{Engine, ProblemKind, ProcessProbe, Target};
use aviary_core::model::ModKind;
use aviary_core::net::Net;
use aviary_core::paths::{DataDirs, RootToken, TokenPath};
use aviary_core::state::{FileRecord, InstallState, InstalledMod, off_path};
use serde_json::Value;

struct NoGame;

impl ProcessProbe for NoGame {
    fn running(&self, _: &[String]) -> Vec<String> {
        vec![]
    }
}

/// A lowercase temp folder: the hash cache keys paths lowercased, so keeping the paths lowercase
/// makes the keys match the paths written on disk even on a case-sensitive filesystem.
struct TestDir(PathBuf);

impl TestDir {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("aviary-cache-test-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cache_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn cached_sha<'a>(json: &'a Value, key: &str) -> Option<&'a str> {
    json.get(key)
        .and_then(|v| v.get(2))
        .and_then(|v| v.as_str())
}

fn check_hash_memory_save() {
    let tmp = TestDir::new("hash");
    let cache = tmp.0.join("cache").join("file-hashes.json");

    // Nothing has been hashed in this process: save writes nothing, not even an absent file.
    save_hash_memory(&cache);
    assert!(!cache.exists(), "a clean start writes nothing");

    // A cache file that exists already is not rewritten when nothing has changed.
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    fs::write(&cache, b"{}").unwrap();
    let before = fs::metadata(&cache).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(30));
    save_hash_memory(&cache);
    assert_eq!(fs::metadata(&cache).unwrap().modified().unwrap(), before);
    assert_eq!(fs::read_to_string(&cache).unwrap(), "{}");

    // The first hash insert marks the cache dirty and the next save writes it.
    let f1 = tmp.0.join("one.dll");
    fs::write(&f1, b"first").unwrap();
    let sha1 = sha256_file_seen(&f1).unwrap();
    save_hash_memory(&cache);
    let key1 = f1.to_string_lossy().to_lowercase();
    let json = cache_json(&cache);
    assert_eq!(cached_sha(&json, &key1), Some(sha1.as_str()));

    // A save with nothing new does not rewrite the file; a changed file does.
    let before = fs::metadata(&cache).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(30));
    save_hash_memory(&cache);
    assert_eq!(fs::metadata(&cache).unwrap().modified().unwrap(), before);
    std::thread::sleep(Duration::from_millis(30));
    fs::write(&f1, b"second").unwrap();
    let sha2 = sha256_file_seen(&f1).unwrap();
    assert_ne!(sha1, sha2);
    save_hash_memory(&cache);
    assert!(
        fs::metadata(&cache).unwrap().modified().unwrap() > before,
        "a changed hash rewrites the cache"
    );
    let json = cache_json(&cache);
    assert_eq!(cached_sha(&json, &key1), Some(sha2.as_str()));

    // Saving does not stat cached entries: a removed file stays in the cache even when another
    // entry makes a save write.
    let f2 = tmp.0.join("two.dll");
    fs::write(&f2, b"keep").unwrap();
    sha256_file_seen(&f2).unwrap();
    save_hash_memory(&cache);
    let key2 = f2.to_string_lossy().to_lowercase();
    let json = cache_json(&cache);
    assert_eq!(cached_sha(&json, &key2).map(str::len), Some(64));

    fs::remove_file(&f2).unwrap();
    let f3 = tmp.0.join("three.dll");
    fs::write(&f3, b"new").unwrap();
    sha256_file_seen(&f3).unwrap();
    save_hash_memory(&cache);
    let key3 = f3.to_string_lossy().to_lowercase();
    let json = cache_json(&cache);
    assert!(
        cached_sha(&json, &key2).is_some(),
        "save does not prune entries for missing files"
    );
    assert_eq!(cached_sha(&json, &key3).map(str::len), Some(64));

    // Checking the missing path removes its entry lazily and marks the cache dirty; the next save
    // prunes it.
    assert!(sha256_file_seen(&f2).is_err());
    let before = fs::metadata(&cache).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(30));
    save_hash_memory(&cache);
    assert!(
        fs::metadata(&cache).unwrap().modified().unwrap() > before,
        "a lazy prune rewrites the cache"
    );
    let json = cache_json(&cache);
    assert!(cached_sha(&json, &key2).is_none());
    assert_eq!(cached_sha(&json, &key3).map(str::len), Some(64));

    // An unreadable cache file while hashes are already in memory is marked for a fresh write.
    let before = fs::metadata(&cache).unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(30));
    load_hash_memory(&tmp.0.join("missing-cache.json"));
    save_hash_memory(&cache);
    assert!(fs::metadata(&cache).unwrap().modified().unwrap() > before);
}

fn check_toggle_seeding() {
    let tmp = TestDir::new("toggle");
    let build_dir = tmp.0.join("builds").join("mybuild");
    fs::create_dir_all(&build_dir).unwrap();
    let exe = build_dir.join("larp.exe");
    fs::write(&exe, b"fake exe").unwrap();
    let build = default_builds()
        .into_iter()
        .find(|b| b.id == "larpcity")
        .unwrap();
    let install = Install {
        id: Install::id_for(&exe),
        build_id: "larpcity".into(),
        exe,
        label: "Toggle test".into(),
        origin: Origin::Manual,
        mods_dir: None,
        version: None,
    };
    let dirs = DataDirs::new(tmp.0.join("home"));
    let roots = install.roots(&build);
    let rel = "toggle-mod/f.dll";
    // Resolve through the TokenPath like the engine does. On Windows that path uses `\` separators,
    // while `roots.mods.join("toggle-mod/f.dll")` would keep the `/` and give a different lowercased
    // cache key than the engine writes.
    let file = TokenPath {
        root: RootToken::Mods,
        rel: rel.into(),
    };
    let path = file.resolve(&roots);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let content = b"verified content";
    fs::write(&path, content).unwrap();
    let sha = sha256_file(&path).unwrap();

    let mut state = InstallState::new(&install.id);
    state.mods.insert(
        "toggle-mod".into(),
        InstalledMod {
            key: "toggle-mod".into(),
            id: "toggle-mod".into(),
            name: "Toggle mod".into(),
            source: "test".into(),
            version: "1.0.0".into(),
            enabled: true,
            kind: ModKind::Mod,
            files: vec![FileRecord {
                path: file,
                from: rel.into(),
                sha256: sha,
                size: content.len() as u64,
            }],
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
        },
    );
    state.save(&dirs).unwrap();
    let engine = Engine::new(dirs, Arc::new(Net::new().unwrap()), Arc::new(NoGame));
    let t = Target {
        install: &install,
        build: &build,
    };

    let h = engine.health(t).unwrap();
    assert!(h.repair.problems.is_empty());

    // Disabling renames the file to `.off` and seeds the cache for the new path. Corrupt the
    // content without changing length or mtime: if the cache were not seeded, health would hash
    // it again and report it as changed.
    engine
        .set_enabled(t, "toggle-mod", false, false, &[])
        .unwrap();
    let off = off_path(&path);
    assert!(off.is_file());
    let off_mtime = fs::metadata(&off).unwrap().modified().unwrap();
    fs::write(&off, vec![b'x'; content.len()]).unwrap();
    OpenOptions::new()
        .write(true)
        .open(&off)
        .unwrap()
        .set_modified(off_mtime)
        .unwrap();
    let h = engine.health(t).unwrap();
    assert!(
        h.repair.problems.is_empty(),
        "the cache seeded by disable must cover the .off copy"
    );

    // Put the content back, enable again, and repeat for the active path.
    fs::write(&off, content).unwrap();
    engine
        .set_enabled(t, "toggle-mod", true, false, &[])
        .unwrap();
    assert!(path.is_file());
    let on_mtime = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, vec![b'y'; content.len()]).unwrap();
    OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(on_mtime)
        .unwrap();
    let h = engine.health(t).unwrap();
    assert!(
        h.repair.problems.is_empty(),
        "the cache seeded by enable must cover the active copy"
    );

    // Deleting the installed file makes health report it missing and drop its cache entry, which
    // the same health call persists.
    let cache = engine.dirs.cache().join("file-hashes.json");
    let key = path.to_string_lossy().to_lowercase();
    let json = cache_json(&cache);
    assert!(
        cached_sha(&json, &key).is_some(),
        "the cache holds the enabled file"
    );
    fs::remove_file(&path).unwrap();
    let h = engine.health(t).unwrap();
    assert!(
        h.repair
            .problems
            .iter()
            .any(|p| p.kind == ProblemKind::Missing && p.path == format!("{{mods}}/{rel}")),
        "the deleted file is reported missing"
    );
    let json = cache_json(&cache);
    assert!(
        cached_sha(&json, &key).is_none(),
        "health drops the missing file's cache entry and saves it"
    );
}

/// Keeps both checks in one test on purpose: the hash cache and its dirty flag are process-global,
/// so a sibling test running in parallel in this binary would disturb the first-save and
/// unchanged-save assertions. Do not split this into parallel tests.
#[test]
fn hash_cache_save_and_toggle_seeding() {
    check_hash_memory_save();
    check_toggle_seeding();
}
