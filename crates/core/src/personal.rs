//! Per-user watchlist. A revision only becomes installable after an explicit import.
use crate::{
    archive,
    catalog::{self, Catalog, CatalogMod, GhRelease, Trust},
    config::write_json_atomic,
    crypto::{sha256_bytes, sha256_file},
    error::{Error, IoContext, Result},
    guess,
    model::{Asset, InstallRule, ModEntry, ModKind, ModVersion},
    net::{Fetched, Http},
    paths::DataDirs,
    rules,
};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Default, Serialize, Deserialize)]
pub struct Collection {
    pub rows: Vec<Row>,
}
#[derive(Default, Serialize, Deserialize)]
pub struct Row {
    pub key: String,
    pub name: String,
    pub repo: String,
    pub prerelease: bool,
    pub message: String,
    pub checked: String,
    pub choices: Vec<Choice>,
    pub revisions: Vec<Revision>,
}
#[derive(Serialize, Deserialize)]
pub struct Choice {
    pub tag: String,
    pub filename: String,
    pub url: String,
    pub size: u64,
    pub digest: String,
    pub preview: bool,
}
#[derive(Serialize, Deserialize)]
pub struct Revision {
    pub label: String,
    pub filename: String,
    pub digest: String,
    pub size: u64,
    pub version: String,
    pub rules: Vec<InstallRule>,
    pub files: Vec<String>,
    pub origin: String,
}
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Request {
    pub op: String,
    pub key: String,
    pub value: String,
    pub name: String,
    pub label: String,
    pub prerelease: bool,
    pub layout: String,
}
fn invalid(s: &str) -> Error {
    Error::Invalid(s.into())
}
fn body(http: &dyn Http, url: &str) -> Result<Vec<u8>> {
    match http.get(url, &catalog::GH_HEADERS, None)? {
        Fetched::Body { bytes, .. } => Ok(bytes),
        _ => Err(invalid("No release data")),
    }
}
fn supported(s: &str) -> bool {
    let n = s.to_ascii_lowercase();
    [".zip", ".asi", ".luau"].iter().any(|e| n.ends_with(e)) && !catalog::other_platform(&n)
}
fn direct(repo: &str, url: &str) -> Result<(String, String)> {
    let prefix = format!("https://github.com/{repo}/releases/download/");
    let rest = url
        .get(prefix.len()..)
        .filter(|_| url[..prefix.len()].eq_ignore_ascii_case(&prefix))
        .ok_or_else(|| invalid("Paste a release download URL for this repository"))?;
    if rest.contains(['?', '#', '\\', ' '])
        || rest.chars().any(char::is_control)
        || rest.split('/').any(|p| matches!(p, "" | "." | ".."))
    {
        return Err(invalid("Invalid download URL"));
    }
    let (tag, _) = rest
        .rsplit_once('/')
        .ok_or_else(|| invalid("Missing release tag"))?;
    let file = archive::single_name(url)?;
    if !supported(&file) {
        return Err(invalid("Choose a Windows ZIP, ASI or Luau file"));
    }
    Ok((tag.to_string(), file))
}
fn api(http: &dyn Http, repo: &str) -> Result<Vec<Choice>> {
    let bytes = body(
        http,
        &format!("https://api.github.com/repos/{repo}/releases?per_page=30"),
    )?;
    let releases: Vec<GhRelease> =
        serde_json::from_slice(&bytes).map_err(|e| invalid(&format!("Release response: {e}")))?;
    let mut out = vec![];
    for r in releases.into_iter().filter(|r| !r.draft) {
        for a in r.assets {
            if direct(repo, &a.browser_download_url).is_ok() && supported(&a.name) {
                out.push(Choice {
                    tag: r.tag_name.clone(),
                    filename: a.name,
                    url: a.browser_download_url,
                    size: a.size,
                    digest: a
                        .digest
                        .as_deref()
                        .and_then(|d| d.strip_prefix("sha256:"))
                        .unwrap_or("")
                        .into(),
                    preview: r.prerelease,
                });
            }
        }
    }
    Ok(out)
}
// Public release pages work independently of the REST quota. Never interpret HTML as commands.
pub(crate) fn pages(http: &dyn Http, repo: &str) -> Result<Vec<Choice>> {
    if catalog::github_source_from_url(&format!("https://github.com/{repo}"))?.name != repo
        || repo.split('/').any(|s| matches!(s, "." | ".."))
    {
        return Err(invalid("Invalid GitHub repository"));
    }
    let base = format!("https://github.com/{repo}");
    let bytes = body(http, &format!("{base}/releases/latest"))?;
    let html = String::from_utf8_lossy(&bytes);
    let tag = html
        .split("/releases/expanded_assets/")
        .nth(1)
        .and_then(|s| s.split_once('"'))
        .map(|x| x.0)
        .filter(|s| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || ".-_+%/".contains(c))
                && !s.contains("..")
        })
        .ok_or_else(|| invalid("No stable release page found"))?;
    let bytes = body(http, &format!("{base}/releases/expanded_assets/{tag}"))?;
    let html = String::from_utf8_lossy(&bytes);
    let mut out = vec![];
    for href in html
        .split("href=\"")
        .skip(1)
        .filter_map(|s| s.split_once('"').map(|x| x.0))
    {
        let url = if href.starts_with('/') {
            format!("https://github.com{href}")
        } else {
            href.into()
        };
        if let Ok((tag, filename)) = direct(repo, &url) {
            out.push(Choice {
                tag,
                filename,
                url,
                size: 0,
                digest: String::new(),
                preview: false,
            })
        }
    }
    if out.is_empty() {
        return Err(invalid("No supported downloads on release page"));
    }
    Ok(out)
}
impl Row {
    fn refresh(&mut self, http: &dyn Http) {
        let result = api(http, &self.repo);
        let (choices, message) = match result {
            Ok(c) => (c, "GitHub releases".to_owned()),
            Err(e) => match pages(http, &self.repo) {
                Ok(c) => (
                    c,
                    format!("Latest stable via release page. API unavailable ({e})"),
                ),
                Err(p) => {
                    self.message = format!("Could not refresh. Saved choices retained. {e}. {p}");
                    return;
                }
            },
        };
        self.choices = choices;
        self.message = if self.choices.is_empty() {
            "No supported release assets".into()
        } else {
            message
        };
        self.checked = chrono::Utc::now().to_rfc3339();
    }
    pub fn entry(&self) -> CatalogMod {
        let versions = self
            .revisions
            .iter()
            .enumerate()
            .map(|(i, r)| ModVersion {
                version: r.version.clone(),
                released: String::new(),
                asset: Asset {
                    url: format!("personal://{}/{}", r.digest, r.filename),
                    sha256: r.digest.clone(),
                    size: r.size,
                },
                fallback_assets: vec![],
                builds: Default::default(),
                install: r.rules.clone(),
                keep_on_update: vec![],
                launch: vec![],
                installer: None,
                ini: vec![],
                extras: vec![],
                reviewed: None,
                changelog: None,
                provides: vec![],
                available: i == 0,
            })
            .collect();
        CatalogMod {
            key: self.key.clone(),
            source_id: "personal".into(),
            source_name: "Personal • local only".into(),
            trust: Trust::Unverified,
            fit: Default::default(),
            entry: ModEntry {
                schema: 1,
                id: self.key.trim_start_matches("personal/").into(),
                name: self.name.clone(),
                author: self.repo.clone(),
                homepage: if self.repo.is_empty() {
                    String::new()
                } else {
                    format!("https://github.com/{}", self.repo)
                },
                license: String::new(),
                kind: ModKind::Mod,
                category: vec![],
                summary: Default::default(),
                description: Default::default(),
                how_to_use: Default::default(),
                images: vec![],
                claims: Default::default(),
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
}
pub fn merge(dirs: &DataDirs, c: &mut Catalog) {
    c.mods.retain(|m| !m.key.starts_with("personal/"));
    if let Ok(data) = load(dirs) {
        c.mods.extend(
            data.rows
                .iter()
                .filter(|r| !r.revisions.is_empty())
                .map(Row::entry),
        )
    }
}
pub fn load(d: &DataDirs) -> Result<Collection> {
    match fs::read(d.home.join("personal.json")) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| invalid(&format!("Personal data: {e}"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Collection::default()),
        Err(e) => Err(Error::Other(e.to_string())),
    }
}
fn fresh() -> String {
    format!("{:032x}", rand::random::<u128>())
}
pub fn run(d: &DataDirs, http: &dyn Http, r: Request) -> Result<Collection> {
    let mut data = load(d)?;
    if r.op == "list" {
        return Ok(data);
    }
    let idx = data.rows.iter().position(|row| row.key == r.key);
    let mut row = match idx {
        Some(i) => data.rows.remove(i),
        None if r.key.is_empty() && matches!(r.op.as_str(), "watch" | "local") => Row {
            key: format!("personal/{}", fresh()),
            ..Default::default()
        },
        _ => return Err(invalid("Unknown personal package")),
    };
    match r.op.as_str() {
        "watch" => {
            let repo = catalog::github_source_from_url(&r.value)?.name;
            if repo.split('/').any(|s| matches!(s, "." | ".."))
                || data.rows.iter().any(|x| x.repo.eq_ignore_ascii_case(&repo))
            {
                return Err(invalid("Invalid or already tracked repository"));
            }
            if !row.repo.is_empty() {
                return Err(invalid("Stop tracking the previous repository first"));
            }
            if row.name.is_empty() {
                row.name = repo.clone()
            }
            row.repo = repo;
            row.message = "Saved • refresh for releases".into();
        }
        "forget" => {
            row.repo.clear();
            row.checked.clear();
            row.message.clear();
            row.choices.clear();
            row.prerelease = false;
        }
        "refresh" if !row.repo.is_empty() => {
            row.prerelease = r.prerelease;
            row.refresh(http)
        }
        "local" | "download" => {
            let rev = import(d, http, &row, &r)?;
            if row.name.is_empty() {
                row.name = if r.name.trim().is_empty() {
                    rev.filename.clone()
                } else {
                    r.name.trim().into()
                }
            }
            row.revisions.retain(|v| v.version != rev.version);
            row.revisions.insert(0, rev);
        }
        _ => return Err(invalid("Unknown personal action")),
    }
    if !row.repo.is_empty() || !row.revisions.is_empty() {
        data.rows.insert(idx.unwrap_or(0), row)
    }
    write_json_atomic(&d.home.join("personal.json"), &data)?;
    Ok(data)
}

fn import(d: &DataDirs, http: &dyn Http, row: &Row, r: &Request) -> Result<Revision> {
    let dir = d.home.join("personal-packages");
    fs::create_dir_all(&dir).ctx(|| "creating package store".into())?;
    let tmp = dir.join(format!("{}.partial", fresh()));
    let result = (|| {
        let (label, filename, origin) = if r.op == "download" {
            let (tag, name) = direct(&row.repo, r.value.trim())?;
            let known = row.choices.iter().find(|c| c.url == r.value.trim());
            if known.is_some_and(|c| c.preview && !row.prerelease) {
                return Err(invalid("Enable prereleases first"));
            }
            http.download(
                r.value.trim(),
                &[],
                &tmp,
                archive::MAX_ARCHIVE_BYTES,
                &|_, _| {},
            )?;
            if let Some(c) = known {
                if c.size > 0 && tmp.metadata().ctx(|| "reading download".into())?.len() != c.size {
                    return Err(invalid("Download size mismatch"));
                }
                if !c.digest.is_empty() && c.digest != sha256_file(&tmp)? {
                    return Err(invalid("Download hash mismatch"));
                }
            }
            (tag, name, r.value.trim().to_owned())
        } else {
            let path = Path::new(&r.value);
            let m = fs::symlink_metadata(path).ctx(|| "reading local package".into())?;
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if m.file_attributes() & 0x400 != 0 {
                    return Err(invalid("Choose a regular file"));
                }
            }
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| invalid("Invalid name"))?;
            if !m.is_file()
                || m.len() > archive::MAX_ARCHIVE_BYTES
                || !supported(name)
                || archive::single_name(name)? != name
            {
                return Err(invalid("Choose a regular ZIP, ASI or Luau file"));
            }
            fs::copy(path, &tmp).ctx(|| "staging package".into())?;
            (
                if r.label.trim().is_empty() {
                    "local".into()
                } else {
                    r.label.trim().into()
                },
                name.to_string(),
                String::new(),
            )
        };
        let size = tmp.metadata().ctx(|| "reading size".into())?.len();
        let zip = filename.to_ascii_lowercase().ends_with(".zip");
        if size == 0 || size > archive::MAX_ARCHIVE_BYTES || archive::is_zip(&tmp)? != zip {
            return Err(invalid("Empty file, excessive size or wrong format"));
        }
        let entries = archive::list_any(&tmp, &filename)?;
        if entries
            .iter()
            .any(|e| archive::is_executable(&e.path) || archive::is_game_file(&e.path))
        {
            return Err(invalid(
                "Package contains a program, script or game file. Choose the manual mod package.",
            ));
        }
        let mut mapping = guess::guess(&entries).rules;
        let custom = match r.layout.as_str() {
            "plugins" => Some("{exe}/plugins/"),
            "scripts" => Some("{exe}/scripts/"),
            "mods" => Some("{mods}/"),
            "" | "auto" => None,
            _ => return Err(invalid("Unknown layout")),
        };
        // A ZIP containing only scripts/ or plugins/ already has its destination.
        // Do not strip that component as a generic wrapper or repeat it.
        let rooted = ["scripts", "plugins", "mods"].into_iter().find(|folder| {
            entries.iter().all(|e| {
                e.path
                    .split_once('/')
                    .is_some_and(|(first, _)| first.eq_ignore_ascii_case(folder))
            })
        });
        if let Some(dest) = custom.or(match rooted {
            Some("scripts") => Some("{exe}/scripts/"),
            Some("plugins") => Some("{exe}/plugins/"),
            Some("mods") => Some("{mods}/"),
            _ => None,
        }) {
            let from = match rooted {
                Some(folder)
                    if dest.ends_with(&format!("/{folder}/"))
                        || (folder == "mods" && dest == "{mods}/") =>
                {
                    format!("{folder}/**")
                }
                _ => "**".to_string(),
            };
            mapping = vec![InstallRule {
                from,
                to: dest.into(),
                program: false,
                web: false,
            }];
        } else if !zip || (mapping.is_empty() && entries.len() == 1) {
            let from = entries[0].path.clone();
            let to = if from.to_lowercase().ends_with(".luau") {
                "{exe}/scripts/"
            } else if from.to_lowercase().ends_with(".asi") {
                "{exe}/plugins/"
            } else {
                return Err(invalid("Choose a destination"));
            };
            mapping = vec![InstallRule {
                from,
                to: to.into(),
                program: false,
                web: false,
            }];
        }
        let placements = rules::plan(&mapping, &entries)?;
        if placements.is_empty() {
            return Err(invalid("No loadable files detected. Choose a destination."));
        }
        let mut files = vec![];
        let mut exact = vec![];
        for p in placements {
            let name = p.from.to_ascii_lowercase();
            if [".md", ".sha256", ".sha512", ".sha1", ".sig"]
                .iter()
                .any(|ext| name.ends_with(ext))
                || name
                    .split('/')
                    .any(|s| s.starts_with("readme") || s == "license" || s == "__macosx")
            {
                continue;
            }
            if p.from.contains(['*', '?', '[', '{']) {
                return Err(invalid("Unsupported wildcard in file name"));
            }
            files.push(format!("{} → {}", p.from, p.to));
            exact.push(InstallRule {
                from: p.from,
                to: p.to.to_string(),
                program: false,
                web: false,
            });
        }
        if files.is_empty() {
            return Err(invalid("No installable files"));
        }
        let digest = sha256_file(&tmp)?;
        let fingerprint = sha256_bytes(format!("{label}|{digest}|{files:?}").as_bytes());
        let version = format!(
            "{}-{}",
            label
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || ".-_".contains(*c))
                .take(40)
                .collect::<String>()
                .trim_matches('.'),
            &fingerprint[..16]
        );
        // The normal library ingestion validates decompression and CRC before we
        // publish the revision. The original blob survives library cleanup.
        let saved = dir.join(&digest);
        let created = !saved.exists();
        if !saved.exists() {
            fs::rename(&tmp, &saved).ctx(|| "saving package".into())?
        } else if sha256_file(&saved)? != digest {
            return Err(invalid("Stored package has changed"));
        }
        let asset = Asset {
            url: format!("personal://{digest}/{filename}"),
            sha256: digest.clone(),
            size,
        };
        let guard = crate::library::version_lock(&row.key, &version);
        let _locked = guard.lock().unwrap_or_else(|p| p.into_inner());
        if let Err(e) = crate::library::ensure(http, d, &row.key, &version, &asset, &|_, _| {}) {
            if created {
                let _ = fs::remove_file(saved);
            }
            return Err(e);
        }
        Ok(Revision {
            label,
            filename,
            digest,
            size,
            version,
            rules: exact,
            files,
            origin,
        })
    })();
    let _ = fs::remove_file(tmp);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Progress;
    struct Github(u8);
    impl Http for Github {
        fn get(&self, url: &str, _: &[(&str, &str)], _: Option<&str>) -> Result<Fetched> {
            let bytes = if url.contains("api.github.com") {
                match self.0{
0=>return Err(Error::Network("403 quota exhausted".into())),
1=>return Err(Error::Network("429 rate limited".into())),
2=>b"not-json".to_vec(),
3=>br#"[{"tag_name":"v2","prerelease":true,"assets":[{"id":2,"name":"x.asi","size":9,"browser_download_url":"https://github.com/u/r/releases/download/v2/x.asi"}]},{"tag_name":"v1","assets":[{"id":3,"name":"x.asi","size":7,"browser_download_url":"https://github.com/u/r/releases/download/v1/x.asi","digest":"sha256:abc"}]}]"#.to_vec(),
_=>return Err(Error::Network("offline".into()))
}
            } else if self.0 > 3 {
                return Err(Error::Network("offline".into()));
            } else if url == "https://github.com/u/r/releases/latest" {
                br#"<include-fragment src="https://github.com/u/r/releases/expanded_assets/v1">"#
                    .to_vec()
            } else if url == "https://github.com/u/r/releases/expanded_assets/v1" {
                br#"<a href="/u/r/releases/download/v1/x.asi"><a href="/u/r/releases/download/v1/linux.zip"><a href="/u/r/releases/download/v1/y.asi"><a href="/a/b/releases/download/v1/wrong.zip"><a href="/u/r/releases/download/v1/source.exe">"#.to_vec()
            } else {
                panic!("unexpected URL {url}")
            };
            Ok(Fetched::Body { bytes, etag: None })
        }
        fn download(
            &self,
            url: &str,
            _: &[(&str, &str)],
            dest: &Path,
            _: u64,
            _: Progress,
        ) -> Result<()> {
            assert!(url.starts_with("https://github.com/u/r/releases/download/"));
            fs::write(
                dest,
                if url.ends_with("x.asi") {
                    b"first01"
                } else {
                    b"other02"
                },
            )
            .unwrap();
            Ok(())
        }
    }
    #[test]
    fn quota_fallback_and_revisions() {
        let tmp = tempfile::tempdir().unwrap();
        let d = DataDirs::new(tmp.path());
        let data = run(
            &d,
            &Github(4),
            Request {
                op: "watch".into(),
                value: "https://github.com/u/r".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let key = data.rows[0].key.clone();
        for mode in [0, 1, 2, 4] {
            let data = run(
                &d,
                &Github(mode),
                Request {
                    op: "refresh".into(),
                    key: key.clone(),
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(data.rows[0].choices.len(), 2);
            assert!(data.rows[0].message.contains(if mode == 4 {
                "retained"
            } else {
                "release page"
            }));
        }
        let entry = catalog::github_entry(&Github(0), &d, "gh-u-r", "u", "r", None).unwrap();
        assert!(entry.latest().unwrap().asset.url.ends_with("x.asi"));
        for name in ["x", "y"] {
            run(
                &d,
                &Github(0),
                Request {
                    op: "download".into(),
                    key: key.clone(),
                    value: format!("https://github.com/u/r/releases/download/v1/{name}.asi"),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let data = load(&d).unwrap();
        let v = &data.rows[0].revisions;
        assert_eq!(v.len(), 2);
        assert_ne!(v[0].version, v[1].version);
        for url in [
            "file:///tmp/x.asi",
            "https://github.com/u/q/releases/download/v1/x.asi",
            "https://github.com/u/r/releases/download/v1/../bad.zip",
        ] {
            assert!(direct("u/r", url).is_err())
        }
    }
    #[test]
    fn prereleases_and_bad_digest_are_rejected() {
        let tmp = tempfile::tempdir().unwrap();
        let d = DataDirs::new(tmp.path());
        let mut row = Row {
            repo: "u/r".into(),
            ..Default::default()
        };
        row.refresh(&Github(3));
        assert_eq!(row.choices.len(), 2);
        for c in &row.choices {
            let result = import(
                &d,
                &Github(3),
                &row,
                &Request {
                    op: "download".into(),
                    value: c.url.clone(),
                    ..Default::default()
                },
            );
            assert!(result.err().unwrap().to_string().contains(if c.preview {
                "prereleases"
            } else {
                "hash mismatch"
            }))
        }
        assert_eq!(
            fs::read_dir(d.home.join("personal-packages"))
                .unwrap()
                .count(),
            0
        );
    }
}
