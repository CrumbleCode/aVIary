// Included in engine.rs to reuse prepare, guard, transaction and hashing.
fn component_file(tp: &TokenPath) -> bool {
    let path = tp.rel.to_ascii_lowercase();
    let rel = match tp.root {
        RootToken::Exe => path.as_str(),
        RootToken::Root => path.strip_prefix("bin/").unwrap_or(&path),
        RootToken::Mods => path.as_str(),
    };
    let parts: Vec<_> = rel.split('/').collect();
    match parts.as_slice() {
        ["scripts", name] => name.ends_with(".luau") || name.ends_with(".lua"),
        ["plugins" | "mods", name] => name.ends_with(".asi") || name.ends_with(".dll"),
        [name] if tp.root == RootToken::Mods => name.ends_with(".asi") || name.ends_with(".dll"),
        _ => false,
    }
}
fn component_id(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/").to_lowercase()
}

impl Engine {
    pub fn component_scan(&self, t: Target) -> Result<Vec<(String, String, String)>> {
        let state = self.state(t)?;
        let roots = t.roots();
        let mut counts = std::collections::HashMap::new();
        for f in state.mods.values().flat_map(|m| &m.files) {
            *counts
                .entry(component_id(&f.path.resolve(&roots)))
                .or_insert(0usize) += 1;
        }
        let mut out = Vec::new();
        for m in state.mods.values() {
            for f in &m.files {
                let on = f.path.resolve(&roots);
                let shared = counts[&component_id(&on)] > 1;
                if !shared && !component_file(&f.path) {
                    continue;
                }
                let status = if shared {
                    "Shared"
                } else if !m.enabled || m.installer.is_some() {
                    "Managed"
                } else {
                    match (on.is_file(), off_path(&on).is_file()) {
                        (true, false) => "On",
                        (false, true) => "Off",
                        (true, true) => "Conflict",
                        _ => "Missing",
                    }
                };
                out.push((m.key.clone(), f.path.to_string(), status.into()));
            }
        }
        Ok(out)
    }

    pub fn switch_component(&self, t: Target, key: &str, path: &str, enabled: bool) -> Result<()> {
        let (roots, state) = self.prepare(t)?;
        let m = state
            .mods
            .get(key)
            .ok_or_else(|| Error::NotFound(key.into()))?;
        if state.safe_mode.is_some() || !m.enabled || m.installer.is_some() {
            return Err(Error::Invalid(
                "Enable the managed mod and exit safe mode first".into(),
            ));
        }
        let f = m
            .files
            .iter()
            .find(|f| component_file(&f.path) && f.path.to_string() == path)
            .ok_or_else(|| Error::Invalid("Unknown plugin or script".into()))?;
        let on = f.path.resolve(&roots);
        let off = off_path(&on);
        let (src, dst) = if enabled { (&off, &on) } else { (&on, &off) };
        let base = match f.path.root {
            RootToken::Exe => &roots.exe,
            RootToken::Mods => &roots.mods,
            RootToken::Root => &roots.root,
        };
        if !src.is_file()
            || src.is_symlink()
            || dst.try_exists().unwrap_or(true)
            || dst.is_symlink()
            || !src
                .canonicalize()
                .is_ok_and(|p| base.canonicalize().is_ok_and(|b| p.starts_with(b)))
            || state
                .mods
                .values()
                .flat_map(|v| &v.files)
                .filter(|r| {
                    let p = component_id(&r.path.resolve(&roots));
                    p == component_id(&on) || p == component_id(&off)
                })
                .count()
                != 1
            || sha256_file(src)? != f.sha256
        {
            return Err(Error::Conflict(
                "Missing, shared, moved or edited file. Nothing changed.".into(),
            ));
        }
        let mut tx = Tx::begin(&self.dirs, &t.install.id, "component")?;
        tx.mv(src, dst)?;
        tx.commit(&state)
    }
}
#[test]
fn modder_components_only() {
    for p in [
        "{exe}/scripts/a.luau",
        "{exe}/plugins/a.asi",
        "{mods}/A.dll",
    ] {
        assert!(component_file(&TokenPath::parse(p).unwrap()));
    }
    for p in [
        "{exe}/scripts/lib/b.luau",
        "{exe}/dxgi.dll",
        "{mods}/data.ini",
    ] {
        assert!(!component_file(&TokenPath::parse(p).unwrap()));
    }
}
