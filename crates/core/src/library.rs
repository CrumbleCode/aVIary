//! The local library: verified, extracted copies of mod versions in `library\<key>\<version>\`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::archive::{self, Entry, MAX_ARCHIVE_BYTES, remove_tree};
use crate::catalog::Catalog;
use crate::crypto::sha256_file;
use crate::error::{Error, IoContext, Result};
use crate::model::Asset;
use crate::net::{Cancel, Http, Progress};
use crate::paths::DataDirs;

/// What is stored next to an extracted version.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Meta {
    pub key: String,
    pub version: String,
    pub asset_sha256: String,
    pub entries: Vec<Entry>,
    /// SHA-256 of every extracted file, by zip path.
    pub file_hashes: BTreeMap<String, String>,
    pub stored_at: String,
}

pub struct Item {
    pub dir: PathBuf,
    pub meta: Meta,
}

impl Item {
    /// Where the files go when nobody wrote rules for them, and the helpers the mod needs.
    pub fn placing(&self) -> crate::guess::Placing {
        crate::guess::guess_files(&self.meta.entries, &|p| fs::read(self.file(p)).ok())
    }

    pub fn file(&self, zip_path: &str) -> PathBuf {
        let mut p = self.dir.join("files");
        for seg in zip_path.split('/') {
            p.push(seg);
        }
        p
    }
}

fn safe(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_.+".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}

pub fn version_dir(dirs: &DataDirs, key: &str, version: &str) -> PathBuf {
    dirs.library().join(safe(key)).join(safe(version))
}

/// Returns the library copy if it is complete.
pub fn get(dirs: &DataDirs, key: &str, version: &str) -> Option<Item> {
    let dir = version_dir(dirs, key, version);
    let meta: Meta = serde_json::from_slice(&fs::read(dir.join("meta.json")).ok()?).ok()?;
    dir.join("files").is_dir().then_some(Item { dir, meta })
}

/// The lock that keeps two downloads of the same version apart: hold it around [`ensure`] when
/// another thread may be fetching too.
pub fn version_lock(key: &str, version: &str) -> Arc<Mutex<()>> {
    static LOCKS: Mutex<BTreeMap<String, Arc<Mutex<()>>>> = Mutex::new(BTreeMap::new());
    LOCKS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .entry(format!("{}-{}", safe(key), safe(version)))
        .or_default()
        .clone()
}

/// Makes sure a version is in the library: download, check the SHA-256 and size *before* opening the zip,
/// extract safely, mark read-only. An empty `asset.sha256` (a GitHub repo without digests) is accepted and
/// the computed hash is recorded.
pub fn ensure(
    http: &dyn Http,
    dirs: &DataDirs,
    key: &str,
    version: &str,
    asset: &Asset,
    progress: Progress,
    cancel: &Cancel,
) -> Result<Item> {
    if let Some(item) = get(dirs, key, version)
        && (asset.sha256.is_empty() || item.meta.asset_sha256 == asset.sha256)
    {
        return Ok(item);
    }
    let part = dirs
        .downloads()
        .join(format!("{}-{}.part", safe(key), safe(version)));
    let max = if asset.size > 0 {
        asset.size
    } else {
        MAX_ARCHIVE_BYTES
    };
    // Without a hash nothing would notice that a kept part belongs to another file.
    if asset.sha256.is_empty() {
        let _ = fs::remove_file(&part);
    }
    // A part left behind by a download that broke is continued by `Http::download`, not thrown
    // away. Only when it does not turn out to be this file — bytes from something else, junk —
    // is it deleted and fetched once more from the first byte.
    let mut tried_fresh = false;
    let actual = loop {
        let resumed = fs::metadata(&part).map(|m| m.len() > 0).unwrap_or(false);
        match download_with_fallback(http, &asset.url, &part, max, progress, cancel) {
            Ok(()) => {}
            // More bytes than the file that was checked has: its maker put another one behind the
            // same link. That is a changed download, not an unsafe one.
            Err(Error::TooLarge { actual, .. }) if asset.size > 0 => {
                let _ = fs::remove_file(&part);
                if resumed && !tried_fresh {
                    tried_fresh = true;
                    continue;
                }
                return Err(Error::SizeMismatch {
                    expected: asset.size,
                    actual,
                });
            }
            Err(e) => return Err(e),
        }
        let actual_size = fs::metadata(&part)
            .ctx(|| part.display().to_string())?
            .len();
        if asset.size > 0 && actual_size != asset.size {
            let _ = fs::remove_file(&part);
            if resumed && !tried_fresh {
                tried_fresh = true;
                continue;
            }
            return Err(Error::SizeMismatch {
                expected: asset.size,
                actual: actual_size,
            });
        }
        let actual = sha256_file(&part)?;
        if !asset.sha256.is_empty() && actual != asset.sha256 {
            let _ = fs::remove_file(&part);
            if resumed && !tried_fresh {
                tried_fresh = true;
                continue;
            }
            return Err(Error::HashMismatch {
                expected: asset.sha256.clone(),
                actual,
            });
        }
        break actual;
    };

    let dir = version_dir(dirs, key, version);
    remove_tree(&dir)?;
    let tmp = dir.with_extension("extracting");
    remove_tree(&tmp)?;
    let entries = match archive::extract_any(&part, &tmp.join("files"), &asset.url) {
        Ok(e) => e,
        Err(e) => {
            let _ = remove_tree(&tmp);
            let _ = fs::remove_file(&part);
            return Err(e);
        }
    };
    let mut file_hashes = BTreeMap::new();
    for e in &entries {
        let mut p = tmp.join("files");
        for seg in e.path.split('/') {
            p.push(seg);
        }
        file_hashes.insert(e.path.clone(), sha256_file(&p)?);
    }
    let meta = Meta {
        key: key.into(),
        version: version.into(),
        asset_sha256: actual,
        entries,
        file_hashes,
        stored_at: chrono::Utc::now().to_rfc3339(),
    };
    fs::write(
        tmp.join("meta.json"),
        serde_json::to_vec_pretty(&meta).ctx(|| "meta".into())?,
    )
    .ctx(|| "writing meta".into())?;
    archive::make_read_only(&tmp.join("files"))?;
    fs::rename(&tmp, &dir).ctx(|| format!("storing {}", dir.display()))?;
    let _ = fs::remove_file(&part);
    Ok(Item { dir, meta })
}

/// Downloads a release asset; when the direct link fails (some networks block GitHub's download host), asks
/// the GitHub API for the same asset.
fn download_with_fallback(
    http: &dyn Http,
    url: &str,
    dest: &Path,
    max: u64,
    progress: Progress,
    cancel: &Cancel,
) -> Result<()> {
    match http.download_cancellable(url, &[], dest, max, progress, cancel) {
        Ok(()) => Ok(()),
        Err(Error::Network(first)) => {
            let Some(api) = github_api_asset_url(http, url) else {
                return Err(Error::Network(first));
            };
            tracing::warn!("direct download failed ({first}); trying the GitHub API");
            http.download_cancellable(
                &api,
                &[("Accept", "application/octet-stream")],
                dest,
                max,
                progress,
                cancel,
            )
        }
        Err(e) => Err(e),
    }
}

/// `https://github.com/o/r/releases/download/<tag>/<name>` → `https://api.github.com/repos/o/r/releases/assets/<id>`.
fn github_api_asset_url(http: &dyn Http, url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://github.com/")?;
    let parts: Vec<&str> = rest.splitn(6, '/').collect();
    if parts.len() != 6 || parts[2] != "releases" || parts[3] != "download" {
        return None;
    }
    let (owner, repo, tag, name) = (parts[0], parts[1], parts[4], parts[5]);
    let api = format!("https://api.github.com/repos/{owner}/{repo}/releases/tags/{tag}");
    let crate::net::Fetched::Body { bytes, .. } = http
        .get(&api, &[("Accept", "application/vnd.github+json")], None)
        .ok()?
    else {
        return None;
    };
    let rel: crate::catalog::GhRelease = serde_json::from_slice(&bytes).ok()?;
    let asset = rel.assets.iter().find(|a| a.name == name)?;
    Some(format!(
        "https://api.github.com/repos/{owner}/{repo}/releases/assets/{}",
        asset.id
    ))
}

/// Keeps the newest `keep` versions of a mod (plus `in_use`) and removes the rest.
pub fn prune(dirs: &DataDirs, key: &str, in_use: &[&str], keep: usize) -> Result<()> {
    let base = dirs.library().join(safe(key));
    let Ok(rd) = fs::read_dir(&base) else {
        return Ok(());
    };
    let mut versions: Vec<(std::time::SystemTime, PathBuf, String)> = rd
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| {
            let t = e
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            (t, e.path(), e.file_name().to_string_lossy().to_string())
        })
        .collect();
    versions.sort_by_key(|v| std::cmp::Reverse(v.0));
    let in_use: Vec<String> = in_use.iter().map(|v| safe(v)).collect();
    for (i, (_, path, name)) in versions.iter().enumerate() {
        if i >= keep && !in_use.contains(name) {
            remove_tree(path)?;
        }
    }
    Ok(())
}

/// Removes a mod's library copies entirely, except versions still in use.
pub fn remove(dirs: &DataDirs, key: &str, in_use: &[&str]) -> Result<()> {
    prune(dirs, key, in_use, 0)?;
    let base = dirs.library().join(safe(key));
    let _ = fs::remove_dir(&base);
    Ok(())
}

/// Clears abandoned work files: `*.extracting` folders left by an interrupted extraction, and
/// `.part` downloads whose `key`/`version` is no longer in the catalog. Runs once at start-up, when
/// nothing can be extracting and no job is running; failures are best-effort so this never blocks a
/// start. Only work files are touched — no library versions, backups or state.
pub fn cleanup_leftovers(dirs: &DataDirs, catalog: &Catalog) -> Result<()> {
    // Folders a crashed extraction left behind. Nothing extracts now, so every `*.extracting` is junk.
    let mut extracting = Vec::new();
    // They sit at `<key>/<version>.extracting`: no need to walk through every mod's files.
    for e in walkdir::WalkDir::new(dirs.library())
        .max_depth(2)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if e.file_type().is_dir() && e.file_name().to_string_lossy().ends_with(".extracting") {
            extracting.push(e.path().to_path_buf());
        }
    }
    for dir in extracting {
        let _ = remove_tree(&dir);
    }

    // An empty catalog means the list could not be loaded (offline, no saved copy): then nothing
    // is known about which versions still exist, so no `.part` is judged stale.
    if catalog.mods.is_empty() {
        return Ok(());
    }

    // The `.part` files the catalog still knows, so a resume across a restart keeps working. Any
    // other `.part` is a download whose version vanished (mod removed, version dropped, key renamed).
    let mut expected = std::collections::HashSet::new();
    for m in &catalog.mods {
        for v in &m.entry.versions {
            expected.insert(format!("{}-{}.part", safe(&m.key), safe(&v.version)));
        }
    }

    let Ok(rd) = fs::read_dir(dirs.downloads()) else {
        return Ok(());
    };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with(".part") && !expected.contains(&name) {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(())
}

/// Total size of the library in bytes.
pub fn size(dirs: &DataDirs) -> u64 {
    walkdir::WalkDir::new(dirs.library())
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{Catalog, CatalogMod, Trust};
    use crate::model::{Claims, ModEntry, ModKind, ModVersion, Text};
    use crate::net::Fetched;
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn mod_version(version: &str) -> ModVersion {
        ModVersion {
            version: version.into(),
            released: String::new(),
            asset: Asset {
                url: String::new(),
                sha256: String::new(),
                size: 0,
            },
            fallback_assets: vec![],
            builds: std::collections::BTreeMap::new(),
            install: vec![],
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

    fn catalog_mod(key: &str, versions: &[&str]) -> CatalogMod {
        CatalogMod {
            fit: Default::default(),
            key: key.into(),
            source_id: "official".into(),
            source_name: "aVIary".into(),
            trust: Trust::Checked,
            entry: ModEntry {
                schema: 1,
                id: key.into(),
                name: key.to_uppercase(),
                author: "test".into(),
                homepage: format!("https://github.com/test/{key}"),
                license: "MIT".into(),
                kind: ModKind::Mod,
                category: vec![],
                summary: Text::new(),
                description: Text::new(),
                how_to_use: Text::new(),
                images: vec![],
                claims: Claims::default(),
                requires: vec![],
                conflicts: vec![],
                extensions: vec![],
                replaces: vec![],
                versions: versions.iter().map(|v| mod_version(v)).collect(),
                downloads: None,
                repo_created: None,
                stars: None,
                forks: None,
                external_stats: None,
            },
        }
    }

    fn catalog_with(mods: Vec<CatalogMod>) -> Catalog {
        Catalog {
            builds: vec![],
            mods,
            problems: vec![],
            offline: false,
            generated: None,
        }
    }

    #[test]
    fn cleanup_removes_extracting_folders_but_keeps_normal_versions() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = DataDirs::new(dir.path());
        let lib = dirs.library();
        fs::create_dir_all(lib.join("demo").join("1.0").join("files")).unwrap();
        fs::create_dir_all(lib.join("demo").join("2.0.extracting").join("files")).unwrap();
        let catalog = catalog_with(vec![catalog_mod("demo", &["1.0", "2.0"])]);
        cleanup_leftovers(&dirs, &catalog).unwrap();
        assert!(
            lib.join("demo").join("1.0").is_dir(),
            "a normal version went away"
        );
        assert!(
            !lib.join("demo").join("2.0.extracting").exists(),
            "the leftover stayed"
        );
    }

    #[test]
    fn cleanup_removes_orphan_parts_but_keeps_known_parts_and_other_files() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = DataDirs::new(dir.path());
        let down = dirs.downloads();
        fs::create_dir_all(&down).unwrap();
        fs::write(down.join("demo-1.0.part"), b"x").unwrap();
        fs::write(down.join("demo-99.0.part"), b"x").unwrap();
        fs::write(down.join("ghost-1.0.part"), b"x").unwrap();
        fs::write(down.join("uv-1.2.zip"), b"x").unwrap();
        let catalog = catalog_with(vec![catalog_mod("demo", &["1.0"])]);
        cleanup_leftovers(&dirs, &catalog).unwrap();
        assert!(
            down.join("demo-1.0.part").is_file(),
            "a part the catalog still lists went away"
        );
        assert!(
            !down.join("demo-99.0.part").exists(),
            "an unknown version's part stayed"
        );
        assert!(
            !down.join("ghost-1.0.part").exists(),
            "an unknown mod's part stayed"
        );
        assert!(
            down.join("uv-1.2.zip").is_file(),
            "an unrelated download went away"
        );
    }

    #[test]
    fn cleanup_keeps_parts_when_the_catalog_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = DataDirs::new(dir.path());
        let down = dirs.downloads();
        fs::create_dir_all(&down).unwrap();
        fs::write(down.join("demo-1.0.part"), b"x").unwrap();
        fs::create_dir_all(dirs.library().join("demo").join("1.0.extracting")).unwrap();
        // A list that failed to load leaves an empty catalog; the `.part` must not be thrown away.
        cleanup_leftovers(&dirs, &catalog_with(vec![])).unwrap();
        assert!(
            down.join("demo-1.0.part").is_file(),
            "an unloaded catalog removed a part"
        );
        assert!(!dirs.library().join("demo").join("1.0.extracting").exists());
    }

    fn zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cur = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut cur);
            for (n, d) in files {
                z.start_file(*n, zip::write::SimpleFileOptions::default())
                    .unwrap();
                z.write_all(d).unwrap();
            }
            z.finish().unwrap();
        }
        cur.into_inner()
    }

    fn asset(url: &str, bytes: &[u8]) -> Asset {
        Asset {
            url: url.into(),
            sha256: crate::crypto::sha256_bytes(bytes),
            size: bytes.len() as u64,
        }
    }

    /// Writes into `dest` the way the real download does: on from what is already there. The
    /// first call stops half way; the next one brings the rest.
    struct CutOff {
        body: Vec<u8>,
        calls: AtomicUsize,
    }

    impl Http for CutOff {
        fn get(&self, _: &str, _: &[(&str, &str)], _: Option<&str>) -> Result<Fetched> {
            unreachable!()
        }
        fn download(
            &self,
            _: &str,
            _: &[(&str, &str)],
            dest: &Path,
            _: u64,
            progress: Progress,
        ) -> Result<()> {
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| Error::Network(e.to_string()))?;
            }
            let have = fs::metadata(dest).map(|m| m.len() as usize).unwrap_or(0);
            let first = self.calls.fetch_add(1, Ordering::SeqCst) == 0;
            let stop = if first {
                self.body.len() / 2
            } else {
                self.body.len()
            };
            let mut f = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dest)
                .map_err(|e| Error::Network(e.to_string()))?;
            f.write_all(&self.body[have.min(stop)..stop])
                .map_err(|e| Error::Network(e.to_string()))?;
            progress(stop as u64, Some(self.body.len() as u64));
            if stop < self.body.len() {
                return Err(Error::Network("the connection dropped".into()));
            }
            Ok(())
        }
    }

    /// Always adds the missing tail to whatever is in `dest`, even when the bytes there are junk.
    struct ResumeBlind {
        body: Vec<u8>,
        calls: AtomicUsize,
    }

    impl Http for ResumeBlind {
        fn get(&self, _: &str, _: &[(&str, &str)], _: Option<&str>) -> Result<Fetched> {
            unreachable!()
        }
        fn download(
            &self,
            _: &str,
            _: &[(&str, &str)],
            dest: &Path,
            _: u64,
            progress: Progress,
        ) -> Result<()> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| Error::Network(e.to_string()))?;
            }
            let have = fs::metadata(dest).map(|m| m.len() as usize).unwrap_or(0);
            let mut f = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dest)
                .map_err(|e| Error::Network(e.to_string()))?;
            let tail = &self.body[have.min(self.body.len())..];
            f.write_all(tail)
                .map_err(|e| Error::Network(e.to_string()))?;
            progress(self.body.len() as u64, Some(self.body.len() as u64));
            Ok(())
        }
    }

    fn noop(_: u64, _: Option<u64>) {}

    #[test]
    fn a_download_that_breaks_keeps_its_part_and_carries_on_next_time() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = DataDirs::new(dir.path());
        let zip = zip_bytes(&[("a.asi", b"hello world")]);
        let asset = asset("https://example.test/a.zip", &zip);
        let http = CutOff {
            body: zip.clone(),
            calls: AtomicUsize::new(0),
        };
        let err = match ensure(&http, &dirs, "demo", "1.0", &asset, &noop, &Cancel::new()) {
            Ok(_) => panic!("a cut-off download must fail"),
            Err(e) => e,
        };
        assert!(matches!(err, Error::Network(_)), "{err}");
        let part = dirs.downloads().join("demo-1.0.part");
        assert_eq!(
            fs::metadata(&part).unwrap().len() as usize,
            zip.len() / 2,
            "the part of the first try was thrown away"
        );

        let item = ensure(&http, &dirs, "demo", "1.0", &asset, &noop, &Cancel::new()).unwrap();
        assert!(item.file("a.asi").is_file());
        assert_eq!(http.calls.load(Ordering::SeqCst), 2);
        assert!(!part.exists());
    }

    #[test]
    fn a_part_that_is_not_the_file_is_fetched_again_from_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = DataDirs::new(dir.path());
        let zip = zip_bytes(&[("a.asi", b"hello world")]);
        let asset = asset("https://example.test/a.zip", &zip);
        let part = dirs.downloads().join("demo-1.0.part");
        fs::create_dir_all(part.parent().unwrap()).unwrap();
        fs::write(&part, [0u8; 10]).unwrap();
        let http = ResumeBlind {
            body: zip.clone(),
            calls: AtomicUsize::new(0),
        };
        let item = ensure(&http, &dirs, "demo", "1.0", &asset, &noop, &Cancel::new()).unwrap();
        assert!(item.file("a.asi").is_file());
        assert_eq!(
            http.calls.load(Ordering::SeqCst),
            2,
            "one fresh try after the mismatch"
        );
    }

    #[test]
    fn a_file_its_maker_replaced_is_changed_not_unsafe() {
        let dir = tempfile::tempdir().unwrap();
        let dirs = DataDirs::new(dir.path());
        let checked = asset(
            "https://example.test/a.zip",
            &zip_bytes(&[("a.asi", b"old")]),
        );
        // The same link now gives a larger file.
        let now = dir.path().join("new.zip");
        fs::write(&now, zip_bytes(&[("a.asi", &[7u8; 4000]), ("b.asi", b"x")])).unwrap();
        let asset = Asset {
            url: crate::net::file_url(&now),
            ..checked
        };
        let http = crate::net::Net::new().unwrap();
        let err = match ensure(&http, &dirs, "demo", "1.0", &asset, &noop, &Cancel::new()) {
            Ok(_) => panic!("another file than the checked one must not go in"),
            Err(e) => e,
        };
        assert!(matches!(err, Error::SizeMismatch { .. }), "{err}");
        assert_eq!(err.kind(), "download_changed");
        assert!(!dirs.downloads().join("demo-1.0.part").exists());
    }
}
