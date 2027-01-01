//! Guesses install rules from an archive's file list. Used for mods from GitHub repos the user adds
//! and by `registry-tools draft`; a curator always checks the result for the official list.

use crate::archive::{Entry, is_executable};
use crate::model::InstallRule;

/// DLL names that must sit beside the game exe (proxy loaders and frameworks).
pub const PROXY_NAMES: [&str; 7] = [
    "xinput1_4.dll",
    "winmm.dll",
    "hid.dll",
    "dinput8.dll",
    "version.dll",
    "vicehook.dll",
    "vise_core.dll",
];

/// Files that belong next to the exe together with a proxy (framework config).
const BESIDE_EXE_FILES: [&str; 2] = ["vise.ini", "vicehook.ini"];

/// Folders a framework expects beside the exe.
const BESIDE_EXE_DIRS: [&str; 3] = ["plugins", "scripts", "packages"];

/// Folders in `mods` that VISE reads, always from the `mods` beside the exe: a build's own mods folder
/// can be somewhere else.
const VISE_MODS_DIRS: [&str; 2] = ["stream", "textures"];

/// Result of a guess: the rules and notes for the person checking it.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Guess {
    pub rules: Vec<InstallRule>,
    pub claims: Vec<String>,
    pub notes: Vec<String>,
    /// `true` when nothing loadable was found and a human has to decide.
    pub uncertain: bool,
}

fn is_loadable(path: &str) -> bool {
    let l = path.to_ascii_lowercase();
    l.ends_with(".dll") || l.ends_with(".asi")
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Strips one top-level folder that wraps everything (`Kerosene-1.0/...`).
/// A zip that only holds `mods/` or `plugins/` has no wrapper: that folder says where the files go.
fn common_top(entries: &[Entry]) -> Option<String> {
    let first = entries.first()?.path.split('/').next()?.to_string();
    if first.eq_ignore_ascii_case("mods")
        || BESIDE_EXE_DIRS
            .iter()
            .any(|d| first.eq_ignore_ascii_case(d))
    {
        return None;
    }
    if entries
        .iter()
        .all(|e| e.path.contains('/') && e.path.split('/').next() == Some(first.as_str()))
    {
        Some(format!("{first}/"))
    } else {
        None
    }
}

/// The rules for a `mods/` folder in the zip (`prefix`). One rule, unless it holds folders for VISE:
/// those go beside the exe, and every other folder and file gets a rule of its own.
fn mods_rules(entries: &[Entry], prefix: &str) -> Vec<InstallRule> {
    let rule = |from: String, to: String| InstallRule {
        from,
        to,
        program: false,
        web: false,
    };
    let for_vise = |dir: &str| VISE_MODS_DIRS.iter().any(|d| dir.eq_ignore_ascii_case(d));
    // What lies directly in `mods/`: a folder (`true`) or a file.
    let mut inside = std::collections::BTreeSet::new();
    for e in entries {
        if !e.path.to_lowercase().starts_with(&prefix.to_lowercase()) {
            continue;
        }
        let Some(rest) = e.path.get(prefix.len()..) else {
            continue;
        };
        match rest.split_once('/') {
            Some((dir, _)) => inside.insert((dir, true)),
            None => inside.insert((rest, false)),
        };
    }
    if !inside.iter().any(|(n, dir)| *dir && for_vise(n)) {
        return vec![rule(format!("{prefix}**"), "{mods}/".into())];
    }
    inside
        .into_iter()
        .filter(|(n, dir)| *dir || !is_executable(n))
        .map(|(n, dir)| match (dir, for_vise(n)) {
            (true, true) => rule(format!("{prefix}{n}/**"), format!("{{exe}}/mods/{n}/")),
            (true, false) => rule(format!("{prefix}{n}/**"), format!("{{mods}}/{n}/")),
            (false, _) => rule(format!("{prefix}{n}"), "{mods}/".into()),
        })
        .collect()
}

pub fn guess(entries: &[Entry]) -> Guess {
    let mut g = Guess::default();
    let top = common_top(entries).unwrap_or_default();
    let rel = |p: &str| p.strip_prefix(top.as_str()).unwrap_or(p).to_string();

    let mut handled = std::collections::HashSet::new();

    // 1. Proxy DLLs and framework files go beside the exe, wherever they are in the zip.
    for e in entries {
        let n = name_of(&e.path).to_ascii_lowercase();
        if PROXY_NAMES.contains(&n.as_str()) || BESIDE_EXE_FILES.contains(&n.as_str()) {
            let to = format!("{{exe}}/{}", name_of(&e.path));
            if PROXY_NAMES.contains(&n.as_str()) {
                g.claims.push(to.clone());
            }
            g.rules.push(InstallRule {
                from: e.path.clone(),
                to,
                program: false,
                web: false,
            });
            handled.insert(e.path.clone());
        }
    }

    // 2. A `mods/` folder in the zip maps onto the build's mods folder.
    let mods_prefix = format!("{top}mods/");
    if entries.iter().any(|e| {
        e.path
            .to_lowercase()
            .starts_with(&mods_prefix.to_lowercase())
            && !handled.contains(&e.path)
    }) {
        g.rules.extend(mods_rules(entries, &mods_prefix));
        for e in entries.iter().filter(|e| {
            e.path
                .to_lowercase()
                .starts_with(&mods_prefix.to_lowercase())
        }) {
            handled.insert(e.path.clone());
        }
    }

    // 3. Framework folders (VISE plugins, scripts and packages) go beside the exe.
    for dir in BESIDE_EXE_DIRS {
        let prefix = format!("{top}{dir}/");
        let hits: Vec<&Entry> = entries
            .iter()
            .filter(|e| {
                e.path.to_lowercase().starts_with(&prefix.to_lowercase())
                    && !handled.contains(&e.path)
            })
            .collect();
        if !hits.is_empty() {
            g.rules.push(InstallRule {
                from: format!("{prefix}**"),
                to: format!("{{exe}}/{dir}/"),
                program: false,
                web: false,
            });
            for h in hits {
                handled.insert(h.path.clone());
            }
        }
    }

    // 4. Remaining loadable files go into the mods folder, keeping one sub-folder level.
    for e in entries {
        if handled.contains(&e.path) || !is_loadable(&e.path) {
            continue;
        }
        g.rules.push(InstallRule {
            from: e.path.clone(),
            to: "{mods}/".into(),
            program: false,
            web: false,
        });
        handled.insert(e.path.clone());
        let r = rel(&e.path);
        if r.contains('/') {
            g.notes.push(format!(
                "'{}' was inside a folder; check that it should go straight into mods",
                e.path
            ));
        }
    }

    for e in entries {
        if is_executable(&e.path) {
            g.notes.push(format!(
                "'{}' is a program or script and is not installed",
                e.path
            ));
        }
    }
    if g.rules.is_empty() {
        g.uncertain = true;
        g.notes
            .push("no .dll or .asi files found: decide by hand where the files go".into());
    }
    g
}

/// Plugins larger than this are not looked into.
const MAX_LOOK_INSIDE: u64 = 64 * 1024 * 1024;

fn has(bytes: &[u8], word: &[u8]) -> bool {
    bytes
        .windows(word.len())
        .any(|w| w.eq_ignore_ascii_case(word))
}

/// What the plugins in a download say about themselves: VISE plugins export `VISE_Plugin...`
/// functions, ViceHook mods load `ViceHook.dll`.
#[derive(Default)]
struct Inside {
    vise: Vec<String>,
    vicehook: bool,
}

fn look_inside(entries: &[Entry], read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Inside {
    let mut out = Inside::default();
    for e in entries {
        if !is_loadable(&e.path)
            || PROXY_NAMES.contains(&name_of(&e.path).to_ascii_lowercase().as_str())
            || e.size > MAX_LOOK_INSIDE
        {
            continue;
        }
        let Some(b) = read(&e.path) else { continue };
        if has(&b, b"VISE_Plugin") {
            out.vise.push(e.path.clone());
        } else if has(&b, b"ViceHook.dll") {
            out.vicehook = true;
        }
    }
    out
}

/// A guess for a mod nobody wrote rules for, with the helpers it needs.
#[derive(Debug, Clone, Default)]
pub struct Placing {
    pub guess: Guess,
    /// Ids of helpers in the official list (`vise`, `vicehook`).
    pub needs: Vec<String>,
}

/// Like [`guess`], but looks inside the files as well (`read` gives a file of the download): a loose
/// VISE plugin goes to `plugins`, a loose Luau script to `scripts`, and a plugin's own settings file
/// comes along.
pub fn guess_files(entries: &[Entry], read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Placing {
    let mut g = guess(entries);
    let inside = look_inside(entries, read);
    let covered = |rules: &[InstallRule], p: &str| {
        rules.iter().any(|r| match r.from.strip_suffix("**") {
            Some(dir) => p.to_lowercase().starts_with(&dir.to_lowercase()),
            None => r.from.eq_ignore_ascii_case(p),
        })
    };
    let rule = |from: &str, to: String| InstallRule {
        from: from.into(),
        to,
        program: false,
        web: false,
    };
    for r in &mut g.rules {
        if inside.vise.contains(&r.from) && r.to == "{mods}/" {
            r.to = "{exe}/plugins/".into();
        }
    }
    let loose: Vec<InstallRule> = g
        .rules
        .iter()
        .filter(|r| is_loadable(&r.from) && r.to.ends_with('/'))
        .cloned()
        .collect();
    for r in loose {
        let stem = &r.from[..r.from.len() - 4];
        for e in entries {
            let own = [".ini", ".toml"]
                .iter()
                .any(|x| e.path.eq_ignore_ascii_case(&format!("{stem}{x}")));
            if own && !covered(&g.rules, &e.path) {
                g.rules.push(rule(&e.path, r.to.clone()));
            }
        }
    }
    let top = common_top(entries).unwrap_or_default();
    for e in entries {
        if e.path.to_lowercase().ends_with(".luau") && !covered(&g.rules, &e.path) {
            let rel = e.path.strip_prefix(top.as_str()).unwrap_or(&e.path);
            let dir = &rel[..rel.len() - name_of(rel).len()];
            g.rules
                .push(rule(&e.path, format!("{{exe}}/scripts/{dir}")));
        }
    }
    g.uncertain = g.rules.is_empty();
    let needs = needs_of(entries, &g.rules, &inside);
    Placing { guess: g, needs }
}

/// The helpers a mod needs, unless its download brings them.
fn needs_of(entries: &[Entry], rules: &[InstallRule], inside: &Inside) -> Vec<String> {
    let brings = |n: &str| {
        entries
            .iter()
            .any(|e| name_of(&e.path).eq_ignore_ascii_case(n))
    };
    let for_vise = !inside.vise.is_empty()
        || rules.iter().any(|r| {
            let to = r.to.to_lowercase();
            ["scripts", "plugins", "packages", "mods"]
                .iter()
                .any(|d| to.starts_with(&format!("{{exe}}/{d}/")))
        });
    // VISE runs ViceHook mods as well.
    if for_vise {
        return if brings("vise_core.dll") {
            vec![]
        } else {
            vec!["vise".into()]
        };
    }
    if inside.vicehook && !brings("vicehook.dll") {
        return vec!["vicehook".into()];
    }
    vec![]
}

/// Where the player says a mod's files go, for a download that does not show it itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    Mods,
    Plugins,
    Scripts,
}

impl Place {
    pub fn token(self) -> &'static str {
        match self {
            Place::Mods => "{mods}/",
            Place::Plugins => "{exe}/plugins/",
            Place::Scripts => "{exe}/scripts/",
        }
    }
}

/// Every file of the download into one folder, keeping its sub-folders. Read-me files and licences
/// at the top stay out: two mods with a `README.md` would be in each other's way.
pub fn place_files(
    entries: &[Entry],
    place: Place,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Placing {
    let top = common_top(entries).unwrap_or_default();
    let mut g = Guess::default();
    let mut dirs = std::collections::BTreeSet::new();
    for e in entries {
        let rel = e.path.strip_prefix(top.as_str()).unwrap_or(&e.path);
        if let Some((dir, _)) = rel.split_once('/') {
            if !is_executable(&e.path) && dirs.insert(dir.to_string()) {
                g.rules.push(InstallRule {
                    from: format!("{top}{dir}/**"),
                    to: format!("{}{dir}/", place.token()),
                    program: false,
                    web: false,
                });
            }
            continue;
        }
        let l = rel.to_lowercase();
        if is_executable(&l)
            || l.ends_with(".md")
            || l.ends_with(".txt")
            || l.starts_with("license")
        {
            continue;
        }
        g.rules.push(InstallRule {
            from: e.path.clone(),
            to: place.token().into(),
            program: false,
            web: false,
        });
    }
    g.uncertain = g.rules.is_empty();
    let needs = needs_of(entries, &g.rules, &look_inside(entries, read));
    Placing { guess: g, needs }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reads(files: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<Vec<u8>> {
        |p| {
            files
                .iter()
                .find(|f| f.0 == p)
                .map(|f| f.1.as_bytes().to_vec())
        }
    }

    fn to<'a>(p: &'a Placing, from: &str) -> &'a str {
        p.guess
            .rules
            .iter()
            .find(|r| r.from == from)
            .map_or("", |r| r.to.as_str())
    }

    #[test]
    fn a_loose_plugin_goes_where_its_loader_looks() {
        let files = [
            e("Cam-1.0/cam.asi"),
            e("Cam-1.0/cam.ini"),
            e("Cam-1.0/x.ini"),
        ];
        let p = guess_files(
            &files,
            &reads(&[("Cam-1.0/cam.asi", "..VISE_PluginInit..")]),
        );
        assert_eq!(to(&p, "Cam-1.0/cam.asi"), "{exe}/plugins/");
        assert_eq!(to(&p, "Cam-1.0/cam.ini"), "{exe}/plugins/");
        assert_eq!(to(&p, "Cam-1.0/x.ini"), "");
        assert_eq!(p.needs, ["vise"]);

        let p = guess_files(&files, &reads(&[("Cam-1.0/cam.asi", "..vicehook.DLL..")]));
        assert_eq!(to(&p, "Cam-1.0/cam.asi"), "{mods}/");
        assert_eq!(p.needs, ["vicehook"]);
    }

    #[test]
    fn loose_scripts_keep_their_folders_and_need_vise() {
        let p = guess_files(
            &[e("My/a.luau"), e("My/lib/b.luau"), e("My/README.md")],
            &|_| None,
        );
        assert_eq!(to(&p, "My/a.luau"), "{exe}/scripts/");
        assert_eq!(to(&p, "My/lib/b.luau"), "{exe}/scripts/lib/");
        assert_eq!(p.needs, ["vise"]);
        assert!(!p.guess.uncertain);
    }

    #[test]
    fn a_helper_in_the_download_is_not_asked_for_again() {
        let p = guess_files(
            &[e("ViceHook.dll"), e("mods/a.asi")],
            &reads(&[("mods/a.asi", "ViceHook.dll")]),
        );
        assert!(p.needs.is_empty());
    }

    #[test]
    fn a_zip_that_only_holds_a_known_folder_keeps_it() {
        let g = guess(&[e("mods/a.asi"), e("mods/a/data.bin")]);
        assert_eq!(g.rules.len(), 1);
        assert_eq!(g.rules[0].from, "mods/**");
        let g = guess(&[e("scripts/a.luau")]);
        assert_eq!(g.rules[0].to, "{exe}/scripts/");
    }

    #[test]
    fn a_place_the_player_picked_takes_everything_but_read_me_files_and_programs() {
        let p = place_files(
            &[
                e("M/a.bin"),
                e("M/README.md"),
                e("M/setup.exe"),
                e("M/data/b.bin"),
            ],
            Place::Plugins,
            &|_| None,
        );
        let from: Vec<_> = p.guess.rules.iter().map(|r| r.from.as_str()).collect();
        assert_eq!(from, ["M/a.bin", "M/data/**"]);
        assert_eq!(to(&p, "M/data/**"), "{exe}/plugins/data/");
    }

    #[test]
    fn a_vise_package_stays_whole_and_its_stream_files_go_beside_the_exe() {
        // Superhuman 1.0.0 (#112).
        let p = guess_files(
            &[
                e("mods/stream/addon/cpw_back.zcd"),
                e("packages/control_powers/vise.mod.json"),
                e("packages/control_powers/assets/soft/beam.wav"),
                e("packages/control_powers/scripts/main.luau"),
                e("README.txt"),
            ],
            &|_| None,
        );
        assert_eq!(p.guess.rules.len(), 2);
        assert_eq!(to(&p, "packages/**"), "{exe}/packages/");
        assert_eq!(to(&p, "mods/stream/**"), "{exe}/mods/stream/");
        assert_eq!(p.needs, ["vise"]);
        let g = guess(&[e("packages/a/vise.mod.json"), e("packages/a/b.luau")]);
        assert_eq!(g.rules[0].from, "packages/**");
    }

    #[test]
    fn other_files_beside_stream_files_still_go_to_the_mods_folder() {
        let g = guess(&[
            e("M/mods/Stream/a.zft"),
            e("M/mods/Cars/b.dat"),
            e("M/mods/Cars.asi"),
            e("M/mods/setup.bat"),
        ]);
        let got: Vec<_> = g
            .rules
            .iter()
            .map(|r| (r.from.as_str(), r.to.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("M/mods/Cars/**", "{mods}/Cars/"),
                ("M/mods/Cars.asi", "{mods}/"),
                ("M/mods/Stream/**", "{exe}/mods/Stream/"),
            ]
        );
    }

    fn e(p: &str) -> Entry {
        Entry {
            path: p.into(),
            size: 1,
        }
    }

    #[test]
    fn kerosene_like() {
        let g = guess(&[
            e("bin/xinput1_4.dll"),
            e("mods/Kerosene/kerosene.asi"),
            e("README.md"),
            e("install.bat"),
        ]);
        assert!(g.rules.contains(&InstallRule {
            from: "bin/xinput1_4.dll".into(),
            to: "{exe}/xinput1_4.dll".into(),
            program: false,
            web: false,
        }));
        assert!(g.rules.contains(&InstallRule {
            from: "mods/**".into(),
            to: "{mods}/".into(),
            program: false,
            web: false,
        }));
        assert_eq!(g.claims, vec!["{exe}/xinput1_4.dll"]);
        assert!(g.notes.iter().any(|n| n.contains("install.bat")));
    }

    #[test]
    fn vise_like_with_top_folder() {
        let g = guess(&[
            e("VISE/xinput1_4.dll"),
            e("VISE/vise_core.dll"),
            e("VISE/vise.ini"),
            e("VISE/plugins/a.dll"),
        ]);
        assert!(g.rules.iter().any(|r| r.to == "{exe}/vise.ini"));
        assert!(
            g.rules
                .iter()
                .any(|r| r.from == "VISE/plugins/**" && r.to == "{exe}/plugins/")
        );
    }

    #[test]
    fn loose_asi() {
        let g = guess(&[e("camera.asi"), e("camera.ini")]);
        assert_eq!(
            g.rules,
            vec![InstallRule {
                from: "camera.asi".into(),
                to: "{mods}/".into(),
                program: false,
                web: false,
            }]
        );
    }

    #[test]
    fn nothing_loadable() {
        assert!(guess(&[e("readme.txt")]).uncertain);
    }
}
