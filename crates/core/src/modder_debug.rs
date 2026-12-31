//! Local log correlation. A matching line is a lead, not causal evidence.
fn words(s: &str) -> String {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn aliases(name: &str, paths: &[String]) -> Vec<String> {
    let mut keys = vec![words(name)];
    for file in paths {
        let Some((stem, ext)) = file.rsplit_once('.') else {
            continue;
        };
        if !matches!(
            ext.to_ascii_lowercase().as_str(),
            "lua" | "luau" | "asi" | "dll"
        ) {
            continue;
        }
        let stem = words(stem);
        if matches!(
            stem.as_str(),
            "main"
                | "lib"
                | "init"
                | "index"
                | "config"
                | "common"
                | "utils"
                | "helpers"
                | "script"
                | "plugin"
                | "core"
                | "mod"
        ) {
            continue;
        }
        keys.push(words(file));
        if stem.len() >= 4 {
            keys.push(stem);
        }
    }
    keys.retain(|k| k.len() >= 3);
    keys.sort();
    keys.dedup();
    keys
}
pub fn mentions(s: &str, keys: &[String]) -> bool {
    let line = format!(" {} ", words(s));
    keys.iter().any(|k| line.contains(&format!(" {k} ")))
}
pub fn issue(line: &str) -> bool {
    let v = words(line);
    v.split_whitespace().any(|s| {
        matches!(
            s,
            "error"
                | "err"
                | "warn"
                | "warning"
                | "fatal"
                | "panic"
                | "failed"
                | "failure"
                | "exception"
                | "crash"
                | "crashed"
                | "traceback"
                | "missing"
                | "unhandled"
                | "timeout"
                | "fault"
        )
    }) || v.contains("access violation")
        || v.contains("attempt to call")
        || v.contains("attempt to index")
}

#[test]
fn matches_scripts_and_separates_unrelated_errors() {
    let keys = aliases("AfterHours", &["ahs_suite.luau".into(), "main.lua".into()]);
    assert!(mentions("[ERROR] scripts/ahs_suite.luau:54", &keys));
    assert!(mentions("AHS-Suite.log", &keys));
    assert!(mentions("[AfterHours] failed", &keys));
    assert!(!mentions("[ERROR] main.lua:4", &keys));
    assert!(!mentions("afterhoursExtra crashed", &keys));
    assert!(!issue("INFO loaded ahs_suite.luau"));
    assert!(issue("[WARN] timeout"));
    assert!(issue("attempt to index nil"));
}
