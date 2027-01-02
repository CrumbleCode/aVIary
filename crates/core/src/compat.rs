//! How well a mod fits a build, in one word the app can show.
//!
//! Builds come in families: forks of one runner (LarpCity and VODKA are both larp) load mods the same
//! way, so a mod that works on one family member should work on the others. The verdict also looks at
//! the helpers a mod needs: a mod is only as possible as everything it brings along.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::catalog::{Catalog, CatalogMod};
use crate::model::{BuildDef, BuildStatus, ModVersion};

/// The verdict for one mod on one build.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "fit", rename_all = "snake_case")]
pub enum Fit {
    /// Someone confirmed it on this build.
    Works,
    /// Confirmed on a build of the same family (`via`), not on this one yet.
    Likely { via: String },
    /// Nobody has tried it on this build or its family.
    Untested,
    /// Made for builds of another family; it may still work.
    MadeFor { builds: Vec<String> },
    /// Known not to work on this build.
    Broken,
    /// Cannot be installed on this build at all (it or a helper needs files beside the game).
    Impossible { reason: Impossible },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Impossible {
    /// Files beside the game program, which this build keeps inside the game folder.
    ExeFiles,
    /// It is the mod loader of another build, or needs that one.
    OtherBuild,
}

/// Whether `id` is the mod loader of some build, but not of this one.
fn loader_of_another(id: &str, build: &BuildDef, builds: &[BuildDef]) -> bool {
    build.loader.as_deref() != Some(id) && builds.iter().any(|b| b.loader.as_deref() == Some(id))
}

fn same_family(a: &BuildDef, b: &BuildDef) -> bool {
    a.id == b.id || matches!((&a.family, &b.family), (Some(x), Some(y)) if x == y)
}

/// The verdict for one version on one build, looking only at the version itself.
pub fn fit_version(v: &ModVersion, build: &BuildDef, builds: &[BuildDef]) -> Fit {
    if !build.exe_files && v.install.iter().any(|r| r.to.starts_with("{exe}")) {
        return Fit::Impossible {
            reason: Impossible::ExeFiles,
        };
    }
    let own = v.builds.get(&build.id).copied();
    if own == Some(BuildStatus::Works) {
        return Fit::Works;
    }
    if own == Some(BuildStatus::Broken) {
        return Fit::Broken;
    }
    let find = |id: &str| builds.iter().find(|b| b.id == id);
    let family_works = v
        .builds
        .iter()
        .filter(|(_, s)| **s == BuildStatus::Works)
        .filter_map(|(id, _)| find(id))
        .find(|b| b.id != build.id && same_family(b, build));
    if let Some(b) = family_works {
        return Fit::Likely {
            via: b.name.clone(),
        };
    }
    if own.is_some() {
        return Fit::Untested;
    }
    // Not listed for this build: listed for a family member counts as untested here; listed only for
    // other families means it was made for those.
    let listed: Vec<&BuildDef> = v
        .builds
        .iter()
        .filter(|(_, s)| **s != BuildStatus::Broken)
        .filter_map(|(id, _)| find(id))
        .collect();
    if listed.is_empty() || listed.iter().any(|b| same_family(b, build)) {
        Fit::Untested
    } else {
        Fit::MadeFor {
            builds: listed.iter().map(|b| b.name.clone()).collect(),
        }
    }
}

/// The verdict for a mod's latest version on a build, including the helpers it needs.
pub fn fit(cat: &Catalog, cm: &CatalogMod, build: &BuildDef) -> Fit {
    let mut seen = HashSet::new();
    fit_inner(cat, cm, build, &mut seen)
}

fn fit_inner(cat: &Catalog, cm: &CatalogMod, build: &BuildDef, seen: &mut HashSet<String>) -> Fit {
    let Some(v) = cm.entry.latest() else {
        return Fit::Untested;
    };
    if loader_of_another(&cm.entry.id, build, &cat.builds) {
        return Fit::Impossible {
            reason: Impossible::OtherBuild,
        };
    }
    let own = fit_version(v, build, &cat.builds);
    if !seen.insert(cm.key.clone()) {
        return own;
    }
    if matches!(own, Fit::Impossible { .. } | Fit::Broken) {
        return own;
    }
    for req in &cm.entry.requires {
        let Some(dep) = cat.resolve_requirement(&cm.source_id, &req.id) else {
            continue;
        };
        match fit_inner(cat, dep, build, seen) {
            f @ Fit::Impossible { .. } => return f,
            Fit::Broken => return Fit::Broken,
            _ => {}
        }
    }
    own
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::InstallRule;
    use std::collections::BTreeMap;

    fn build(id: &str, family: Option<&str>, exe_files: bool) -> BuildDef {
        let mut b: BuildDef = serde_json::from_value(serde_json::json!({
            "id": id, "name": id.to_uppercase(), "exe": [format!("{id}.exe")], "mods_dirs": ["{exe}/mods"]
        }))
        .unwrap();
        b.family = family.map(String::from);
        b.exe_files = exe_files;
        b
    }

    fn version(builds: &[(&str, BuildStatus)], to: &str) -> ModVersion {
        serde_json::from_value::<ModVersion>(serde_json::json!({
            "version": "1", "asset": { "url": "https://github.com/a/b/releases/download/1/a.zip", "sha256": "00", "size": 1 },
            "install": [{ "from": "a.asi", "to": to }]
        }))
        .map(|mut v| {
            v.builds = builds.iter().map(|(k, s)| (k.to_string(), *s)).collect::<BTreeMap<_, _>>();
            v.install = vec![InstallRule { from: "a.asi".into(), to: to.into(), program: false, web: false }];
            v
        })
        .unwrap()
    }

    #[test]
    fn files_beside_the_program_fit_a_native_build() {
        let b: Vec<BuildDef> =
            serde_json::from_str::<crate::model::BuildsFile>(crate::DEFAULT_BUILDS)
                .unwrap()
                .builds;
        let darner = b.iter().find(|x| x.id == "darner").unwrap();
        let native = b.iter().find(|x| x.id == "darner-native").unwrap();
        let v = version(&[], "{exe}/");
        // Classic Darner keeps its exe in the game folder: files beside it stay impossible.
        assert_eq!(
            fit_version(&v, darner, &b),
            Fit::Impossible {
                reason: Impossible::ExeFiles
            }
        );
        // Darner Native has its own folder: VISE and the like fit there.
        assert_eq!(fit_version(&v, native, &b), Fit::Untested);
    }

    fn all() -> Vec<BuildDef> {
        vec![
            build("larpcity", Some("larp"), true),
            build("vodka", Some("larp"), true),
            build("darner", Some("victory"), false),
            build("victory", Some("victory"), false),
        ]
    }

    #[test]
    fn works_on_a_sibling_is_likely_here() {
        let b = all();
        let v = version(&[("vodka", BuildStatus::Works)], "{mods}/");
        assert_eq!(fit_version(&v, &b[1], &b), Fit::Works);
        assert_eq!(
            fit_version(&v, &b[0], &b),
            Fit::Likely {
                via: "VODKA".into()
            }
        );
        // listed as untested here, but works on the sibling: still likely
        let v = version(
            &[
                ("vodka", BuildStatus::Works),
                ("larpcity", BuildStatus::Untested),
            ],
            "{mods}/",
        );
        assert_eq!(
            fit_version(&v, &b[0], &b),
            Fit::Likely {
                via: "VODKA".into()
            }
        );
    }

    #[test]
    fn other_family_is_made_for() {
        let b = all();
        let v = version(&[("vodka", BuildStatus::Untested)], "{mods}/");
        assert_eq!(fit_version(&v, &b[0], &b), Fit::Untested);
        assert_eq!(
            fit_version(&v, &b[3], &b),
            Fit::MadeFor {
                builds: vec!["VODKA".into()]
            }
        );
        let v = version(&[], "{mods}/");
        assert_eq!(fit_version(&v, &b[3], &b), Fit::Untested);
    }

    #[test]
    fn broken_and_impossible() {
        let b = all();
        let v = version(
            &[
                ("larpcity", BuildStatus::Broken),
                ("vodka", BuildStatus::Works),
            ],
            "{mods}/",
        );
        assert_eq!(fit_version(&v, &b[0], &b), Fit::Broken);
        let v = version(&[("vodka", BuildStatus::Works)], "{exe}/");
        assert_eq!(
            fit_version(&v, &b[2], &b),
            Fit::Impossible {
                reason: Impossible::ExeFiles
            }
        );
    }
}
