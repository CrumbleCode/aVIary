//! Mods the player added: files from their own computer (`own-mods.json` and `own/` in aVIary's data
//! folder) and mods followed from GitHub (those are sources in the config). Nobody at aVIary checked
//! them, so they are never offered as if they were.
//!
//! A file is copied, so that the mod can be switched, repaired and put back after the original is gone.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::archive::{self, Entry};
use crate::catalog::{Catalog, CatalogMod, Trust};
use crate::config::write_json_atomic;
use crate::crypto::sha256_file;
use crate::error::{Error, IoContext, Result};
use crate::guess::{Place, Placing, guess_files, place_files};
use crate::model::{Asset, ModEntry, ModKind, ModVersion, Requirement};
use crate::net::file_url;
use crate::paths::DataDirs;
use crate::rules;

/// Source id of files from the player's computer.
pub const LOCAL_ID: &str = "local";

/// Versions of one file mod that are kept.
const KEEP: usize = 5;

/// Whether a source is one mod the player added, as opposed to a list of mods.
pub fn is_own(source_id: &str) -> bool {
    source_id == LOCAL_ID || source_id.starts_with("gh-")
}

pub(crate) fn requirements(needs: &[String], own_id: &str) -> Vec<Requirement> {
    needs
        .iter()
        .filter(|n| *n != own_id)
        .map(|n| Requirement {
            id: n.clone(),
            min: None,
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FileVersion {
    version: String,
    file: String,
    sha256: String,
    size: u64,
    added: String,
    /// Where the player said the files go; empty when aVIary works it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    place: Option<Place>,
    #[serde(default)]
    needs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FileMod {
    id: String,
    name: String,
    /// Newest first.
    versions: Vec<FileVersion>,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    mods: Vec<FileMod>,
}

/// Reading, changing and writing the file is one step.
static ONE: Mutex<()> = Mutex::new(());

fn list_file(dirs: &DataDirs) -> PathBuf {
    dirs.home.join("own-mods.json")
}

fn folder(dirs: &DataDirs, id: &str) -> PathBuf {
    dirs.home.join("own").join(id)
}

/// A list that cannot be read is an error, so that it is never overwritten with an empty one.
fn load(dirs: &DataDirs) -> Result<Saved> {
    match fs::read(list_file(dirs)) {
        Ok(b) => {
            serde_json::from_slice(&b).map_err(|e| Error::Other(format!("own-mods.json: {e}")))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Saved::default()),
        Err(e) => Err(Error::Other(format!("own-mods.json: {e}"))),
    }
}

/// The player's files as catalog entries.
pub(crate) fn entries(dirs: &DataDirs) -> Vec<CatalogMod> {
    match load(dirs) {
        Ok(s) => s.mods.iter().map(|m| entry(dirs, m)).collect(),
        Err(e) => {
            tracing::warn!("{e}");
            vec![]
        }
    }
}

fn stored(dirs: &DataDirs, id: &str, v: &FileVersion) -> PathBuf {
    folder(dirs, id).join(&v.sha256[..12]).join(&v.file)
}

fn entry(dirs: &DataDirs, m: &FileMod) -> CatalogMod {
    let versions = m
        .versions
        .iter()
        .map(|v| {
            let file = stored(dirs, &m.id, v);
            let install = v
                .place
                .and_then(|p| {
                    let l = archive::list_any(&file, &v.file).ok()?;
                    Some(place_files(&l, p, &|_| None).guess.rules)
                })
                .unwrap_or_default();
            ModVersion {
                version: v.version.clone(),
                released: v.added.chars().take(10).collect(),
                asset: Asset {
                    url: file_url(&file),
                    sha256: v.sha256.clone(),
                    size: v.size,
                },
                fallback_assets: vec![],
                builds: Default::default(),
                install,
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
        })
        .collect();
    let needs = m
        .versions
        .first()
        .map(|v| v.needs.clone())
        .unwrap_or_default();
    CatalogMod {
        key: format!("{LOCAL_ID}/{}", m.id),
        source_id: LOCAL_ID.into(),
        source_name: m
            .versions
            .first()
            .map(|v| v.file.clone())
            .unwrap_or_default(),
        trust: Trust::Unverified,
        fit: Default::default(),
        entry: ModEntry {
            schema: 1,
            id: m.id.clone(),
            name: m.name.clone(),
            author: String::new(),
            homepage: String::new(),
            license: String::new(),
            kind: ModKind::Mod,
            category: vec![],
            summary: Default::default(),
            description: Default::default(),
            how_to_use: Default::default(),
            images: vec![],
            claims: Default::default(),
            requires: requirements(&needs, &m.id),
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

/// What aVIary makes of a file, before it is added.
#[derive(Debug, Clone, Serialize)]
pub struct FileLook {
    pub file: String,
    pub name: String,
    pub version: String,
    pub size: u64,
    /// The folders files go to, with how many (`{exe}/plugins`, 3).
    pub places: Vec<(String, usize)>,
    /// Files that are not placed.
    pub left_out: usize,
    /// Whether the player can pick another folder; not when the download has folders of its own.
    pub can_choose: bool,
    pub needs: Vec<String>,
    /// The mod in aVIary's list this very file belongs to.
    pub known: Option<String>,
    /// A mod the player added before that this looks like a new version of.
    pub like: Option<String>,
}

fn work_out(file: &Path, name: &str, place: Option<Place>) -> Result<(Vec<Entry>, Placing)> {
    let list = archive::list_any(file, name)?;
    let read = |p: &str| archive::read_one(file, p);
    let p = match place {
        Some(place) => place_files(&list, place, &read),
        None => guess_files(&list, &read),
    };
    Ok((list, p))
}

fn file_name(path: &Path) -> Result<String> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| Error::Invalid("this file has no usable name".into()))?;
    let l = name.to_lowercase();
    if !path.is_file()
        || ![".zip", ".asi", ".dll", ".luau"]
            .iter()
            .any(|x| l.ends_with(x))
    {
        return Err(Error::NotAMod(name.into()));
    }
    // It becomes part of a link to the copy.
    Ok(name.replace(['%', '#', '?'], "_"))
}

/// Looks at a file the player picked. Nothing is kept yet.
pub fn look(dirs: &DataDirs, cat: &Catalog, path: &Path, place: Option<Place>) -> Result<FileLook> {
    let file = file_name(path)?;
    let (list, p) = work_out(path, &file, place)?;
    let placed = if p.guess.rules.is_empty() {
        vec![]
    } else {
        rules::plan(&p.guess.rules, &list)?
    };
    let mut places: Vec<(String, usize)> = vec![];
    for x in &placed {
        let to = x.to.to_string();
        // The folder the player knows: `{exe}/plugins`, not every folder inside it.
        let short = to.split('/').take(2).collect::<Vec<_>>();
        let dir = match short.as_slice() {
            ["{exe}", d] if to.matches('/').count() > 1 => format!("{{exe}}/{d}"),
            [root, ..] => root.to_string(),
            [] => continue,
        };
        match places.iter_mut().find(|q| q.0 == dir) {
            Some(q) => q.1 += 1,
            None => places.push((dir, 1)),
        }
    }
    // Only programs, or nothing at all: no folder makes a mod of it.
    if list.iter().all(|e| archive::is_executable(&e.path)) {
        return Err(Error::NotAMod(file));
    }
    let auto = if place.is_some() {
        work_out(path, &file, None)?.1
    } else {
        p.clone()
    };
    let (name, version) = name_and_version(&file);
    let sha = sha256_file(path)?;
    let known = cat
        .mods
        .iter()
        .find(|m| {
            m.trust != Trust::Unverified && m.entry.versions.iter().any(|v| v.asset.sha256 == sha)
        })
        .map(|m| m.key.clone());
    let like = load(dirs)?
        .mods
        .iter()
        .find(|m| slug(&m.name) == slug(&name) || m.id == slug(&name))
        .map(|m| format!("{LOCAL_ID}/{}", m.id));
    Ok(FileLook {
        size: fs::metadata(path).ctx(|| file.clone())?.len(),
        left_out: list.len() - placed.len(),
        can_choose: !auto.guess.rules.iter().any(|r| r.from.ends_with("**")),
        needs: p.needs,
        file,
        name,
        version,
        places,
        known,
        like,
    })
}

/// Keeps a copy of a file as a new mod, or as a new version of the mod `into` (its key). Returns the
/// key and the version it is known by.
pub fn add(
    dirs: &DataDirs,
    path: &Path,
    name: &str,
    version: &str,
    place: Option<Place>,
    into: Option<&str>,
) -> Result<(String, String)> {
    let file = file_name(path)?;
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    let mut saved = load(dirs)?;
    let at = match into {
        Some(key) => {
            let id = key.strip_prefix("local/").unwrap_or(key);
            saved
                .mods
                .iter()
                .position(|m| m.id == id)
                .ok_or_else(|| Error::NotFound(key.into()))?
        }
        None => {
            let name = name.trim();
            if name.is_empty() {
                return Err(Error::Invalid("the mod needs a name".into()));
            }
            let base = slug(name);
            let id = (1..)
                .map(|n| {
                    if n == 1 {
                        base.clone()
                    } else {
                        format!("{base}-{n}")
                    }
                })
                .find(|id| !saved.mods.iter().any(|m| m.id == *id))
                .unwrap_or(base);
            saved.mods.push(FileMod {
                id,
                name: name.into(),
                versions: vec![],
            });
            saved.mods.len() - 1
        }
    };
    let m = &mut saved.mods[at];
    let key = format!("{LOCAL_ID}/{}", m.id);

    // Copied first and judged after, so that what was looked at is what is kept.
    let tmp = folder(dirs, &m.id).join("adding");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).ctx(|| format!("creating {}", tmp.display()))?;
    let copy = tmp.join(&file);
    let done = (|| {
        fs::copy(path, &copy).ctx(|| format!("copying {file}"))?;
        let (_, p) = work_out(&copy, &file, place)?;
        if p.guess.uncertain {
            return Err(Error::Invalid(format!(
                "could not work out where the files of {file} go"
            )));
        }
        Ok((
            sha256_file(&copy)?,
            fs::metadata(&copy).ctx(|| file.clone())?.len(),
            p.needs,
        ))
    })();
    let (sha256, size, needs) = match done {
        Ok(d) => d,
        Err(e) => {
            let _ = fs::remove_dir_all(&tmp);
            return Err(e);
        }
    };
    let version = match version.trim() {
        "" => today(),
        v => v.to_string(),
    };
    // The same file once more takes the place of the one before. Another file under a version number
    // that is taken gets a number of its own, or it would not count as newer.
    m.versions.retain(|v| v.sha256 != sha256);
    let taken = |v: &str| m.versions.iter().any(|x| x.version == v);
    let version = (1..)
        .map(|n| {
            if n == 1 {
                version.clone()
            } else {
                format!("{version} ({n})")
            }
        })
        .find(|v| !taken(v))
        .unwrap_or(version);
    let v = FileVersion {
        version: version.clone(),
        file,
        sha256,
        size,
        added: chrono::Utc::now().to_rfc3339(),
        place,
        needs,
    };
    let home = folder(dirs, &m.id).join(&v.sha256[..12]);
    let _ = fs::remove_dir_all(&home);
    fs::rename(&tmp, &home).ctx(|| format!("storing {}", home.display()))?;
    m.versions.insert(0, v);
    let old = m.versions.split_off(m.versions.len().min(KEEP));
    let id = m.id.clone();
    write_json_atomic(&list_file(dirs), &saved)?;
    for v in old {
        let _ = fs::remove_dir_all(folder(dirs, &id).join(&v.sha256[..12]));
    }
    Ok((key, version))
}

/// Forgets a file mod and its copies. A mod that is still in a game stays there.
pub fn remove(dirs: &DataDirs, key: &str) -> Result<()> {
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    let id = key.strip_prefix("local/").unwrap_or(key);
    let mut saved = load(dirs)?;
    // Only a folder this list made is ever deleted.
    if !saved.mods.iter().any(|m| m.id == id) {
        return Ok(());
    }
    saved.mods.retain(|m| m.id != id);
    write_json_atomic(&list_file(dirs), &saved)?;
    let _ = fs::remove_dir_all(folder(dirs, id));
    Ok(())
}

fn today() -> String {
    chrono::Local::now().format("%Y.%m.%d").to_string()
}

fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c);
        } else if !s.is_empty() && !s.ends_with('-') {
            s.push('-');
        }
    }
    let s: String = s.trim_matches('-').chars().take(48).collect();
    if s.is_empty() { "mod".into() } else { s }
}

/// `Better_Camera-v1.2.0.zip` is Better Camera, 1.2.0. Without a number in the name the version is
/// today's date.
fn name_and_version(file: &str) -> (String, String) {
    let stem = file.rsplit_once('.').map_or(file, |x| x.0);
    let mut version = None;
    let mut words = vec![];
    for w in stem.split(['-', '_', ' ']).filter(|w| !w.is_empty()) {
        let n = w.trim_start_matches(['v', 'V']);
        let numbered = n.starts_with(|c: char| c.is_ascii_digit())
            && n.contains('.')
            && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '.');
        if version.is_none() && numbered {
            version = Some(n.to_string());
        } else {
            words.push(w);
        }
    }
    let name = if words.is_empty() {
        stem.to_string()
    } else {
        words.join(" ")
    };
    (name, version.unwrap_or_else(today))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::tests::make_zip;

    fn world() -> (tempfile::TempDir, DataDirs, Catalog) {
        let t = tempfile::tempdir().unwrap();
        let dirs = DataDirs::new(t.path().join("home"));
        let cat = Catalog {
            builds: vec![],
            mods: vec![],
            problems: vec![],
            offline: false,
            generated: None,
        };
        (t, dirs, cat)
    }

    #[test]
    fn names_and_versions_come_from_the_file_name() {
        let f = |n: &str| name_and_version(n);
        assert_eq!(
            f("Better_Camera-v1.2.0.zip"),
            ("Better Camera".into(), "1.2.0".into())
        );
        assert_eq!(f("RadioHaptics.asi"), ("RadioHaptics".into(), today()));
        assert_eq!(f("Mod 3 0.9b2.zip"), ("Mod 3".into(), "0.9b2".into()));
        assert_eq!(slug("Ünï  Mod!"), "n-mod");
        assert_eq!(slug("Мод"), "mod");
    }

    #[test]
    fn a_file_is_looked_at_kept_and_forgotten() {
        let (t, dirs, cat) = world();
        let zip = t.path().join("Cam-1.0.zip");
        make_zip(
            &zip,
            &[("Cam/cam.asi", b"VISE_Plugin"), ("Cam/README.md", b"x")],
        );
        let l = look(&dirs, &cat, &zip, None).unwrap();
        assert_eq!((l.name.as_str(), l.version.as_str()), ("Cam", "1.0"));
        assert_eq!(l.places, [("{exe}/plugins".to_string(), 1)]);
        assert_eq!((l.left_out, l.can_choose), (1, true));
        assert_eq!(l.needs, ["vise"]);
        assert!(l.like.is_none());
        assert!(!list_file(&dirs).exists(), "looking keeps nothing");

        let (key, v) = add(&dirs, &zip, &l.name, &l.version, None, None).unwrap();
        assert_eq!((key.as_str(), v.as_str()), ("local/cam", "1.0"));
        fs::remove_file(&zip).unwrap();
        let e = entries(&dirs).remove(0);
        assert_eq!(e.entry.requires[0].id, "vise");
        assert_eq!(e.trust, Trust::Unverified);
        assert!(stored(&dirs, "cam", &load(&dirs).unwrap().mods[0].versions[0]).is_file());

        remove(&dirs, &key).unwrap();
        assert!(entries(&dirs).is_empty());
        assert!(!folder(&dirs, "cam").exists());
    }

    #[test]
    fn another_file_under_the_same_version_still_counts_as_newer() {
        let (t, dirs, cat) = world();
        let f = t.path().join("a.asi");
        fs::write(&f, "one").unwrap();
        let (key, _) = add(&dirs, &f, "A", "1.0.0", None, None).unwrap();
        fs::write(&f, "two").unwrap();
        assert_eq!(look(&dirs, &cat, &f, None).unwrap().like, Some(key.clone()));
        let (_, v) = add(&dirs, &f, "", "1.0.0", None, Some(&key)).unwrap();
        assert_eq!(v, "1.0.0 (2)");
        assert_eq!(entries(&dirs)[0].entry.latest().unwrap().version, v);
        // The same file again is no third version.
        add(&dirs, &f, "", "1.0.0", None, Some(&key)).unwrap();
        assert_eq!(entries(&dirs)[0].entry.versions.len(), 2);
        // A new mod with the same name gets an id of its own.
        assert_eq!(add(&dirs, &f, "A", "1", None, None).unwrap().0, "local/a-2");
    }

    #[test]
    fn what_is_no_mod_is_refused_and_leaves_nothing_behind() {
        let (t, dirs, cat) = world();
        let exe = t.path().join("setup.exe");
        fs::write(&exe, "MZ").unwrap();
        assert_eq!(
            look(&dirs, &cat, &exe, None).unwrap_err().kind(),
            "not_a_mod"
        );
        let zip = t.path().join("tool.zip");
        make_zip(&zip, &[("setup.exe", b"MZ")]);
        assert_eq!(
            look(&dirs, &cat, &zip, None).unwrap_err().kind(),
            "not_a_mod"
        );
        let zip = t.path().join("data.zip");
        make_zip(&zip, &[("a.bin", b"x")]);
        let l = look(&dirs, &cat, &zip, None).unwrap();
        assert!(l.places.is_empty() && l.can_choose);
        assert!(add(&dirs, &zip, "Data", "1", None, None).is_err());
        assert!(entries(&dirs).is_empty());
        add(&dirs, &zip, "Data", "1", Some(Place::Mods), None).unwrap();
        assert_eq!(entries(&dirs)[0].entry.versions[0].install[0].to, "{mods}/");
    }
}
