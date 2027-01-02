//! Registry data model: `builds.json`, `mods/<id>.json` and the signed `index.json` built from them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Current schema version of every registry file.
pub const SCHEMA: u32 = 1;

/// `builds.json`: the game builds aVIary knows how to put mods into.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BuildsFile {
    pub schema: u32,
    pub builds: Vec<BuildDef>,
}

/// One kind of build (LarpCity, VODKA, ...).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BuildDef {
    pub id: String,
    pub name: String,
    /// Executable names that identify this build, e.g. `larp.exe`. `*` and `?` match a family of
    /// forks by name (`vodka*.exe`), and `!` patterns exclude names (`!*launcher*.exe`). An exact
    /// name in any build wins over a pattern.
    pub exe: Vec<String>,
    /// Folders the build loads mods from. Tokens: `{exe}`, `{root}`, `{localappdata}`.
    /// The first one is where aVIary puts mods (`{mods}` in install rules).
    pub mods_dirs: Vec<String>,
    /// Builds of one family (forks of the same runner, e.g. `larp`) load mods the same way: a mod that
    /// works on one should work on the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    /// Process names to look for before changing anything ("close the game first").
    #[serde(default)]
    pub processes: Vec<String>,
    /// How to start the build, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play: Option<PlayDef>,
    /// Hints that tell forks sharing one exe name apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detect: Option<DetectHints>,
    /// A native build: the runner generates the game as a program of its own inside a folder of
    /// the build (`Game\native\darner.exe` beside `darner_native.dll`) and runs that. The folder
    /// is what aVIary treats as `{exe}` — files beside the game program go there — while the
    /// game folder stays `{root}` and the mods folders stay what `mods_dirs` says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<NativeDef>,
    /// `false` when the exe sits inside the game folder (Darner, VIctory): mods that need files beside
    /// the exe cannot be installed there, because aVIary never writes into the game folder.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub exe_files: bool,
    /// Environment variable that turns the build's mod loader off, informational.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_mods_env: Option<String>,
    /// Id of the mod that makes this build load mods at all, for a build without a mod loader of its own
    /// (cnf and cnf-loader). Every other mod on this build needs it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loader: Option<String>,
    /// Folders the build's own launcher installs it in, outside the places aVIary looks anyway
    /// (`{localappdata}/VIctorySuspect/versions`): the scan for games looks there too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub search: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlayDef {
    /// `file`: open the file at `path` (a launcher or a script next to the build).
    pub kind: String,
    pub path: String,
    /// Not when this file is there: the build's own launcher manages this copy and starts it with
    /// settings and saves of its own, which a start of `path` would not find.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unless: Option<String>,
}

/// The folder a native build generates its game program into.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct NativeDef {
    /// Folder below the game folder, e.g. `native`.
    pub dir: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DetectHints {
    /// Files that must exist, relative to the exe folder.
    #[serde(default)]
    pub files_near_exe: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    /// A text file that names the fork.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker: Option<Marker>,
}

/// A text file of the build whose first lines contain `text` (case-insensitive).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Marker {
    /// Tokens: `{exe}`, `{root}`.
    pub path: String,
    pub text: String,
}

/// Localised text: `{ "en": "...", "nl": "..." }`. English is required.
pub type Text = BTreeMap<String, String>;

/// Returns the text in `lang`, falling back to English and then to any language.
pub fn localized<'a>(text: &'a Text, lang: &str) -> &'a str {
    text.get(lang)
        .or_else(|| text.get("en"))
        .or_else(|| text.values().next())
        .map(String::as_str)
        .unwrap_or("")
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ModKind {
    #[default]
    Mod,
    /// A helper program other mods need (VISE, ViceHook).
    Framework,
}

/// `mods/<id>.json`: one mod with all its versions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModEntry {
    pub schema: u32,
    pub id: String,
    pub name: String,
    pub author: String,
    pub homepage: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub kind: ModKind,
    #[serde(default)]
    pub category: Vec<String>,
    pub summary: Text,
    #[serde(default)]
    pub description: Text,
    #[serde(default)]
    pub how_to_use: Text,
    #[serde(default)]
    pub images: Vec<String>,
    #[serde(default)]
    pub claims: Claims,
    #[serde(default)]
    pub requires: Vec<Requirement>,
    #[serde(default)]
    pub conflicts: Vec<String>,
    /// Ids of mods that add to this one (more interiors). They are installed along with it, each as a mod
    /// of its own that can be switched off or removed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
    /// Ids of older mods this one takes the place of (two packs of homes that became one). Who has one
    /// of those gets this mod with the next update, and the old one goes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replaces: Vec<String>,
    pub versions: Vec<ModVersion>,
    /// Filled in by CI when building the index: total GitHub downloads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<u64>,
    /// Filled in by CI: when the mod's repo was created (trust panel).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_created: Option<String>,
    /// Filled in by CI: GitHub stars and forks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stars: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forks: Option<u64>,
    /// For mods not on GitHub: numbers from the site they live on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_stats: Option<ExternalStats>,
}

impl ModEntry {
    /// The newest version that is still downloadable, by semver where possible, else by release date.
    pub fn latest(&self) -> Option<&ModVersion> {
        self.versions.iter().filter(|v| v.available).max_by(|a, b| {
            compare_versions(&a.version, &b.version).then(a.released.cmp(&b.released))
        })
    }

    pub fn version(&self, version: &str) -> Option<&ModVersion> {
        self.versions.iter().find(|v| v.version == version)
    }
}

/// Compares two version strings: semver when both parse (a leading `v` is ignored), else plain text.
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |s: &str| semver::Version::parse(s.trim_start_matches('v')).ok();
    match (parse(a), parse(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ => natural_cmp(a.trim_start_matches('v'), b.trim_start_matches('v')),
    }
}

/// Text order with numbers compared as numbers: p11.99 < p11.187, 0.8 < 0.8.5.
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    fn runs(s: &str) -> Vec<(bool, &str)> {
        let mut out = vec![];
        let mut start = 0;
        let bytes = s.as_bytes();
        for i in 1..=bytes.len() {
            if i == bytes.len() || bytes[i].is_ascii_digit() != bytes[start].is_ascii_digit() {
                out.push((bytes[start].is_ascii_digit(), &s[start..i]));
                start = i;
            }
        }
        out
    }
    let (x, y) = (runs(a), runs(b));
    for (p, q) in x.iter().zip(y.iter()) {
        let o = match (p, q) {
            ((true, p), (true, q)) => {
                let (p, q) = (p.trim_start_matches('0'), q.trim_start_matches('0'));
                p.len().cmp(&q.len()).then_with(|| p.cmp(q))
            }
            ((_, p), (_, q)) => p.cmp(q),
        };
        if o != std::cmp::Ordering::Equal {
            return o;
        }
    }
    x.len().cmp(&y.len())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Claims {
    /// Files only one enabled mod may own, e.g. `{exe}/xinput1_4.dll`.
    #[serde(default)]
    pub files: Vec<String>,
    /// Keys the mod uses; overlap is only a warning.
    #[serde(default)]
    pub hotkeys: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Requirement {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum BuildStatus {
    Works,
    Untested,
    Broken,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModVersion {
    pub version: String,
    #[serde(default)]
    pub released: String,
    pub asset: Asset,
    /// Other files of the same release, tried in turn when aVIary cannot work out where the files of
    /// `asset` go. Only filled for mods added from a GitHub link; list entries have rules instead.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fallback_assets: Vec<Asset>,
    #[serde(default)]
    pub builds: BTreeMap<String, BuildStatus>,
    pub install: Vec<InstallRule>,
    #[serde(default)]
    pub keep_on_update: Vec<String>,
    /// Files the mod replaces by itself with a newer version: not what aVIary placed, and still fine.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub self_updates: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub launch: Vec<Launch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installer: Option<Installer>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ini: Vec<IniSetting>,
    /// Optional parts the user can add once the mod is in (e.g. local voices).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extras: Vec<Extra>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<Review>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changelog: Option<Text>,
    /// Helpers this version brings its own copy of (VISE brings a ViceHook of its own).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provides: Vec<Provide>,
    /// `false` once CI finds the download link dead. Versions are never removed.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub available: bool,
}

impl ModVersion {
    /// Status for a build; builds that are not listed count as untested.
    pub fn status_for(&self, build_id: &str) -> BuildStatus {
        self.builds
            .get(build_id)
            .copied()
            .unwrap_or(BuildStatus::Untested)
    }
}

fn yes() -> bool {
    true
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_true(b: &bool) -> bool {
    *b
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Asset {
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

/// A helper a version brings its own copy of. While a mod with it is on, mods that need that helper
/// run on this copy: their files for `{mods}` go to `plugins` instead, and the helper itself stays off.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Provide {
    /// Id of the helper, e.g. `vicehook`.
    pub id: String,
    /// The helper's version this copy matches, checked against a mod's `min`.
    pub version: String,
    /// The folder this copy loads the helper's plugins from, e.g. `{exe}/plugins/`.
    pub plugins: String,
    /// Folders that move instead, for a copy that loads the helper's mods from somewhere else
    /// altogether. BBC Mods' BBCVIHook runs VISE mods: their `{exe}/plugins/` and `{exe}/scripts/`
    /// go to `{mods}/BBCVIHook/plugins/` and `{mods}/BBCVIHook/scripts/`. Empty: the mod's files in
    /// `{mods}` move to `plugins`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moves: Vec<Move>,
}

/// One folder of a mod that moves onto a copy of a helper (`from`) and where it goes (`to`). Both
/// are token folders ending in `/`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Move {
    pub from: String,
    pub to: String,
}

/// Where files from the zip go. `from` is a path or glob inside the zip, `to` starts with `{exe}` or `{mods}`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstallRule {
    pub from: String,
    pub to: String,
    /// The rule may place programs (`.exe` only; never scripts). Set by a curator, never guessed.
    #[serde(default, skip_serializing_if = "is_false")]
    pub program: bool,
    /// The rule may also place `.js` files: the scripts of a web page a mod shows in its own window,
    /// such as a phone app (`index.html` with its `phone.js`). Never other scripts or programs. Set by
    /// a curator, never guessed. aVIary before 0.1.11 skips such files.
    #[serde(default, skip_serializing_if = "is_false")]
    pub web: bool,
}

/// A program of the mod that aVIary can start with a button, once it is placed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Launch {
    /// Path inside the archive; a `program` rule must place it.
    pub from: String,
    /// Button text, e.g. `{ "en": "Open VI-MP" }`.
    pub label: Text,
}

/// A mod that only its own installer can put in place. aVIary downloads and checks it, starts it,
/// and starts it again to take the mod out. Used only when the files cannot be placed directly.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Installer {
    /// The installer inside the download (for a single-file download: its file name).
    pub file: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub install_args: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uninstall_args: Vec<String>,
    /// What to press in the installer to take the mod out, when it has no uninstall switch.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub uninstall_help: Text,
    /// Files that are there while the mod is in and gone once it is out, e.g. `{mods}/mod-state.json`
    /// (one of them is enough). aVIary looks for them after the installer closes; without them it asks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub placed: Vec<String>,
}

/// One `key = value` a mod needs in an ini file of another mod (e.g. `vise.ini`). Set when the mod
/// is switched on, put back when it is switched off or removed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IniSetting {
    /// Token path of the ini file, e.g. `{exe}/vise.ini`.
    pub file: String,
    #[serde(default)]
    pub section: String,
    pub key: String,
    pub value: String,
}

/// An optional part of a mod that aVIary sets up on request once the mod is in, such as a local voice
/// service: a Python runtime with packages, some downloaded files and a few ini values. aVIary does
/// every step itself from what this entry lists (pinned packages with their hashes, files with their
/// hashes); it never runs a script from the mod. It lives in aVIary's data folder, not in the build.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Extra {
    /// Short id, unique within the version, e.g. `local-voices`.
    pub id: String,
    pub label: Text,
    /// What it adds and what it needs (graphics card, disk space), shown before it starts.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub about: Text,
    /// Disk space it takes once set up, in MB. aVIary does not start with less free space than this.
    pub disk_mb: u64,
    /// Files of the installed mod copied into the extra's folder (e.g. the service's script).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub copy: Vec<ExtraCopy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub python: Option<PythonEnv>,
    /// Files downloaded into the extra's folder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ExtraFile>,
    /// ini values set once it is set up; `{extra}` in a value is the extra's folder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ini: Vec<IniSetting>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtraCopy {
    /// Token path of a file the mod placed, e.g. `{mods}/LeonidaVoices/service/server.py`.
    pub from: String,
    /// Path inside the extra's folder.
    pub to: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtraFile {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    /// Path inside the extra's folder.
    pub to: String,
}

/// A Python environment made with uv: a managed Python of `version` and pinned packages.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PythonEnv {
    /// e.g. `3.12`.
    pub version: String,
    /// Folder of the environment inside the extra's folder.
    #[serde(default = "default_venv")]
    pub venv: String,
    /// Installed in order; each from its own package index.
    pub groups: Vec<PackageGroup>,
}

fn default_venv() -> String {
    "venv".into()
}

/// Packages from one index. Every line is `name==version --hash=sha256:<hex>` (one or more hashes):
/// the full, resolved list, installed without resolving anything else and without building.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PackageGroup {
    pub index: String,
    pub packages: Vec<String>,
}

/// Package indexes an extra may use.
pub const PACKAGE_INDEXES: &[&str] = &[
    "https://pypi.org/simple",
    "https://download.pytorch.org/whl/",
];

/// Popularity numbers from a site other than GitHub, filled in by a curator.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExternalStats {
    /// Site name as shown, e.g. "Nexus Mods".
    pub site: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<u64>,
    /// Likes, endorsements or upvotes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub likes: Option<u64>,
    /// Date the numbers were read (YYYY-MM-DD).
    pub checked: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Review {
    pub by: String,
    pub on: String,
    #[serde(default)]
    pub notes: String,
}

/// `index.json`: everything the app needs in one signed file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Index {
    pub schema: u32,
    pub generated: String,
    pub builds: Vec<BuildDef>,
    pub mods: Vec<ModEntry>,
}

#[cfg(test)]
mod version_order {
    use super::compare_versions as c;
    use std::cmp::Ordering::*;

    #[test]
    fn numbers_inside_text_compare_as_numbers() {
        assert_eq!(c("p11.99", "p11.187"), Less);
        assert_eq!(c("0.8", "0.8.5"), Less);
        assert_eq!(c("alpha-2.2", "alpha-2.10"), Less);
        assert_eq!(c("v1.2.0", "1.10.0"), Less);
        assert_eq!(c("2.1", "2.0.91"), Greater);
        assert_eq!(c("1.0.0-alpha", "1.0.0"), Less);
    }
}
