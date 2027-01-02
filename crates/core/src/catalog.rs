//! The catalog: every mod from every source, merged.
//!
//! Sources:
//! - **official**: aVIary's own list, signed; refused when the signature is wrong.
//! - **registry**: another list in aVIary's format. Verified when it comes with a public key.
//! - **github**: a mod author's repo the user added; aVIary follows its releases. Not checked by anyone,
//!   so the UI shows a clear warning and install rules are guessed from the zip.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::compat::{self, Fit};
use crate::config::{AppConfig, SourceConfig, SourceKind};
use crate::crypto;
use crate::error::{Error, Result};
use crate::model::{Asset, BuildDef, BuildsFile, Index, ModEntry, ModKind, ModVersion, Text};
use crate::net::{Fetched, Http};
use crate::paths::DataDirs;
use crate::validate::github_owner_repo;

pub const OFFICIAL_ID: &str = "official";
pub const OFFICIAL_INDEX_URLS: [&str; 2] = [
    // CI publishes the signed list to its own branch, so no bot ever writes to the reviewed main branch.
    "https://raw.githubusercontent.com/CrumbleCode/aVIary-registry/published/index.json",
    "https://api.github.com/repos/CrumbleCode/aVIary-registry/contents/index.json?ref=published",
];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Trust {
    /// Checked by aVIary's curators (official, signed list).
    Checked,
    /// From another list whose signature matched the key the user added.
    Signed,
    /// Not checked by anyone aVIary knows.
    Unverified,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CatalogMod {
    pub key: String,
    pub source_id: String,
    pub source_name: String,
    pub trust: Trust,
    pub entry: ModEntry,
    /// How well the latest version fits each known build (filled in by `load`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fit: BTreeMap<String, Fit>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SourceProblem {
    pub source_id: String,
    pub source_name: String,
    pub kind: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Catalog {
    pub builds: Vec<BuildDef>,
    pub mods: Vec<CatalogMod>,
    pub problems: Vec<SourceProblem>,
    /// `true` when the official list came from the cache because the internet was not reachable.
    pub offline: bool,
    pub generated: Option<String>,
}

impl Catalog {
    pub fn get(&self, key: &str) -> Option<&CatalogMod> {
        self.mods.iter().find(|m| m.key == key)
    }

    pub fn build(&self, id: &str) -> Option<&BuildDef> {
        self.builds.iter().find(|b| b.id == id)
    }

    /// Resolves a `requires` id from a mod in `source_id`: same source first, then the official list.
    pub fn resolve_requirement(&self, source_id: &str, id: &str) -> Option<&CatalogMod> {
        self.mods
            .iter()
            .find(|m| m.source_id == source_id && m.entry.id == id)
            .or_else(|| {
                self.mods
                    .iter()
                    .find(|m| m.source_id == OFFICIAL_ID && m.entry.id == id)
            })
    }

    /// The mod that took the place of `key`, from the same source.
    pub fn replacement(&self, key: &str) -> Option<&CatalogMod> {
        self.mods.iter().find(|m| {
            m.key != key
                && m.entry
                    .replaces
                    .iter()
                    .any(|id| crate::engine::helper_key(&m.source_id, id) == key)
        })
    }
}

/// Built-in build definitions, used until an index brings newer ones.
pub fn default_builds() -> Vec<BuildDef> {
    serde_json::from_str::<BuildsFile>(crate::DEFAULT_BUILDS)
        .map(|b| b.builds)
        .unwrap_or_default()
}

fn key_for(source_id: &str, id: &str) -> String {
    if source_id == OFFICIAL_ID {
        id.to_string()
    } else {
        format!("{source_id}/{id}")
    }
}

/// Fetches a URL with an ETag cache in `cache_name`; on a network failure the cached copy is returned with
/// `stale = true`.
fn fetch_cached(
    http: &dyn Http,
    dirs: &DataDirs,
    cache_name: &str,
    url: &str,
    headers: &[(&str, &str)],
) -> Result<(Vec<u8>, bool)> {
    let body = dirs.cache().join(cache_name);
    let tag_file = dirs.cache().join(format!("{cache_name}.etag"));
    let etag = std::fs::read_to_string(&tag_file).ok();
    let cached = std::fs::read(&body).ok();
    match http.get(url, headers, etag.as_deref().filter(|_| cached.is_some())) {
        Ok(Fetched::Body { bytes, etag }) => {
            let _ = std::fs::create_dir_all(dirs.cache());
            let _ = std::fs::write(&body, &bytes);
            match etag {
                Some(t) => {
                    let _ = std::fs::write(&tag_file, t);
                }
                None => {
                    let _ = std::fs::remove_file(&tag_file);
                }
            }
            Ok((bytes, false))
        }
        Ok(Fetched::NotModified) => cached
            .map(|c| (c, false))
            .ok_or_else(|| Error::Network("empty cache".into())),
        Err(e @ Error::Network(_)) => cached.map(|c| (c, true)).ok_or(e),
        Err(e) => Err(e),
    }
}

/// How long an answer of GitHub is used before asking again. Without an account GitHub answers 60
/// questions an hour, and every followed mod takes two.
const GITHUB_FRESH: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// Like [`fetch_cached`], but asks at most once per [`GITHUB_FRESH`].
fn fetch_github(http: &dyn Http, dirs: &DataDirs, cache_name: &str, url: &str) -> Result<Vec<u8>> {
    let asked = dirs.cache().join(format!("{cache_name}.asked"));
    let fresh = std::fs::metadata(&asked)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|e| e < GITHUB_FRESH));
    if fresh && let Ok(b) = std::fs::read(dirs.cache().join(cache_name)) {
        return Ok(b);
    }
    let (bytes, stale) =
        fetch_cached(http, dirs, cache_name, url, &GH_HEADERS).map_err(|e| match e {
            Error::Network(m) if m.contains("HTTP 403") || m.contains("HTTP 429") => {
                Error::GithubLimit(m)
            }
            e => e,
        })?;
    if !stale {
        let _ = std::fs::write(&asked, "");
    }
    Ok(bytes)
}

/// The next load asks GitHub again for every followed mod.
pub fn ask_github_again(dirs: &DataDirs) {
    let Ok(rd) = std::fs::read_dir(dirs.cache()) else {
        return;
    };
    for f in rd.flatten() {
        let n = f.file_name().to_string_lossy().to_string();
        if n.starts_with("gh-") && n.ends_with(".asked") {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// Loads a signed index: `url` and `url + ".sig"`. With `public_key` the signature must match.
///
/// Each URL has a cache of its own, and a URL whose list or signature is wrong is skipped for the next
/// one: just after a publish, GitHub's raw CDN can serve the new list with the old signature for
/// minutes, while the API already serves both new. When no URL gives a list that checks out, the last
/// list that did is used, so a moment like that never empties the catalog.
fn load_index(
    http: &dyn Http,
    dirs: &DataDirs,
    cache_name: &str,
    urls: &[String],
    public_key: Option<&str>,
) -> Result<(Index, bool)> {
    let mut last = Error::Network("no URL".into());
    let mut network_only = true;
    for (i, url) in urls.iter().enumerate() {
        let name = if i == 0 {
            cache_name.to_string()
        } else {
            format!("{cache_name}-{i}")
        };
        match fetch_index(http, dirs, &name, url, public_key) {
            Ok((body, sig, index, stale)) => {
                if !stale {
                    keep_good(dirs, cache_name, &body, sig.as_deref());
                }
                return Ok((index, stale));
            }
            Err(e) => {
                if !matches!(e, Error::Network(_)) {
                    network_only = false;
                    tracing::warn!("mod list from {url} refused: {e}");
                }
                last = e;
            }
        }
    }
    if !network_only && let Some(index) = last_good(dirs, cache_name, public_key) {
        return Ok((index, false));
    }
    Err(last)
}

type FetchedIndex = (Vec<u8>, Option<Vec<u8>>, Index, bool);

/// One URL of [`load_index`]: the list, its signature (when a key is given), the parsed list, and
/// whether it came from the cache because the network failed.
fn fetch_index(
    http: &dyn Http,
    dirs: &DataDirs,
    name: &str,
    url: &str,
    public_key: Option<&str>,
) -> Result<FetchedIndex> {
    let raw_header: &[(&str, &str)] = if url.starts_with("https://api.github.com/") {
        &[("Accept", "application/vnd.github.raw")]
    } else {
        &[]
    };
    let body_name = format!("{name}.json");
    let (body, sig, stale) = match public_key {
        None => {
            let (body, stale) = fetch_cached(http, dirs, &body_name, url, raw_header)?;
            (body, None, stale)
        }
        Some(pk) => {
            // The list and its signature are two requests, and the second does not depend on the
            // first: both go out at once.
            let sig_name = format!("{name}.json.sig");
            let sig_url = sig_url(url);
            let (body, sig) = std::thread::scope(|sc| {
                let sig = sc.spawn(|| fetch_cached(http, dirs, &sig_name, &sig_url, raw_header));
                let body = fetch_cached(http, dirs, &body_name, url, raw_header);
                let sig = sig.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
                (body, sig)
            });
            let (body, stale) = body?;
            let (sig, _) = sig?;
            crypto::verify(pk, &body, &String::from_utf8_lossy(&sig))?;
            (body, Some(sig), stale)
        }
    };
    let index: Index =
        serde_json::from_slice(&body).map_err(|e| Error::Invalid(format!("index: {e}")))?;
    Ok((body, sig, index, stale))
}

/// Saves a list that checked out, for [`last_good`].
fn keep_good(dirs: &DataDirs, cache_name: &str, body: &[u8], sig: Option<&[u8]>) {
    let dir = dirs.cache();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join(format!("{cache_name}.good.json")), body);
    match sig {
        Some(s) => {
            let _ = std::fs::write(dir.join(format!("{cache_name}.good.json.sig")), s);
        }
        None => {
            let _ = std::fs::remove_file(dir.join(format!("{cache_name}.good.json.sig")));
        }
    }
}

/// The last list that checked out, checked again (the file could have been changed on disk).
fn last_good(dirs: &DataDirs, cache_name: &str, public_key: Option<&str>) -> Option<Index> {
    let dir = dirs.cache();
    let body = std::fs::read(dir.join(format!("{cache_name}.good.json"))).ok()?;
    if let Some(pk) = public_key {
        let sig = std::fs::read(dir.join(format!("{cache_name}.good.json.sig"))).ok()?;
        crypto::verify(pk, &body, &String::from_utf8_lossy(&sig)).ok()?;
    }
    serde_json::from_slice(&body).ok()
}

/// `index.json` -> `index.json.sig`, keeping a query string (`?ref=...`) at the end.
fn sig_url(url: &str) -> String {
    match url.split_once('?') {
        Some((path, query)) => format!("{path}.sig?{query}"),
        None => format!("{url}.sig"),
    }
}

/// The key the official list must be signed with. Tests and local development may pin another key;
/// release builds always use the official one.
pub fn official_key() -> String {
    std::env::var("AVIARY_OFFICIAL_KEY")
        .ok()
        .filter(|_| cfg!(debug_assertions))
        .unwrap_or_else(|| crypto::OFFICIAL_PUBLIC_KEY.to_string())
}

/// The official list as an earlier run last accepted it (the signed copy kept in the cache),
/// without going online. `None` when no list has been saved yet or the copy does not check out.
/// Own sources need the network and come with [`load`].
pub fn load_cached(dirs: &DataDirs, public_key: Option<&str>) -> Option<Catalog> {
    let index = last_good(dirs, "official-index", public_key)?;
    let mut cat = Catalog {
        builds: default_builds(),
        mods: vec![],
        problems: vec![],
        offline: false,
        generated: Some(index.generated.clone()),
    };
    merge_builds(&mut cat.builds, index.builds);
    for m in index.mods {
        cat.mods.push(CatalogMod {
            key: key_for(OFFICIAL_ID, &m.id),
            source_id: OFFICIAL_ID.into(),
            source_name: "aVIary".into(),
            trust: Trust::Checked,
            entry: m,
            fit: BTreeMap::new(),
        });
    }
    Some(with_own(cat, dirs))
}

/// Fills in how well every mod fits every build.
fn finish(mut cat: Catalog) -> Catalog {
    let fits: Vec<BTreeMap<String, Fit>> = cat
        .mods
        .iter()
        .map(|m| {
            cat.builds
                .iter()
                .map(|b| (b.id.clone(), compat::fit(&cat, m, b)))
                .collect()
        })
        .collect();
    for (m, f) in cat.mods.iter_mut().zip(fits) {
        m.fit = f;
    }
    cat
}

/// Loads every enabled source. Problems with one source never stop the others.
pub fn load(
    http: &dyn Http,
    dirs: &DataDirs,
    config: &AppConfig,
    preferred_build: Option<&str>,
) -> Catalog {
    let mut cat = Catalog {
        builds: default_builds(),
        mods: vec![],
        problems: vec![],
        offline: false,
        generated: None,
    };

    let official_urls: Vec<String> = match &config.official_index_url {
        Some(u) => vec![u.clone()],
        None => OFFICIAL_INDEX_URLS.iter().map(|s| s.to_string()).collect(),
    };
    let official_key = official_key();
    match load_index(
        http,
        dirs,
        "official-index",
        &official_urls,
        Some(&official_key),
    ) {
        Ok((index, stale)) => {
            cat.offline = stale;
            cat.generated = Some(index.generated.clone());
            if !index.builds.is_empty() {
                merge_builds(&mut cat.builds, index.builds);
            }
            for m in index.mods {
                cat.mods.push(CatalogMod {
                    key: key_for(OFFICIAL_ID, &m.id),
                    source_id: OFFICIAL_ID.into(),
                    source_name: "aVIary".into(),
                    trust: Trust::Checked,
                    entry: m,
                    fit: BTreeMap::new(),
                });
            }
        }
        Err(e) => {
            cat.offline = matches!(e, Error::Network(_));
            cat.problems.push(problem(OFFICIAL_ID, "aVIary", &e));
        }
    }

    // Every enabled extra source is fetched next to the others; the results are zipped back with
    // the sources so mods are extended in config order and problems are pushed in config order.
    let sources: Vec<&SourceConfig> = config.sources.iter().filter(|s| s.enabled).collect();
    let fetched: Vec<Result<Vec<CatalogMod>>> = std::thread::scope(|sc| {
        let handles: Vec<_> = sources
            .iter()
            .map(|s| sc.spawn(move || load_source(http, dirs, s, preferred_build)))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    for (s, res) in sources.iter().zip(fetched) {
        match res {
            Ok(mods) => cat.mods.extend(mods),
            Err(e) => cat.problems.push(problem(&s.id, &s.name, &e)),
        }
    }
    with_own(cat, dirs)
}

/// The catalog with the player's own files as they are now, and with the helpers that mods from
/// GitHub turned out to need (known once a version is downloaded).
pub fn with_own(mut cat: Catalog, dirs: &DataDirs) -> Catalog {
    cat.mods.retain(|m| m.source_id != crate::own::LOCAL_ID);
    for m in cat
        .mods
        .iter_mut()
        .filter(|m| crate::own::is_own(&m.source_id))
    {
        let mut versions: Vec<_> = m.entry.versions.iter().collect();
        versions.sort_by(|a, b| crate::model::compare_versions(&b.version, &a.version));
        if let Some(i) = versions
            .iter()
            .find_map(|v| crate::library::get(dirs, &m.key, &v.version))
        {
            let needs = i.placing().needs;
            m.entry.requires = crate::own::requirements(&needs, &m.entry.id);
        }
    }
    cat.mods.extend(crate::own::entries(dirs));
    finish(cat)
}

/// What a GitHub link leads to, without following it yet.
pub fn look_up(
    http: &dyn Http,
    dirs: &DataDirs,
    source: &SourceConfig,
    preferred_build: Option<&str>,
) -> Result<CatalogMod> {
    load_source(http, dirs, source, preferred_build)?
        .into_iter()
        .next()
        .ok_or_else(|| Error::NotFound(source.name.clone()))
}

/// Puts the builds of a list over the ones there are.
pub(crate) fn merge_builds(builds: &mut Vec<BuildDef>, newer: Vec<BuildDef>) {
    for b in newer {
        if let Some(existing) = builds.iter_mut().find(|x| x.id == b.id) {
            // An older list may not know a build's family yet; keep the one we have.
            let family = existing.family.take();
            // Nor how to start it.
            let play = existing.play.take();
            *existing = BuildDef {
                family: b.family.clone().or(family),
                play: b.play.clone().or(play),
                ..b
            };
        } else {
            builds.push(b);
        }
    }
}

fn problem(id: &str, name: &str, e: &Error) -> SourceProblem {
    SourceProblem {
        source_id: id.into(),
        source_name: name.into(),
        kind: e.kind().into(),
        detail: e.to_string(),
    }
}

fn load_source(
    http: &dyn Http,
    dirs: &DataDirs,
    s: &SourceConfig,
    preferred_build: Option<&str>,
) -> Result<Vec<CatalogMod>> {
    match &s.kind {
        SourceKind::Registry { url, public_key } => {
            let (index, _) = load_index(
                http,
                dirs,
                &format!("src-{}", s.id),
                std::slice::from_ref(url),
                public_key.as_deref(),
            )?;
            let trust = if public_key.is_some() {
                Trust::Signed
            } else {
                Trust::Unverified
            };
            Ok(index
                .mods
                .into_iter()
                .map(|m| CatalogMod {
                    key: key_for(&s.id, &m.id),
                    source_id: s.id.clone(),
                    source_name: s.name.clone(),
                    trust,
                    entry: m,
                    fit: BTreeMap::new(),
                })
                .collect())
        }
        SourceKind::Github {
            owner,
            repo,
            prereleases,
        } => {
            let entry = github_entry(
                http,
                dirs,
                &s.id,
                owner,
                repo,
                preferred_build,
                *prereleases,
            )?;
            Ok(vec![CatalogMod {
                key: key_for(&s.id, &entry.id),
                fit: BTreeMap::new(),
                source_id: s.id.clone(),
                source_name: s.name.clone(),
                trust: Trust::Unverified,
                entry,
            }])
        }
    }
}

#[derive(Deserialize)]
struct GhRepo {
    name: String,
    #[serde(default)]
    description: Option<String>,
    owner: GhOwner,
    #[serde(default)]
    license: Option<GhLicense>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    html_url: String,
}

#[derive(Deserialize)]
struct GhOwner {
    login: String,
}

#[derive(Deserialize)]
struct GhLicense {
    #[serde(default)]
    spdx_id: Option<String>,
}

#[derive(Deserialize)]
pub struct GhRelease {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    pub assets: Vec<GhAsset>,
}

#[derive(Deserialize, Clone)]
pub struct GhAsset {
    pub id: u64,
    pub name: String,
    pub size: u64,
    pub browser_download_url: String,
    #[serde(default)]
    pub digest: Option<String>,
    #[serde(default)]
    pub download_count: u64,
}

const GH_HEADERS: [(&str, &str); 2] = [
    ("Accept", "application/vnd.github+json"),
    ("X-GitHub-Api-Version", "2022-11-28"),
];

/// Release files for another system or the source code, never what a Windows build installs.
fn other_platform(name: &str) -> bool {
    [
        "linux", "pengvin", "macos", "darwin", "-source", "_source", ".tar.gz",
    ]
    .iter()
    .any(|tag| name.contains(tag))
}

/// The release files a Windows build could install, best first: a zip whose name mentions the build,
/// then the other zips, then lone plugins (`.dll` or `.asi`) for mods released as one file. Linux and
/// source files are left out. The ones after the first are tried in turn when aVIary cannot work out
/// where the files of the one before go (a zip that only holds a Linux build, for instance).
pub fn pick_assets<'a>(assets: &'a [GhAsset], preferred_build: Option<&str>) -> Vec<&'a GhAsset> {
    let named = |exts: &[&str]| -> Vec<&'a GhAsset> {
        assets
            .iter()
            .filter(|a| {
                let n = a.name.to_lowercase();
                exts.iter().any(|x| n.ends_with(x)) && !other_platform(&n)
            })
            .collect()
    };
    let mut zips = named(&[".zip"]);
    if let Some(b) = preferred_build {
        let b = b.to_lowercase();
        let alias = match b.as_str() {
            "larpcity" | "larp-more-better" => "larp",
            other => other,
        };
        if let Some(i) = zips
            .iter()
            .position(|a| a.name.to_lowercase().contains(alias))
        {
            let a = zips.remove(i);
            zips.insert(0, a);
        }
    }
    zips.extend(named(&[".dll", ".asi", ".luau"]));
    zips
}

/// The release file that fits the build best (the first of [`pick_assets`]).
pub fn pick_asset<'a>(assets: &'a [GhAsset], preferred_build: Option<&str>) -> Option<&'a GhAsset> {
    pick_assets(assets, preferred_build).into_iter().next()
}

fn gh_asset(a: &GhAsset) -> Asset {
    Asset {
        url: a.browser_download_url.clone(),
        sha256: a
            .digest
            .as_deref()
            .and_then(|d| d.strip_prefix("sha256:"))
            .unwrap_or("")
            .to_string(),
        size: a.size,
    }
}

/// Turns a GitHub repo's releases into a catalog entry. Install rules stay empty: they are guessed from
/// the zip at install time.
pub fn github_entry(
    http: &dyn Http,
    dirs: &DataDirs,
    source_id: &str,
    owner: &str,
    repo: &str,
    preferred_build: Option<&str>,
    prereleases: bool,
) -> Result<ModEntry> {
    let repo_json = fetch_github(
        http,
        dirs,
        &format!("gh-{source_id}-repo.json"),
        &format!("https://api.github.com/repos/{owner}/{repo}"),
    )?;
    let r: GhRepo = serde_json::from_slice(&repo_json)
        .map_err(|e| Error::Invalid(format!("GitHub repo: {e}")))?;
    let rel_json = fetch_github(
        http,
        dirs,
        &format!("gh-{source_id}-releases.json"),
        &format!("https://api.github.com/repos/{owner}/{repo}/releases?per_page=15"),
    )?;
    let releases: Vec<GhRelease> = serde_json::from_slice(&rel_json)
        .map_err(|e| Error::Invalid(format!("GitHub releases: {e}")))?;
    let mut versions = vec![];
    let mut downloads = 0;
    // A mod that only has test versions so far is offered with those.
    let stable = releases
        .iter()
        .any(|r| !r.draft && !r.prerelease && pick_asset(&r.assets, preferred_build).is_some());
    for rel in releases.iter().filter(|r| !r.draft) {
        downloads += rel.assets.iter().map(|a| a.download_count).sum::<u64>();
        if rel.prerelease && stable && !prereleases {
            continue;
        }
        let picked = pick_assets(&rel.assets, preferred_build);
        let Some((first, rest)) = picked.split_first() else {
            continue;
        };
        let mut changelog = Text::new();
        if let Some(b) = rel.body.as_ref().filter(|b| !b.trim().is_empty()) {
            changelog.insert("en".into(), b.chars().take(4000).collect());
        }
        versions.push(ModVersion {
            version: rel.tag_name.clone(),
            released: rel
                .published_at
                .clone()
                .unwrap_or_default()
                .chars()
                .take(10)
                .collect(),
            asset: gh_asset(first),
            fallback_assets: rest.iter().map(|a| gh_asset(a)).collect(),
            builds: Default::default(),
            install: vec![],
            keep_on_update: vec![],
            self_updates: vec![],
            launch: vec![],
            installer: None,
            ini: vec![],
            extras: vec![],
            reviewed: None,
            changelog: (!changelog.is_empty()).then_some(changelog),
            provides: vec![],
            available: true,
        });
    }
    if versions.is_empty() {
        return Err(Error::NotFound(format!(
            "{owner}/{repo} has no release with a .zip, .dll, .asi or .luau file"
        )));
    }
    let mut summary = Text::new();
    summary.insert(
        "en".into(),
        r.description
            .clone()
            .unwrap_or_else(|| format!("Mod from {owner}/{repo} on GitHub.")),
    );
    Ok(ModEntry {
        schema: 1,
        id: repo.to_lowercase(),
        name: r.name.clone(),
        author: r.owner.login.clone(),
        homepage: if r.html_url.is_empty() {
            format!("https://github.com/{owner}/{repo}")
        } else {
            r.html_url.clone()
        },
        license: r.license.and_then(|l| l.spdx_id).unwrap_or_default(),
        kind: ModKind::Mod,
        category: vec![],
        summary,
        description: Text::new(),
        how_to_use: Text::new(),
        images: vec![],
        claims: Default::default(),
        requires: vec![],
        conflicts: vec![],
        extensions: vec![],
        replaces: vec![],
        versions,
        downloads: Some(downloads),
        repo_created: r.created_at,
        stars: None,
        forks: None,
        external_stats: None,
    })
}

/// Checks a GitHub link the user pasted and returns a source for it.
pub fn github_source_from_url(url: &str) -> Result<SourceConfig> {
    let url = url.trim().trim_end_matches('/');
    let url = if url.starts_with("github.com/") {
        format!("https://{url}")
    } else {
        url.to_string()
    };
    let (owner, repo) = github_owner_repo(&url)
        .ok_or_else(|| Error::Invalid("not a https://github.com/<owner>/<repo> link".into()))?;
    let ok = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    if !ok(&owner) || !ok(&repo) {
        return Err(Error::Invalid("not a valid GitHub repo name".into()));
    }
    Ok(SourceConfig {
        id: format!("gh-{}-{}", owner.to_lowercase(), repo.to_lowercase()).replace('.', "-"),
        name: format!("{owner}/{repo}"),
        kind: SourceKind::Github {
            owner,
            repo,
            prereleases: false,
        },
        enabled: true,
    })
}

/// Writes an index and its signature next to each other (used by registry-tools and tests).
pub fn write_signed_index(index: &Index, secret_key: &str, out_dir: &Path) -> Result<()> {
    std::fs::create_dir_all(out_dir).map_err(|e| Error::Other(e.to_string()))?;
    let bytes = serde_json::to_vec_pretty(index).map_err(|e| Error::Other(e.to_string()))?;
    let sig = crypto::sign(secret_key, &bytes)?;
    std::fs::write(out_dir.join("index.json"), &bytes).map_err(|e| Error::Other(e.to_string()))?;
    std::fs::write(out_dir.join("index.json.sig"), sig).map_err(|e| Error::Other(e.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_without_a_starter_keeps_the_built_in_one() {
        let mut builds = default_builds();
        let at = |b: &[BuildDef]| {
            let b = b.iter().find(|b| b.id == "suspect-native").unwrap();
            b.play.clone()
        };
        let known = at(&builds);
        assert!(known.is_some());
        let mut newer = builds.clone();
        newer.iter_mut().for_each(|b| b.play = None);
        merge_builds(&mut builds, newer);
        assert_eq!(at(&builds), known);
    }
    use crate::model::Claims;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Serves fixed bodies by URL; a missing URL is a network failure.
    struct FakeHttp(Mutex<BTreeMap<String, Vec<u8>>>);

    impl FakeHttp {
        fn new(pairs: &[(&str, &[u8])]) -> Self {
            FakeHttp(Mutex::new(
                pairs
                    .iter()
                    .map(|(u, b)| (u.to_string(), b.to_vec()))
                    .collect(),
            ))
        }
        fn set(&self, url: &str, body: &[u8]) {
            self.0.lock().unwrap().insert(url.into(), body.to_vec());
        }
    }

    impl Http for FakeHttp {
        fn get(&self, url: &str, _: &[(&str, &str)], _: Option<&str>) -> Result<Fetched> {
            match self.0.lock().unwrap().get(url) {
                Some(b) => Ok(Fetched::Body {
                    bytes: b.clone(),
                    etag: None,
                }),
                None => Err(Error::Network(format!("{url} unreachable"))),
            }
        }
        fn download(
            &self,
            _: &str,
            _: &[(&str, &str)],
            _: &Path,
            _: u64,
            _: crate::net::Progress,
        ) -> Result<()> {
            unreachable!()
        }
    }

    /// Answers the list and its signature. The list waits, briefly, for the signature request:
    /// `met` says whether both were asked for at the same time.
    struct TogetherHttp {
        body: Vec<u8>,
        sig: Vec<u8>,
        sig_asking: AtomicBool,
        met: AtomicBool,
    }

    impl Http for TogetherHttp {
        fn get(&self, url: &str, _: &[(&str, &str)], _: Option<&str>) -> Result<Fetched> {
            if url.ends_with(".sig") {
                self.sig_asking.store(true, Ordering::SeqCst);
                return Ok(Fetched::Body {
                    bytes: self.sig.clone(),
                    etag: None,
                });
            }
            for _ in 0..1000 {
                if self.sig_asking.load(Ordering::SeqCst) {
                    self.met.store(true, Ordering::SeqCst);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Ok(Fetched::Body {
                bytes: self.body.clone(),
                etag: None,
            })
        }
        fn download(
            &self,
            _: &str,
            _: &[(&str, &str)],
            _: &Path,
            _: u64,
            _: crate::net::Progress,
        ) -> Result<()> {
            unreachable!()
        }
    }

    #[test]
    fn the_list_and_its_signature_are_asked_for_at_the_same_time() {
        let t = tempfile::tempdir().unwrap();
        let dirs = DataDirs::new(t.path());
        let (secret, public) = crypto::generate_keypair();
        let body = list("now");
        let sig = crypto::sign(&secret, &body).unwrap();
        let http = TogetherHttp {
            body,
            sig: sig.into_bytes(),
            sig_asking: AtomicBool::new(false),
            met: AtomicBool::new(false),
        };
        let urls = [CDN.to_string()];
        let (i, _) = load_index(&http, &dirs, "official-index", &urls, Some(&public)).unwrap();
        assert_eq!(i.generated, "now");
        assert!(
            http.met.load(Ordering::SeqCst),
            "the list was asked for before its signature request went out"
        );
    }

    fn list(generated: &str) -> Vec<u8> {
        format!(r#"{{"schema":1,"generated":"{generated}","builds":[],"mods":[]}}"#).into_bytes()
    }

    const CDN: &str = "https://cdn/index.json";
    const API: &str = "https://api/index.json";

    #[test]
    fn a_wrong_signature_falls_through_to_the_next_url_and_then_the_last_good_list() {
        let t = tempfile::tempdir().unwrap();
        let dirs = DataDirs::new(t.path());
        let (secret, public) = crypto::generate_keypair();
        let (old, new) = (list("old"), list("new"));
        let (old_sig, new_sig) = (
            crypto::sign(&secret, &old).unwrap(),
            crypto::sign(&secret, &new).unwrap(),
        );
        let urls = [CDN.to_string(), API.to_string()];
        let http = FakeHttp::new(&[
            (CDN, &old),
            ("https://cdn/index.json.sig", old_sig.as_bytes()),
        ]);
        let (i, _) = load_index(&http, &dirs, "official-index", &urls, Some(&public)).unwrap();
        assert_eq!(i.generated, "old");

        // Just after a publish: the CDN has the new list with the old signature, the API has both new.
        http.set(CDN, &new);
        http.set(API, &new);
        http.set("https://api/index.json.sig", new_sig.as_bytes());
        let (i, stale) = load_index(&http, &dirs, "official-index", &urls, Some(&public)).unwrap();
        assert_eq!((i.generated.as_str(), stale), ("new", false));

        // Neither checks out: the last list that did is used.
        http.set("https://api/index.json.sig", old_sig.as_bytes());
        let (i, _) = load_index(&http, &dirs, "official-index", &urls, Some(&public)).unwrap();
        assert_eq!(i.generated, "new");

        // Without a good copy the error is told.
        std::fs::remove_file(dirs.cache().join("official-index.good.json")).unwrap();
        let e = load_index(&http, &dirs, "official-index", &urls, Some(&public)).unwrap_err();
        assert_eq!(e.kind(), "bad_signature");
    }

    #[test]
    fn a_tampered_good_copy_is_not_used() {
        let t = tempfile::tempdir().unwrap();
        let dirs = DataDirs::new(t.path());
        let (secret, public) = crypto::generate_keypair();
        let good = list("good");
        let sig = crypto::sign(&secret, &good).unwrap();
        let urls = [CDN.to_string()];
        let http = FakeHttp::new(&[(CDN, &good), ("https://cdn/index.json.sig", sig.as_bytes())]);
        load_index(&http, &dirs, "official-index", &urls, Some(&public)).unwrap();
        std::fs::write(dirs.cache().join("official-index.good.json"), list("evil")).unwrap();
        http.set(CDN, &list("other"));
        assert!(load_index(&http, &dirs, "official-index", &urls, Some(&public)).is_err());
    }

    /// One test [`ModEntry`] with a single version.
    fn mod_entry(id: &str) -> ModEntry {
        let v = ModVersion {
            version: "1.0.0".into(),
            released: String::new(),
            asset: Asset {
                url: format!("https://example.invalid/{id}.zip"),
                sha256: "0".repeat(64),
                size: 1,
            },
            fallback_assets: vec![],
            builds: BTreeMap::new(),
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
        };
        ModEntry {
            schema: 1,
            id: id.into(),
            name: id.into(),
            author: "test".into(),
            homepage: "https://example.invalid".into(),
            license: "MIT".into(),
            kind: ModKind::Mod,
            category: vec![],
            summary: BTreeMap::from([("en".into(), "test mod".into())]),
            description: BTreeMap::new(),
            how_to_use: BTreeMap::new(),
            images: vec![],
            claims: Claims {
                files: vec![],
                hotkeys: vec![],
            },
            requires: vec![],
            conflicts: vec![],
            extensions: vec![],
            replaces: vec![],
            versions: vec![v],
            downloads: None,
            repo_created: None,
            stars: None,
            forks: None,
            external_stats: None,
        }
    }

    /// A signed official list with one mod, saved as the good copy an earlier run left behind.
    fn save_good_list(dirs: &DataDirs, secret: &str, id: &str) -> Vec<u8> {
        let body = serde_json::to_vec(&Index {
            schema: 1,
            generated: "saved".into(),
            builds: vec![],
            mods: vec![mod_entry(id)],
        })
        .unwrap();
        let sig = crypto::sign(secret, &body).unwrap();
        std::fs::create_dir_all(dirs.cache()).unwrap();
        std::fs::write(dirs.cache().join("official-index.good.json"), &body).unwrap();
        std::fs::write(
            dirs.cache().join("official-index.good.json.sig"),
            sig.as_bytes(),
        )
        .unwrap();
        body
    }

    #[test]
    fn the_saved_list_loads_without_the_network() {
        let t = tempfile::tempdir().unwrap();
        let dirs = DataDirs::new(t.path());
        let (secret, public) = crypto::generate_keypair();
        save_good_list(&dirs, &secret, "m1");

        let cat = load_cached(&dirs, Some(&public)).unwrap();
        assert_eq!(cat.mods.len(), 1);
        assert_eq!(cat.mods[0].key, "m1");
        assert_eq!(cat.mods[0].entry.id, "m1");
        assert_eq!(cat.mods[0].trust, Trust::Checked);
        assert_eq!(cat.generated.as_deref(), Some("saved"));
        assert!(!cat.offline);
        // The fit for every build is filled in, like a list that came from the network.
        assert!(!cat.mods[0].fit.is_empty());
    }

    #[test]
    fn a_tampered_or_missing_saved_list_gives_nothing() {
        let t = tempfile::tempdir().unwrap();
        let dirs = DataDirs::new(t.path());
        let (secret, public) = crypto::generate_keypair();
        assert!(load_cached(&dirs, Some(&public)).is_none());

        save_good_list(&dirs, &secret, "m1");
        std::fs::write(dirs.cache().join("official-index.good.json"), list("evil")).unwrap();
        assert!(load_cached(&dirs, Some(&public)).is_none());

        // Another key signed it: refused as well.
        let (other_secret, _) = crypto::generate_keypair();
        save_good_list(&dirs, &other_secret, "m1");
        assert!(load_cached(&dirs, Some(&public)).is_none());
    }

    #[test]
    fn sig_url_keeps_query() {
        assert_eq!(sig_url("https://x/index.json"), "https://x/index.json.sig");
        assert_eq!(
            sig_url("https://x/index.json?ref=published"),
            "https://x/index.json.sig?ref=published"
        );
    }

    #[test]
    fn parses_github_links() {
        let s = github_source_from_url("https://github.com/ACDevkit/Kerosene/").unwrap();
        assert_eq!(s.id, "gh-acdevkit-kerosene");
        assert!(github_source_from_url("github.com/a/b").is_ok());
        assert!(github_source_from_url("https://gitlab.com/a/b").is_err());
        assert!(github_source_from_url("https://github.com/a").is_err());
    }

    #[test]
    fn picks_asset_for_build() {
        let a = |n: &str| GhAsset {
            id: 1,
            name: n.into(),
            size: 1,
            browser_download_url: String::new(),
            digest: None,
            download_count: 0,
        };
        let assets = vec![a("K-larp.zip"), a("K-victory-darner.zip"), a("src.tar.gz")];
        assert_eq!(
            pick_asset(&assets, Some("darner")).unwrap().name,
            "K-victory-darner.zip"
        );
        assert_eq!(
            pick_asset(&assets, Some("larpcity")).unwrap().name,
            "K-larp.zip"
        );
        assert_eq!(
            pick_asset(&assets, Some("vodka")).unwrap().name,
            "K-larp.zip"
        );
        // Linux builds and source archives are skipped; a lone plugin is taken when there is no zip.
        let assets = vec![a("Mod-PengVIn.zip"), a("mod.dll"), a("mod-source.tar.gz")];
        assert_eq!(pick_asset(&assets, None).unwrap().name, "mod.dll");
        let assets = vec![a("Mod-linux.zip"), a("Mod.zip"), a("mod.dll")];
        assert_eq!(pick_asset(&assets, None).unwrap().name, "Mod.zip");
        assert!(pick_asset(&[a("SHA256SUMS.txt")], None).is_none());
        // A zip named like the mod that only holds a Linux build: the lone plugin comes next (NSFWear).
        let assets = vec![
            a("nsfwear-0.2.0-source.tar.gz"),
            a("nsfwear.dll"),
            a("NSFWear.zip"),
        ];
        let names: Vec<_> = pick_assets(&assets, None)
            .iter()
            .map(|a| a.name.as_str())
            .collect();
        assert_eq!(names, ["NSFWear.zip", "nsfwear.dll"]);
    }

    /// A registry source with a public key, enabled.
    fn registry_source(id: &str, url: &str, public: &str) -> SourceConfig {
        SourceConfig {
            id: id.into(),
            name: id.into(),
            kind: SourceKind::Registry {
                url: url.into(),
                public_key: Some(public.into()),
            },
            enabled: true,
        }
    }

    /// A signed index (list + signature) holding one test mod per id.
    fn signed_index(secret: &str, ids: &[&str]) -> (Vec<u8>, Vec<u8>) {
        let body = serde_json::to_vec(&Index {
            schema: 1,
            generated: "now".into(),
            builds: vec![],
            mods: ids.iter().map(|id| mod_entry(id)).collect(),
        })
        .unwrap();
        let sig = crypto::sign(secret, &body).unwrap().into_bytes();
        (body, sig)
    }

    /// Serves two registry sources. Asking for `src-a`'s list waits for `src-b`'s list request:
    /// `met` says whether both were asked for at the same time.
    struct SourcesTogetherHttp {
        a: Vec<u8>,
        a_sig: Vec<u8>,
        b: Vec<u8>,
        b_sig: Vec<u8>,
        b_requested: AtomicBool,
        met: AtomicBool,
    }

    impl Http for SourcesTogetherHttp {
        fn get(&self, url: &str, _: &[(&str, &str)], _: Option<&str>) -> Result<Fetched> {
            let body = match url {
                "https://src-a/index.json" => {
                    for _ in 0..1000 {
                        if self.b_requested.load(Ordering::SeqCst) {
                            self.met.store(true, Ordering::SeqCst);
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    &self.a
                }
                "https://src-a/index.json.sig" => &self.a_sig,
                "https://src-b/index.json" => {
                    self.b_requested.store(true, Ordering::SeqCst);
                    &self.b
                }
                "https://src-b/index.json.sig" => &self.b_sig,
                other => return Err(Error::Network(format!("{other} unreachable"))),
            };
            Ok(Fetched::Body {
                bytes: body.clone(),
                etag: None,
            })
        }
        fn download(
            &self,
            _: &str,
            _: &[(&str, &str)],
            _: &Path,
            _: u64,
            _: crate::net::Progress,
        ) -> Result<()> {
            unreachable!()
        }
    }

    #[test]
    fn extra_sources_are_fetched_at_the_same_time() {
        let t = tempfile::tempdir().unwrap();
        let dirs = DataDirs::new(t.path());
        let (secret, public) = crypto::generate_keypair();
        let (a_body, a_sig) = signed_index(&secret, &[]);
        let (b_body, b_sig) = signed_index(&secret, &[]);
        let http = SourcesTogetherHttp {
            a: a_body,
            a_sig,
            b: b_body,
            b_sig,
            b_requested: AtomicBool::new(false),
            met: AtomicBool::new(false),
        };
        let config = AppConfig {
            official_index_url: Some("https://official-unreachable/index.json".into()),
            sources: vec![
                registry_source("src-a", "https://src-a/index.json", &public),
                registry_source("src-b", "https://src-b/index.json", &public),
            ],
            ..AppConfig::default()
        };
        let cat = load(&http, &dirs, &config, None);
        assert!(
            http.met.load(Ordering::SeqCst),
            "src-a was asked before src-b's request went out"
        );
        // The official list is unreachable on purpose; only its problem is reported besides none.
        let problems: Vec<&str> = cat.problems.iter().map(|p| p.source_id.as_str()).collect();
        assert_eq!(problems, [OFFICIAL_ID]);
        assert!(cat.mods.is_empty());
    }

    #[test]
    fn a_failing_source_does_not_move_the_others_or_their_problems() {
        let t = tempfile::tempdir().unwrap();
        let dirs = DataDirs::new(t.path());
        let (secret, public) = crypto::generate_keypair();
        let (ok_body, ok_sig) = signed_index(&secret, &["m1"]);
        // Only the ok source's URLs are served: the bad one fails with a network error.
        let http = FakeHttp::new(&[
            ("https://src-ok/index.json", &ok_body),
            ("https://src-ok/index.json.sig", &ok_sig),
        ]);
        let config = AppConfig {
            official_index_url: Some("https://official-unreachable/index.json".into()),
            sources: vec![
                registry_source("src-ok", "https://src-ok/index.json", &public),
                registry_source("src-bad", "https://src-bad/index.json", &public),
            ],
            ..AppConfig::default()
        };
        let cat = load(&http, &dirs, &config, None);
        let problems: Vec<(&str, &str)> = cat
            .problems
            .iter()
            .map(|p| (p.source_id.as_str(), p.kind.as_str()))
            .collect();
        assert_eq!(problems, [(OFFICIAL_ID, "network"), ("src-bad", "network")]);
        let keys: Vec<&str> = cat.mods.iter().map(|m| m.key.as_str()).collect();
        assert_eq!(keys, ["src-ok/m1"]);
    }
}
