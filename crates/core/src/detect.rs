//! Finding game builds on the PC: a quick scan of the usual places, or a folder the user picks.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::config::build_root;
use crate::model::BuildDef;
use crate::paths::expand_build_template;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Detected {
    pub build_id: String,
    pub build_name: String,
    pub exe: PathBuf,
    pub label: String,
    pub has_mods_dir: bool,
}

/// Folder names never worth descending into.
const SKIP: [&str; 14] = [
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
    "$recycle.bin",
    "system volume information",
    "appdata",
    "node_modules",
    ".git",
    "target",
    "msocache",
    "recovery",
    "$windows.~bt",
    "perflogs",
];

/// Where the quick scan looks.
pub fn default_scan_roots(builds: &[BuildDef]) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    // Launchers that install their build in AppData (one folder per version) come first: they
    // are small and the drive scan may run out of time before it gets there.
    for b in builds {
        for s in &b.search {
            let p = expand_build_template(s, Path::new(""), Path::new(""));
            if p.is_absolute() && p.is_dir() && !roots.contains(&p) {
                roots.push(p);
            }
        }
    }
    if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        for d in ["Desktop", "Downloads", "Documents", "Games"] {
            roots.push(home.join(d));
        }
    }
    for letter in b'C'..=b'Z' {
        let drive = PathBuf::from(format!("{}:\\", letter as char));
        if drive.exists() {
            roots.push(drive.join("Games"));
            roots.push(drive);
        }
    }
    roots
}

/// Scans `roots` up to `max_depth` folders deep (files inside the deepest folder count) for exe names from `builds`. Stops when `stop` is set or
/// after `budget`. `progress` gets each folder as it is visited.
pub fn scan(
    roots: &[PathBuf],
    builds: &[BuildDef],
    max_depth: usize,
    budget: Duration,
    stop: &AtomicBool,
    progress: &dyn Fn(&Path),
) -> Vec<Detected> {
    let started = Instant::now();
    let mut found: Vec<Detected> = Vec::new();
    let mut seen_dirs = std::collections::HashSet::new();
    for root in roots {
        let walker = walkdir::WalkDir::new(root)
            // `max_depth` counts folders; the exe inside the deepest folder is one level further.
            .max_depth(max_depth + 1)
            .follow_links(false)
            .into_iter();
        let mut it = walker.filter_entry(|e| {
            !(e.file_type().is_dir()
                && e.depth() > 0
                && SKIP.contains(&e.file_name().to_string_lossy().to_lowercase().as_str()))
        });
        while let Some(entry) = it.next() {
            if stop.load(Ordering::Relaxed) || started.elapsed() > budget {
                return found;
            }
            let Ok(entry) = entry else { continue };
            if entry.file_type().is_dir() {
                if !seen_dirs.insert(entry.path().to_string_lossy().to_lowercase()) {
                    it.skip_current_dir();
                    continue;
                }
                progress(entry.path());
                continue;
            }
            if let Some(d) = identify(entry.path(), builds)
                && !found
                    .iter()
                    .any(|f| f.exe.as_os_str().eq_ignore_ascii_case(d.exe.as_os_str()))
            {
                found.push(d);
            }
        }
    }
    found
}

/// How a file name relates to a build's `exe` list.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ExeMatch {
    /// The name is listed as is.
    Exact,
    /// The name fits a family pattern (`vodka*.exe`): a fork that renamed the exe.
    Pattern,
    /// Not this build (or excluded by a `!` pattern).
    None,
}

fn pattern_matches(pattern: &str, name_lower: &str) -> bool {
    globset::GlobBuilder::new(&pattern.to_lowercase())
        .literal_separator(true)
        .build()
        .map(|g| g.compile_matcher().is_match(name_lower))
        .unwrap_or(false)
}

fn exe_match(build: &BuildDef, name_lower: &str) -> ExeMatch {
    // `!` patterns exclude names, e.g. the launcher a fork ships beside its game exe.
    let excluded = build
        .exe
        .iter()
        .filter_map(|p| p.strip_prefix('!'))
        .any(|neg| pattern_matches(neg, name_lower));
    if excluded {
        return ExeMatch::None;
    }
    let mut hit = ExeMatch::None;
    for p in &build.exe {
        if p.starts_with('!') {
            continue;
        }
        if p.eq_ignore_ascii_case(name_lower) {
            return ExeMatch::Exact;
        }
        if p.contains(['*', '?']) && pattern_matches(p, name_lower) {
            hit = ExeMatch::Pattern;
        }
    }
    hit
}

/// Whether the folder of `path` holds a program some build lists by its exact name.
fn beside_known_exe(path: &Path, builds: &[BuildDef]) -> bool {
    let Some(dir) = path.parent() else {
        return false;
    };
    builds
        .iter()
        .flat_map(|b| &b.exe)
        .filter(|e| !e.contains(['*', '?', '!']))
        .any(|e| dir.join(e).is_file())
}

/// Whether `dir` holds the program of a native build with this exe name in its native folder:
/// then the exe of that name in `dir` itself is only the launcher of that program.
fn is_native_launcher(dir: &Path, name_lower: &str, builds: &[BuildDef]) -> bool {
    builds
        .iter()
        .filter_map(|b| b.native.as_ref().map(|n| (b, n)))
        .any(|(b, n)| {
            exe_match(b, name_lower) != ExeMatch::None
                && dir.join(&n.dir).join(name_lower).is_file()
        })
}

/// Recognises a file as a build exe.
pub fn identify(path: &Path, builds: &[BuildDef]) -> Option<Detected> {
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    // Exact names win over a family pattern: Vodka Continued is its own build, not just another VODKA.
    let mut same_exe: Vec<&BuildDef> = builds
        .iter()
        .filter(|b| exe_match(b, &name) == ExeMatch::Exact)
        .collect();
    if same_exe.is_empty() {
        same_exe = builds
            .iter()
            .filter(|b| exe_match(b, &name) == ExeMatch::Pattern)
            .collect();
        // Another program next to one we know by name (a second copy, a tool) is not one more game.
        if !same_exe.is_empty() && beside_known_exe(path, builds) {
            return None;
        }
    }
    if same_exe.is_empty() {
        return None;
    }
    if !path.is_file() {
        return None;
    }
    let exe_dir = path.parent()?;
    // Forks share an exe name: a build whose hints match wins over one without hints.
    let mut plain = None;
    let mut hinted = None;
    for b in same_exe {
        match hints_match(b, exe_dir) {
            Some(true) => hinted = hinted.or(Some(b)),
            Some(false) => {}
            None => plain = plain.or(Some(b)),
        }
    }
    let build = hinted.or(plain)?;
    // A build's exe at the game folder root is only the launcher of its native program when
    // that program lives below it (Darner Classic and Darner Native both call it darner.exe).
    if build.native.is_none() && is_native_launcher(exe_dir, &name, builds) {
        return None;
    }
    Some(Detected {
        build_id: build.id.clone(),
        build_name: build.name.clone(),
        exe: path.to_path_buf(),
        label: label_for(path, build),
        has_mods_dir: exe_dir.join("mods").is_dir(),
    })
}

/// Whether the build's hints fit this folder; `None` when it has none.
fn hints_match(build: &BuildDef, exe_dir: &Path) -> Option<bool> {
    let h = build.detect.as_ref()?;
    if h.files_near_exe.is_empty() && h.marker.is_none() {
        return None;
    }
    let files = h.files_near_exe.iter().all(|f| exe_dir.join(f).is_file());
    let marker = h.marker.as_ref().is_none_or(|m| {
        let path = expand_build_template(&m.path, exe_dir, &build_root(exe_dir));
        file_start(&path).is_some_and(|s| s.contains(&m.text.to_lowercase()))
    });
    Some(files && marker)
}

/// The first 512 bytes of a text file, in lower case.
fn file_start(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(512)
        .read_to_end(&mut buf)
        .ok()?;
    Some(String::from_utf8_lossy(&buf).to_lowercase())
}

/// "LarpCeption (LarpCity)", or just "VODKA" when the folder is named after the build.
pub fn label_for(exe: &Path, build: &BuildDef) -> String {
    let exe_dir = exe.parent().unwrap_or(Path::new(""));
    let mut dir = build_root(exe_dir);
    // A build compiled from source: <name>\target\release\x.exe → <name>.
    let comps: Vec<String> = dir
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect();
    if comps.len() >= 2 && comps[comps.len() - 1] == "release" && comps[comps.len() - 2] == "target"
    {
        dir = dir
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or(dir);
    }
    let folder = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let simple = |s: &str| s.to_lowercase().replace(['-', '_', ' '], "");
    if folder.is_empty()
        || simple(&folder).contains(&simple(&build.name))
        || simple(&build.name).contains(&simple(&folder))
    {
        if folder.is_empty() {
            build.name.clone()
        } else {
            folder
        }
    } else {
        format!("{folder} ({})", build.name)
    }
}

/// Finds build exes in a folder the user picked: the folder itself, `bin`, a few levels down, or one up.
pub fn resolve_folder(folder: &Path, builds: &[BuildDef]) -> Vec<Detected> {
    let stop = AtomicBool::new(false);
    let mut roots = vec![folder.to_path_buf()];
    if let Some(parent) = folder.parent() {
        roots.push(parent.to_path_buf());
    }
    let mut found = scan(
        &roots[..1],
        builds,
        3,
        Duration::from_secs(10),
        &stop,
        &|_| {},
    );
    if found.is_empty() {
        // Also accept the exe folder's parent level (user picked `bin\..\something`).
        found = scan(
            &roots[1..],
            builds,
            1,
            Duration::from_secs(5),
            &stop,
            &|_| {},
        );
    }
    // An exe compiled from source sits in target\release, which the scan skips.
    for rel in ["target/release", "target/x86_64-pc-windows-msvc/release"] {
        if let Ok(rd) = std::fs::read_dir(folder.join(rel)) {
            for e in rd.flatten() {
                if let Some(d) = identify(&e.path(), builds)
                    && !found.iter().any(|f| f.exe == d.exe)
                {
                    found.push(d);
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::BuildsFile;
    use std::fs;

    fn builds() -> Vec<BuildDef> {
        serde_json::from_str::<BuildsFile>(crate::DEFAULT_BUILDS)
            .unwrap()
            .builds
    }

    #[test]
    fn labels() {
        let b = builds();
        let larp = b.iter().find(|x| x.id == "larpcity").unwrap();
        assert_eq!(
            label_for(Path::new("D:/G/LarpCeption/bin/larp.exe"), larp),
            "LarpCeption (LarpCity)"
        );
        let vodka = b.iter().find(|x| x.id == "vodka").unwrap();
        assert_eq!(
            label_for(Path::new("D:/G/vodka-win64/vodka.exe"), vodka),
            "vodka-win64"
        );
        assert_eq!(
            label_for(
                Path::new("C:/x/sources/vodka/target/release/vodka.exe"),
                vodka
            ),
            "vodka"
        );
    }

    #[test]
    fn scans_and_skips() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path();
        fs::create_dir_all(r.join("LarpCeption/bin")).unwrap();
        fs::write(r.join("LarpCeption/bin/larp.exe"), b"x").unwrap();
        fs::create_dir_all(r.join("src/target/release")).unwrap();
        fs::write(r.join("src/target/release/larp.exe"), b"x").unwrap();
        fs::create_dir_all(r.join("a/b/c/d/e")).unwrap();
        fs::write(r.join("a/b/c/d/e/vodka.exe"), b"x").unwrap();
        let stop = AtomicBool::new(false);
        let found = scan(
            &[r.to_path_buf()],
            &builds(),
            4,
            Duration::from_secs(10),
            &stop,
            &|_| {},
        );
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].build_id, "larpcity");
    }

    #[test]
    fn tells_forks_with_the_same_exe_apart() {
        let t = tempfile::tempdir().unwrap();
        // larp-more-better ships its own launcher beside bin: v0.6.2 with BUILD.txt next to it, 0.7.0
        // (renamed LarpMoreBetter) with BUILD.txt inside bin.
        let id = |name: &str, launcher: bool| {
            let r = t.path().join(name);
            fs::create_dir_all(r.join("bin")).unwrap();
            fs::write(r.join("bin/larp.exe"), b"x").unwrap();
            if launcher {
                fs::write(r.join("larp-launcher.exe"), b"x").unwrap();
            }
            identify(&r.join("bin/larp.exe"), &builds()).unwrap()
        };
        let lmb = id("renamed", true);
        assert_eq!(lmb.build_id, "larp-more-better");
        assert_eq!(lmb.label, "renamed (larp-more-better)");
        assert_eq!(id("other", false).build_id, "larpcity");
    }

    #[test]
    fn knows_the_popular_forks_by_their_release_layout() {
        // Each layout as the fork's own release zip unpacks (PortWatch's most tested builds).
        let t = tempfile::tempdir().unwrap();
        let cases: &[(&str, &[&str], &str, &str)] = &[
            // (folder, files, the exe aVIary should pick, build id)
            (
                "TEQUILA",
                &["launch.exe", "runner/bin/tequila.exe"],
                "runner/bin/tequila.exe",
                "tequila",
            ),
            (
                "yotikz",
                &["Yotikz.exe", "bin/yotikz.exe"],
                "bin/yotikz.exe",
                "yotikz",
            ),
            (
                "Kelvaroq",
                &["Kelvaroq.exe", "native/kelvaroq-engine.exe"],
                "native/kelvaroq-engine.exe",
                "kelvaroq",
            ),
            (
                "ReVIve",
                &["revive.exe", "revive-runtime.exe"],
                "revive-runtime.exe",
                "revive",
            ),
            (
                "Palmline",
                &["palmline.exe", "Palmline-Launcher/Palmline-Launcher.exe"],
                "palmline.exe",
                "palmline",
            ),
            (
                "limber",
                &["LimberDev.exe", "LimberDevLauncher.exe"],
                "LimberDev.exe",
                "limberdev",
            ),
            (
                "Hyperport",
                &["Hyperport.exe", "HyperportLauncher.exe"],
                "Hyperport.exe",
                "hyperport",
            ),
            (
                "VCRR",
                &["vcrr-launcher.exe", "bin/vcrr.exe"],
                "bin/vcrr.exe",
                "vcrr",
            ),
            (
                "Flint",
                &["Flint-Launcher.exe", "bin/flint-vi.exe"],
                "bin/flint-vi.exe",
                "flint-vi",
            ),
            (
                "VIvid",
                &["VIvid-launcher.exe", "bin/VIvid.exe"],
                "bin/VIvid.exe",
                "vivid",
            ),
            (
                "VDL",
                &["vdl-fsr.exe", "vdl-fsr-launcher.exe"],
                "vdl-fsr.exe",
                "vdl-fsr",
            ),
            (
                "MiamiVice",
                &["MiamiVice.exe", "MiamiViceRuntime.exe"],
                "MiamiViceRuntime.exe",
                "miamivice",
            ),
            ("ctavi", &["ctavi.exe"], "ctavi.exe", "ctavi"),
            (
                "VIgilante",
                &["vigilante.exe"],
                "vigilante.exe",
                "vigilante",
            ),
            ("Omega", &["omega.exe"], "omega.exe", "omega"),
            (
                "delphinium",
                &["delphinium.exe"],
                "delphinium.exe",
                "delphinium",
            ),
            (
                "Bandaid",
                &["Bandaid.exe", "bin/larp.exe"],
                "bin/larp.exe",
                "bandaid",
            ),
            (
                // Its launcher makes larp.exe out of the player's own game at the first start.
                "Anachronic-1.0.1",
                &["Anachronic.exe", "bin/hustler.exe", "bin/larp.exe"],
                "bin/larp.exe",
                "anachronic",
            ),
            (
                "VIctorySuspect",
                &["versions/v2.1.0/victory-suspect.exe"],
                "versions/v2.1.0/victory-suspect.exe",
                "victory-suspect",
            ),
            ("LarpCeption", &["bin/larp.exe"], "bin/larp.exe", "larpcity"),
            (
                "vodka-rdna",
                &["vodka.exe", "vodka-launcher.exe"],
                "vodka.exe",
                "vodka",
            ),
            (
                "vodka-continued",
                &["vodka-continued.exe", "vodka-continued-launcher.exe"],
                "vodka-continued.exe",
                "vodka-continued",
            ),
        ];
        for (folder, files, exe, id) in cases {
            let r = t.path().join(folder);
            for f in *files {
                let p = r.join(f);
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::write(&p, b"x").unwrap();
            }
            let found = resolve_folder(&r, &builds());
            assert_eq!(found.len(), 1, "{folder}: {found:?}");
            assert_eq!(found[0].build_id, *id, "{folder}");
            assert_eq!(found[0].exe, r.join(exe), "{folder}");
        }
    }

    #[test]
    fn darner_native_is_its_own_build() {
        let t = tempfile::tempdir().unwrap();
        // Darner has two modes. Classic runs Game\darner.exe. Native builds the game program
        // into Game\native\darner.exe (darner_native.dll beside it); the exe at the root is
        // only the launcher of that program then.
        let r = t.path().join("Game");
        fs::create_dir_all(r.join("native")).unwrap();
        fs::write(r.join("darner.exe"), b"x").unwrap();
        fs::write(r.join("native/darner.exe"), b"x").unwrap();
        fs::write(r.join("native/darner_native.dll"), b"x").unwrap();
        let found = resolve_folder(&r, &builds());
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].build_id, "darner-native");
        assert_eq!(found[0].exe, r.join("native/darner.exe"));
        assert_eq!(
            identify(&r.join("darner.exe"), &builds()),
            None,
            "the exe at the root is only the launcher of the native program"
        );
    }

    #[test]
    fn darner_stays_darner_without_the_native_folder() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path().join("Game");
        fs::create_dir_all(&r).unwrap();
        fs::write(r.join("darner.exe"), b"x").unwrap();
        let found = resolve_folder(&r, &builds());
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].build_id, "darner");
        let b = builds();
        let native = b.iter().find(|x| x.id == "darner-native").unwrap();
        assert_eq!(native.family.as_deref(), Some("victory"));
        assert!(
            native.exe_files,
            "files beside the generated program are allowed"
        );
        assert_eq!(
            native.mods_dirs.first().map(String::as_str),
            Some("{root}/mods")
        );
    }

    #[test]
    fn vodka_continued_plays_through_its_own_launcher_and_shares_vodka_mods() {
        let b = builds();
        let vc = b.iter().find(|x| x.id == "vodka-continued").unwrap();
        assert_eq!(vc.family.as_deref(), Some("larp"));
        assert_eq!(vc.exe, ["vodka-continued.exe"]);
        assert_eq!(vc.mods_dirs.first().map(String::as_str), Some("{exe}/mods"));
        assert_eq!(vc.no_mods_env.as_deref(), Some("LARP_NO_MODS"));
        assert!(
            vc.processes
                .iter()
                .any(|p| p == "vodka-continued-launcher.exe")
        );
        let play = vc.play.as_ref().unwrap();
        assert_eq!(play.path, "{exe}/vodka-continued-launcher.exe");
        // A mod confirmed on VODKA counts for Vodka Continued through the shared family.
        assert!(b.iter().any(|x| x.id == "vodka" && x.family == vc.family));
    }

    #[test]
    fn any_vodka_fork_is_recognised_by_the_family_pattern() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path().join("vodka-next");
        fs::create_dir_all(&r).unwrap();
        fs::write(r.join("vodka-next.exe"), b"x").unwrap();
        fs::write(r.join("vodka-next-launcher.exe"), b"x").unwrap();
        let found = resolve_folder(&r, &builds());
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].build_id, "vodka");
        assert_eq!(found[0].exe, r.join("vodka-next.exe"));
    }

    #[test]
    fn tools_and_second_copies_are_not_taken_for_a_vodka_fork() {
        let t = tempfile::tempdir().unwrap();
        // Tools named after VODKA, without a game next to them.
        let tools = t.path().join("tools");
        fs::create_dir_all(&tools).unwrap();
        for n in [
            "vodka-setup.exe",
            "VodkaManager.exe",
            "vodka-updater.exe",
            "vodka-uninstall.exe",
            "vodka-crash-handler.exe",
        ] {
            fs::write(tools.join(n), b"x").unwrap();
        }
        assert!(resolve_folder(&tools, &builds()).is_empty());
        // Next to the real program only that one counts.
        let game = t.path().join("game");
        fs::create_dir_all(&game).unwrap();
        for n in ["vodka.exe", "vodka-old.exe", "vodka-znver5.exe"] {
            fs::write(game.join(n), b"x").unwrap();
        }
        let found = resolve_folder(&game, &builds());
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].exe, game.join("vodka.exe"));
    }

    #[test]
    fn finds_victory_bogdy_versions_side_by_side() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path().join("bybogdy");
        for v in ["v2.6.0", "v2.7.0"] {
            let d = r.join("VIctoryBogdy").join(v);
            fs::create_dir_all(d.join("mods")).unwrap();
            fs::write(d.join("victory-amd.exe"), b"x").unwrap();
        }
        let found = resolve_folder(&r, &builds());
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found.iter().all(|f| f.build_id == "victory-bogdy"));
        let b = builds();
        let bogdy = b.iter().find(|x| x.id == "victory-bogdy").unwrap();
        // Its program has a folder of its own, outside the game folder: files beside it are fine (VISE).
        assert!(bogdy.exe_files);
    }

    #[test]
    fn resolves_picked_root_or_bin() {
        let t = tempfile::tempdir().unwrap();
        let r = t.path().join("MyLarp");
        fs::create_dir_all(r.join("bin")).unwrap();
        fs::write(r.join("bin/larp.exe"), b"x").unwrap();
        assert_eq!(resolve_folder(&r, &builds()).len(), 1);
        assert_eq!(resolve_folder(&r.join("bin"), &builds()).len(), 1);
    }
}
