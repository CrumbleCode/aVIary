//! Mod lists: named sets of mods that are switched on, to flip between (a co-op set, a god-mode
//! playthrough). A list can be shared as one line of text and imported again; import works out
//! which mods are already there, which can be installed and which need a source the player lacks.

use std::io::{Read as _, Write as _};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use serde::{Deserialize, Serialize};

use crate::catalog::{Catalog, OFFICIAL_ID};
use crate::config::{SourceConfig, SourceKind};
use crate::error::{Error, Result};
use crate::state::InstallState;

/// The list every install starts with.
pub const DEFAULT_LIST: &str = "Default";
/// What a shared list starts with, so a pasted line is recognised.
pub const CODE_PREFIX: &str = "AVIARY-LIST:";
/// How every long code starts after the prefix (`{"aviary_modlist":`), so a line that lost its prefix
/// on the way is still recognised.
const LONG_START: &str = "eyJhdmlhcnlfbW9kbGlzdCI6";
/// What a short code starts with; the digit is the format. Long codes start with `e`.
const SHORT_PREFIX: &str = "z2";
/// Far more than 500 mods need; stops a tiny link from unpacking into gigabytes.
const SHORT_MAX: u64 = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModList {
    pub name: String,
    /// Catalog keys of the mods that are on in this list.
    pub mods: Vec<String>,
}

/// The lists of one install, with the active one's mods as they are right now.
#[derive(Debug, Clone, Serialize)]
pub struct ListsView {
    pub active: String,
    pub lists: Vec<ModList>,
}

/// Where a mod in a shared list comes from.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SharedSource {
    Official,
    Registry {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        public_key: Option<String>,
    },
    Github {
        repo: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SharedMod {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: String,
    pub source: SharedSource,
}

/// A list as it is shared.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SharedList {
    pub aviary_modlist: u32,
    pub name: String,
    /// The build (or build family) the list was made on.
    #[serde(default)]
    pub build: String,
    pub mods: Vec<SharedMod>,
}

/// The short form for links: official mods by id alone, as the player's own mod list knows the rest.
/// Browsers and Discord cut off links around 2000 characters, which the long form passes at 17 mods.
#[derive(Serialize, Deserialize)]
struct ShortList {
    n: String,
    #[serde(default)]
    b: String,
    /// Ids of official mods.
    #[serde(default)]
    o: Vec<String>,
    /// Mods from other sources, in full.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    x: Vec<SharedMod>,
}

/// A list in both shared forms.
#[derive(Debug, Clone, Serialize)]
pub struct SharedCodes {
    /// One line of text that every aVIary version reads.
    pub code: String,
    /// The short form, for links.
    pub short: String,
}

/// Mods that can be part of a list: everything aVIary can switch on and off.
pub fn switchable(state: &InstallState) -> impl Iterator<Item = &crate::state::InstalledMod> {
    state.mods.values().filter(|m| m.installer.is_none())
}

/// The mods that are on right now (the live content of the active list).
pub fn current(state: &InstallState) -> Vec<String> {
    let mut v: Vec<String> = switchable(state)
        .filter(|m| m.enabled)
        .map(|m| m.key.clone())
        .collect();
    v.sort();
    v
}

pub fn active_name(state: &InstallState) -> String {
    state
        .active_list
        .clone()
        .unwrap_or_else(|| DEFAULT_LIST.to_string())
}

/// All lists, the active one filled with what is on now. There is always at least the default list.
pub fn view(state: &InstallState) -> ListsView {
    let active = active_name(state);
    let mut lists = state.lists.clone();
    if !lists.iter().any(|l| l.name == active) {
        lists.insert(
            0,
            ModList {
                name: active.clone(),
                mods: vec![],
            },
        );
    }
    for l in lists.iter_mut().filter(|l| l.name == active) {
        l.mods = current(state);
    }
    ListsView { active, lists }
}

pub fn check_name(name: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 60 || n.chars().any(char::is_control) {
        return Err(Error::Invalid(
            "a list name needs 1 to 60 ordinary characters".into(),
        ));
    }
    Ok(n.to_string())
}

/// Builds the shared form of a list.
pub fn share(
    name: &str,
    keys: &[String],
    catalog: &Catalog,
    sources: &[SourceConfig],
    state: &InstallState,
    build: &str,
) -> SharedList {
    let mods = keys
        .iter()
        .filter_map(|k| {
            let installed = state.mods.get(k);
            let cm = catalog.get(k);
            let (id, source_id) = match (cm, installed) {
                (Some(c), _) => (c.entry.id.clone(), c.source_id.clone()),
                (None, Some(m)) => (m.id.clone(), m.source.clone()),
                (None, None) => return None,
            };
            let source = if source_id == OFFICIAL_ID {
                SharedSource::Official
            } else {
                match sources.iter().find(|s| s.id == source_id).map(|s| &s.kind) {
                    Some(SourceKind::Registry { url, public_key }) => SharedSource::Registry {
                        url: url.clone(),
                        public_key: public_key.clone(),
                    },
                    Some(SourceKind::Github { owner, repo, .. }) => SharedSource::Github {
                        repo: format!("{owner}/{repo}"),
                    },
                    None => return None,
                }
            };
            Some(SharedMod {
                id,
                name: cm
                    .map(|c| c.entry.name.clone())
                    .or_else(|| installed.map(|m| m.name.clone()))
                    .unwrap_or_default(),
                version: installed.map(|m| m.version.clone()).unwrap_or_default(),
                source,
            })
        })
        .collect();
    SharedList {
        aviary_modlist: 1,
        name: name.to_string(),
        build: build.to_string(),
        mods,
    }
}

/// The active list of an install, shared like clicking Share: what "Import from another install"
/// hands to the install the player is in now.
pub fn active_shared(
    state: &InstallState,
    catalog: &Catalog,
    sources: &[SourceConfig],
    build: &str,
) -> SharedList {
    let v = view(state);
    let mods = v
        .lists
        .iter()
        .find(|l| l.name == v.active)
        .map(|l| l.mods.clone())
        .unwrap_or_default();
    share(&v.active, &mods, catalog, sources, state, build)
}

/// One line of text to paste anywhere (Reddit, Discord).
pub fn encode(list: &SharedList) -> String {
    format!(
        "{CODE_PREFIX}{}",
        B64.encode(serde_json::to_vec(list).unwrap_or_default())
    )
}

/// The short code for links, without a prefix. Leaves out the versions: import takes the newest.
pub fn encode_short(list: &SharedList) -> String {
    let (official, other): (Vec<_>, Vec<_>) = list
        .mods
        .iter()
        .cloned()
        .partition(|m| m.source == SharedSource::Official);
    let short = ShortList {
        n: list.name.clone(),
        b: list.build.clone(),
        o: official.into_iter().map(|m| m.id).collect(),
        x: other,
    };
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    // Writing to memory cannot fail.
    let _ = z.write_all(&serde_json::to_vec(&short).unwrap_or_default());
    format!(
        "{SHORT_PREFIX}{}",
        B64.encode(z.finish().unwrap_or_default())
    )
}

fn decode_short(code: &str) -> Option<SharedList> {
    let bytes = B64.decode(code.as_bytes()).ok()?;
    let mut json = vec![];
    flate2::read::ZlibDecoder::new(bytes.as_slice())
        .take(SHORT_MAX)
        .read_to_end(&mut json)
        .ok()?;
    let s: ShortList = serde_json::from_slice(&json).ok()?;
    let official = s.o.into_iter().map(|id| SharedMod {
        id,
        name: String::new(),
        version: String::new(),
        source: SharedSource::Official,
    });
    Some(SharedList {
        aviary_modlist: 1,
        name: s.n,
        build: s.b,
        mods: official.chain(s.x).collect(),
    })
}

/// Reads a shared list: the one-line code (anywhere in the pasted text) or plain JSON.
pub fn decode(text: &str) -> Result<SharedList> {
    let text = text.trim();
    // The code itself, or a share link to it (https://aviary.at/open/?list=..., aviary://list/...).
    let start = text
        .find(CODE_PREFIX)
        .map(|p| p + CODE_PREFIX.len())
        .or_else(|| text.find("?list=").map(|p| p + "?list=".len()))
        .or_else(|| text.find("&list=").map(|p| p + "&list=".len()))
        .or_else(|| {
            text.find("aviary://list/")
                .map(|p| p + "aviary://list/".len())
        })
        // A link that went through a redirect (YouTube), or a code that lost its prefix.
        .or_else(|| text.find("%3Flist%3D").map(|p| p + "%3Flist%3D".len()))
        .or_else(|| text.find(LONG_START));
    let list: SharedList = if let Some(pos) = start {
        let code: String = text[pos..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        let damaged = || Error::Invalid("this mod list code is damaged".into());
        if let Some(short) = code.strip_prefix(SHORT_PREFIX) {
            decode_short(short).ok_or_else(damaged)?
        } else if code.starts_with('z') {
            return Err(Error::Invalid(
                "this mod list was made by a newer aVIary; update first".into(),
            ));
        } else {
            let bytes = B64.decode(code.as_bytes()).map_err(|_| damaged())?;
            serde_json::from_slice(&bytes).map_err(|_| damaged())?
        }
    } else if text.starts_with('{') {
        serde_json::from_str(text).map_err(|e| Error::Invalid(format!("not a mod list: {e}")))?
    } else {
        return Err(Error::Invalid(format!(
            "paste a mod list code (it starts with {CODE_PREFIX})"
        )));
    };
    if list.aviary_modlist != 1 {
        return Err(Error::Invalid(
            "this mod list was made by a newer aVIary; update first".into(),
        ));
    }
    if list.mods.len() > 500 {
        return Err(Error::Invalid("this mod list is too long".into()));
    }
    Ok(list)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ImportStatus {
    /// Installed already (maybe switched off): only needs switching on.
    Installed,
    /// In a source the player has: aVIary installs it.
    Install,
    /// From a list or repo the player has not added.
    NeedsSource,
    /// The source is there but the mod is not (removed, or a typo).
    NotFound,
    /// Installed by its own installer: lists cannot switch it.
    NotSwitchable,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportItem {
    pub id: String,
    pub name: String,
    pub version: String,
    pub key: Option<String>,
    pub status: ImportStatus,
    pub source: SharedSource,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportPreview {
    pub list: SharedList,
    pub items: Vec<ImportItem>,
    /// Sources to add before the rest can be installed (each once).
    pub missing_sources: Vec<SharedSource>,
}

fn source_id_for(src: &SharedSource, sources: &[SourceConfig]) -> Option<String> {
    match src {
        SharedSource::Official => Some(OFFICIAL_ID.to_string()),
        SharedSource::Registry { url, .. } => sources
            .iter()
            .find(|s| matches!(&s.kind, SourceKind::Registry { url: u, .. } if u.eq_ignore_ascii_case(url)))
            .map(|s| s.id.clone()),
        SharedSource::Github { repo } => sources
            .iter()
            .find(|s| matches!(&s.kind, SourceKind::Github { owner, repo: r, .. } if format!("{owner}/{r}").eq_ignore_ascii_case(repo)))
            .map(|s| s.id.clone()),
    }
}

/// Works out what importing a shared list involves on this install.
pub fn preview(
    list: SharedList,
    catalog: &Catalog,
    sources: &[SourceConfig],
    state: &InstallState,
) -> ImportPreview {
    let mut items = vec![];
    let mut missing: Vec<SharedSource> = vec![];
    for m in &list.mods {
        let sid = source_id_for(&m.source, sources);
        let key = sid.as_ref().map(|sid| {
            if sid == OFFICIAL_ID {
                m.id.clone()
            } else {
                format!("{sid}/{}", m.id)
            }
        });
        let status = match &key {
            None => {
                if !missing.contains(&m.source) {
                    missing.push(m.source.clone());
                }
                ImportStatus::NeedsSource
            }
            Some(k) => match state.mods.get(k) {
                Some(im) if im.installer.is_some() => ImportStatus::NotSwitchable,
                Some(_) => ImportStatus::Installed,
                None if catalog.get(k).is_some() => ImportStatus::Install,
                None => ImportStatus::NotFound,
            },
        };
        // Short links carry no names: the player's own mod list has them.
        let name = match key.as_ref().and_then(|k| catalog.get(k)) {
            Some(c) if m.name.is_empty() => c.entry.name.clone(),
            _ => m.name.clone(),
        };
        items.push(ImportItem {
            id: m.id.clone(),
            name,
            version: m.version.clone(),
            key,
            status,
            source: m.source.clone(),
        });
    }
    ImportPreview {
        list,
        items,
        missing_sources: missing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_survive_surrounding_text() {
        let l = SharedList {
            aviary_modlist: 1,
            name: "Co-op night".into(),
            build: "larp".into(),
            mods: vec![
                SharedMod {
                    id: "vi-mp".into(),
                    name: "VI:MP".into(),
                    version: "0.2.6".into(),
                    source: SharedSource::Official,
                },
                SharedMod {
                    id: "cam".into(),
                    name: "Cam".into(),
                    version: String::new(),
                    source: SharedSource::Github {
                        repo: "someone/cam".into(),
                    },
                },
            ],
        };
        let code = encode(&l);
        assert!(code.starts_with(CODE_PREFIX) && !code.contains(' '));
        let pasted = format!("My co-op list for aVIary:\n\n{code}\n\nhave fun!");
        assert_eq!(decode(&pasted).unwrap(), l);
        assert_eq!(decode(&serde_json::to_string(&l).unwrap()).unwrap(), l);
        // Share links work too: the new site, the old github.io address and aviary://.
        let bare = &code[CODE_PREFIX.len()..];
        for link in [
            format!("https://aviary.at/open/?list={bare}"),
            format!("look: https://crumblecode.github.io/aVIary/open/?list={bare} enjoy"),
            format!("https://aviary.at/open/?x=1&list={bare}"),
            format!("aviary://list/{bare}"),
        ] {
            assert_eq!(decode(&link).unwrap(), l, "{link}");
        }
        // The start of the line got lost, or YouTube wrapped the link in its own.
        for text in [
            format!("LIST:{bare}"),
            format!("my list {bare} enjoy"),
            format!(
                "https://www.youtube.com/redirect?event=x&q=https%3A%2F%2Faviary.at%2Fopen%2F%3Flist%3D{bare}&v=y"
            ),
        ] {
            assert_eq!(decode(&text).unwrap(), l, "{text}");
        }
        assert!(decode("hello").is_err());
        assert!(decode(&format!("{CODE_PREFIX}!!!")).is_err());
    }

    #[test]
    fn short_links_hold_long_lists() {
        let official = |i: usize| SharedMod {
            id: format!("some-longer-mod-id-{i}"),
            name: format!("Some Longer Mod Name {i}"),
            version: "1.2.3".into(),
            source: SharedSource::Official,
        };
        let own = SharedMod {
            id: "cam".into(),
            name: "Cam".into(),
            version: "2".into(),
            source: SharedSource::Github {
                repo: "someone/cam".into(),
            },
        };
        let mut l = SharedList {
            aviary_modlist: 1,
            name: "Nacht in Vice City é".into(),
            build: "larp".into(),
            mods: (0..100).map(official).collect(),
        };
        l.mods.push(own.clone());
        let short = encode_short(&l);
        assert!(short.len() < 2000, "{}", short.len());
        for text in [
            format!("https://aviary.at/open/?list={short}"),
            format!("aviary://list/{short}"),
            format!("{CODE_PREFIX}{short}"),
        ] {
            let back = decode(&text).unwrap();
            assert_eq!((&back.name, &back.build), (&l.name, &l.build));
            assert_eq!(back.mods.len(), 101);
            assert_eq!(back.mods[7].id, l.mods[7].id);
            assert_eq!(back.mods[7].source, SharedSource::Official);
            // Mods from elsewhere keep everything, as the player's own mod list may not know them.
            assert_eq!(back.mods[100], own);
        }
        // Damaged, cut off, or from a later version.
        assert!(decode(&format!("{CODE_PREFIX}{}", &short[..short.len() / 2])).is_err());
        assert!(decode(&format!("{CODE_PREFIX}z2AAAA")).is_err());
        let newer = decode(&format!("{CODE_PREFIX}z3AAAA")).unwrap_err();
        assert!(newer.to_string().contains("newer aVIary"), "{newer}");
    }

    #[test]
    fn a_published_short_link_keeps_working() {
        // Posted under a video: this format can never change.
        let l = decode(concat!(
            "https://aviary.at/open/?list=z2eNotjTFOxUAMRK-ych1fIB1QIDqKDw2icBIna-GsF-_mRwhxd",
            "-QP3czozcw3FBjhkjm9aJedOqfHy116fUrPD-n-EF1ggAlGUPIKAxiMb0CbSEM-ajYXggG22jAfgWbWu",
            "nMI2xnbydwx5H_SOlNgylZkIdyts7YIjBY8MztjoysHU2wV7ezxWrkgqaKUzi7mUXFaxKLDGs46dSkbf",
            "h4yf8QGDNDM_QttXWW-7VzJhSZlPJl6_osEZ6uTSm031xjef34B7J1egw",
        ))
        .unwrap();
        assert_eq!(l.name, "The Ultimate GTA VI PC Build");
        assert_eq!(l.build, "larp");
        assert_eq!(l.mods.len(), 15);
        assert_eq!(l.mods[0].id, "agiis-euphoria");
        assert_eq!(l.mods[14].id, "vise");
    }

    #[test]
    fn a_short_code_cannot_unpack_without_limit() {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(b"{\"n\":\"").unwrap();
        z.write_all(&vec![b'a'; 50_000_000]).unwrap();
        z.write_all(b"\"}").unwrap();
        let code = B64.encode(z.finish().unwrap());
        assert!(decode(&format!("{CODE_PREFIX}{SHORT_PREFIX}{code}")).is_err());
    }
}
