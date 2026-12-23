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
const BESIDE_EXE_DIRS: [&str; 2] = ["plugins", "scripts"];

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
fn common_top(entries: &[Entry]) -> Option<String> {
    let first = entries.first()?.path.split('/').next()?.to_string();
    if entries
        .iter()
        .all(|e| e.path.contains('/') && e.path.split('/').next() == Some(first.as_str()))
    {
        Some(format!("{first}/"))
    } else {
        None
    }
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
        g.rules.push(InstallRule {
            from: format!("{mods_prefix}**"),
            to: "{mods}/".into(),
            program: false,
            web: false,
        });
        for e in entries.iter().filter(|e| {
            e.path
                .to_lowercase()
                .starts_with(&mods_prefix.to_lowercase())
        }) {
            handled.insert(e.path.clone());
        }
    }

    // 3. Framework folders (VISE plugins/scripts) go beside the exe.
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

#[cfg(test)]
mod tests {
    use super::*;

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
