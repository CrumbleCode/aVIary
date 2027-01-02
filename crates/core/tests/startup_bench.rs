//! Manual startup benchmark with many installed mods.
//!
//! This is a measurement harness, not a correctness test: there are no assertions and the test is
//! ignored by default. It builds a synthetic install in a temp dir (no game, no network), then times
//! the startup paths aVIary runs: `Engine::health` (cold and warm file-hash cache), `Engine::repair`,
//! `Engine::foreign`, `InstallState::load` and `Session::builds_offline`.
//!
//! Run in release mode:
//!
//! ```text
//! cargo test -p aviary-core --release --test startup_bench -- --ignored --nocapture
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use aviary_core::catalog::default_builds;
use aviary_core::config::{Install, Origin};
use aviary_core::engine::{Engine, ProcessProbe, Target};
use aviary_core::model::{BuildDef, Index, ModKind};
use aviary_core::net::{Http, Net};
use aviary_core::paths::{DataDirs, RootToken, TokenPath};
use aviary_core::session::Session;
use aviary_core::state::{FileRecord, InstallState, InstalledMod, off_path};
use sha2::{Digest, Sha256};

const SEED: u64 = 0x6176_6961_7279_0001;
const KIB: usize = 1024;
const MIB: usize = 1024 * 1024;
const SMALL: usize = 4 * KIB;
const MEDIUM: usize = 256 * KIB;
const LARGE: usize = 16 * MIB;
/// Bytes of sha256 stream kept per file; larger files repeat it.
const PATTERN: usize = 64 * KIB;
const FOREIGN_FILES: usize = 200;

struct NoGame;

impl ProcessProbe for NoGame {
    fn running(&self, _: &[String]) -> Vec<String> {
        vec![]
    }
}

struct Plan {
    mods: usize,
    files_per_mod: usize,
    medium: usize,
    large: usize,
}

impl Plan {
    fn files(&self) -> usize {
        self.mods * self.files_per_mod
    }
}

/// Two synthetic installs: ~72 MiB and ~313 MiB of mod files. The file counts are fixed at
/// mods x 20; the 4 KiB / 256 KiB / 16 MiB mix is skewed towards small files so the total bytes
/// stay in the requested range while all three sizes are present (a true 70/25/5 file-count split
/// would be ~3.4 GiB at 4000 files).
fn scenario_plans() -> Vec<(&'static str, Plan)> {
    vec![
        (
            "N=200,F=4000",
            Plan {
                mods: 200,
                files_per_mod: 20,
                medium: 100,
                large: 2,
            },
        ),
        (
            "N=600,F=12000",
            Plan {
                mods: 600,
                files_per_mod: 20,
                medium: 300,
                large: 12,
            },
        ),
    ]
}

/// Removes the synthetic install folder when a scenario is done.
struct TempPath(std::path::PathBuf);

impl Drop for TempPath {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Fixture {
    _guard: TempPath,
    dirs: DataDirs,
    engine: Engine,
    http: Arc<dyn Http>,
    probe: Arc<dyn ProcessProbe>,
    install: Install,
    build: BuildDef,
}

/// Deterministic seeded bytes: `sha256(seed || key || index)` is expanded into a sha256 chain of
/// `min(size, 64 KiB)`, repeated and truncated to `size`. Returns the sha256 of the written file.
fn write_file(path: &Path, key: &str, idx: usize, size: usize) -> (String, u64) {
    let mut seed_hasher = Sha256::new();
    seed_hasher.update(SEED.to_le_bytes());
    seed_hasher.update(key.as_bytes());
    seed_hasher.update((idx as u64).to_le_bytes());
    let mut cur = seed_hasher.finalize();

    let pat_len = size.min(PATTERN);
    let mut pattern = Vec::with_capacity(pat_len.div_ceil(32) * 32);
    while pattern.len() < pat_len {
        let next = Sha256::digest(&cur[..]);
        pattern.extend_from_slice(&next);
        cur = next;
    }
    pattern.truncate(pat_len);

    let file = fs::File::create(path).unwrap();
    let mut out = BufWriter::with_capacity(128 * KIB, file);
    let mut digest = Sha256::new();
    let mut remaining = size;
    while remaining > 0 {
        let n = remaining.min(pat_len);
        out.write_all(&pattern[..n]).unwrap();
        digest.update(&pattern[..n]);
        remaining -= n;
    }
    out.flush().unwrap();
    (hex::encode(digest.finalize()), size as u64)
}

/// 4 KiB / 256 KiB / 16 MiB file sizes with a deterministic shuffle so the larger files land on
/// different mods.
fn size_mix(total: usize, medium: usize, large: usize) -> Vec<usize> {
    let small = total - medium - large;
    let mut sizes = vec![SMALL; small];
    sizes.resize(small + medium, MEDIUM);
    sizes.resize(total, LARGE);
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    for i in (1..total).rev() {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let j = ((state >> 33) as usize) % (i + 1);
        sizes.swap(i, j);
    }
    sizes
}

fn build_fixture(plan: &Plan) -> (Fixture, usize, u64) {
    // Lowercase path on purpose: the engine keys its hash cache by the lowercased path and drops
    // entries whose key is not an existing file, so an uppercase path (e.g. `.tmpAbC/Builds`) makes
    // the cache come out empty on a case-sensitive filesystem.
    let root = std::env::temp_dir().join(format!(
        "aviary-bench-{}-{}-{}",
        std::process::id(),
        plan.mods,
        plan.files()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let guard = TempPath(root.clone());
    let build_dir = root.join("builds").join("mybuild");
    fs::create_dir_all(&build_dir).unwrap();
    let exe = build_dir.join("larp.exe");
    fs::write(&exe, b"fake exe").unwrap();

    let build = default_builds()
        .into_iter()
        .find(|b| b.id == "larpcity")
        .expect("larpcity in default builds");
    let install = Install {
        id: Install::id_for(&exe),
        build_id: "larpcity".into(),
        exe,
        label: "Startup bench".into(),
        origin: Origin::Manual,
        mods_dir: None,
        version: None,
    };
    let dirs = DataDirs::new(root.join("aviary-home"));
    let roots = install.roots(&build);
    fs::create_dir_all(&roots.mods).unwrap();

    let total_files = plan.files();
    let sizes = size_mix(total_files, plan.medium, plan.large);
    let mut state = InstallState::new(&install.id);
    let mut total_bytes = 0u64;

    for m in 0..plan.mods {
        let key = format!("bench-mod-{m:04}");
        let mod_dir = roots.mods.join(&key);
        fs::create_dir_all(&mod_dir).unwrap();
        // 70% enabled / 30% disabled; disabled files live on disk with a `.off` suffix, as the
        // engine leaves them after switching a mod off.
        let enabled = m % 10 < 7;
        let mut files = Vec::with_capacity(plan.files_per_mod);
        for f in 0..plan.files_per_mod {
            let idx = m * plan.files_per_mod + f;
            let size = sizes[idx];
            let rel = format!("{key}/f{f:03}.dll");
            let on_path = roots.mods.join(&rel);
            let write_path = if enabled { on_path } else { off_path(&on_path) };
            let (sha256, len) = write_file(&write_path, &key, idx, size);
            total_bytes += len;
            files.push(FileRecord {
                path: TokenPath {
                    root: RootToken::Mods,
                    rel: rel.clone(),
                },
                from: rel,
                sha256,
                size: len,
            });
        }
        state.mods.insert(
            key.clone(),
            InstalledMod {
                key: key.clone(),
                id: key.clone(),
                name: key,
                source: "bench".into(),
                version: "1.0.0".into(),
                enabled,
                kind: ModKind::Mod,
                files,
                claims: vec![],
                requires: vec![],
                extensions: vec![],
                keep_on_update: vec![],
                self_updates: vec![],
                installed_at: "2026-01-01T00:00:00Z".into(),
                how_to_use: BTreeMap::new(),
                programs: vec![],
                installer: None,
                ini: vec![],
                extras: vec![],
                provides: vec![],
                host: None,
                off_for: None,
                off_with: None,
                spec: None,
            },
        );
    }
    state.save(&dirs).unwrap();

    let http: Arc<dyn Http> = Arc::new(Net::new().unwrap());
    let probe: Arc<dyn ProcessProbe> = Arc::new(NoGame);
    let engine = Engine::new(dirs.clone(), http.clone(), probe.clone());
    (
        Fixture {
            _guard: guard,
            dirs,
            engine,
            http,
            probe,
            install,
            build,
        },
        total_files,
        total_bytes,
    )
}

fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn median_ms(mut xs: Vec<f64>) -> f64 {
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    xs[xs.len() / 2]
}

fn report(name: &str, mods: usize, files: usize, bytes: u64, cache: &str, ms: f64) {
    println!("{name}, {mods}, {files}, {bytes}, {cache}, {ms:.2}");
}

fn run_plan(label: &str, plan: &Plan, cpus: usize) {
    let gen_start = Instant::now();
    let (fx, total_files, total_bytes) = build_fixture(plan);
    let fixture_ms = elapsed_ms(gen_start);
    let hash_threads = cpus.min(8).min(total_files);
    println!(
        "# fixture {label}: mods={} files={} bytes={} fixture_ms={fixture_ms:.0} \
         hash_threads={hash_threads}",
        plan.mods, total_files, total_bytes
    );

    let t = Target {
        install: &fx.install,
        build: &fx.build,
    };
    let state_file = InstallState::path(&fx.dirs, &fx.install.id);
    let state_bytes = fs::metadata(&state_file).map(|m| m.len()).unwrap_or(0);
    println!("# {label}: state_file_bytes={state_bytes}");

    // ---- health, cold: first call in this process for these paths, empty file-hashes cache ----
    let start = Instant::now();
    let health = fx.engine.health(t).unwrap();
    let cold_ms = elapsed_ms(start);
    let cache_file = fx.dirs.cache().join("file-hashes.json");
    let cache_bytes = fs::metadata(&cache_file).map(|m| m.len()).unwrap_or(0);
    println!(
        "# {label}: health_cold problems={} foreign={} file-hashes.json={cache_bytes} bytes",
        health.repair.problems.len(),
        health.foreign.len()
    );
    drop(health);
    report(
        "health_cold",
        plan.mods,
        total_files,
        total_bytes,
        "cold",
        cold_ms,
    );

    // ---- health, warm: 3 runs, median (hashes cached in file-hashes.json / memory) ----
    let mut times = Vec::with_capacity(3);
    for _ in 0..3 {
        let start = Instant::now();
        let h = fx.engine.health(t).unwrap();
        times.push(elapsed_ms(start));
        drop(h);
    }
    report(
        "health_warm",
        plan.mods,
        total_files,
        total_bytes,
        "warm",
        median_ms(times),
    );
    let cache_after_warm = fs::metadata(&cache_file).map(|m| m.len()).unwrap_or(0);
    println!("# {label}: file-hashes.json after warm={cache_after_warm} bytes");

    // ---- state_load: 5 runs, median ----
    let mut times = Vec::with_capacity(5);
    for _ in 0..5 {
        let start = Instant::now();
        let st = InstallState::load(&fx.dirs, &fx.install.id).unwrap();
        times.push(elapsed_ms(start));
        drop(st);
    }
    report(
        "state_load",
        plan.mods,
        total_files,
        total_bytes,
        "warm",
        median_ms(times),
    );

    // ---- foreign_in: add 200 foreign .dll files under the mods folder, then health (warm) ----
    let roots = fx.install.roots(&fx.build);
    let foreign_dir = roots.mods.join("foreign");
    fs::create_dir_all(&foreign_dir).unwrap();
    let mut foreign_bytes = 0u64;
    for i in 0..FOREIGN_FILES {
        let path = foreign_dir.join(format!("foreign-{i:03}.dll"));
        let (_, len) = write_file(&path, "foreign", i, SMALL);
        foreign_bytes += len;
    }
    let mut times = Vec::with_capacity(3);
    let mut foreign_found = 0;
    for _ in 0..3 {
        let start = Instant::now();
        let h = fx.engine.health(t).unwrap();
        times.push(elapsed_ms(start));
        foreign_found = h.foreign.len();
    }
    report(
        "foreign_in",
        plan.mods,
        total_files,
        total_bytes,
        "warm",
        median_ms(times),
    );
    println!(
        "# {label}: foreign_in found={foreign_found} added={FOREIGN_FILES} foreign_bytes={foreign_bytes}"
    );

    // ---- repair (public): does the same file checks as health, without the foreign folder walk ----
    let mut times = Vec::with_capacity(3);
    let mut problems = 0;
    for _ in 0..3 {
        let start = Instant::now();
        let r = fx.engine.repair(t).unwrap();
        times.push(elapsed_ms(start));
        problems = r.problems.len();
    }
    report(
        "repair",
        plan.mods,
        total_files,
        total_bytes,
        "warm",
        median_ms(times),
    );
    println!("# {label}: repair problems={problems}");

    // ---- foreign (public): the foreign folder walk on its own ----
    let mut times = Vec::with_capacity(3);
    let mut foreign_direct = 0;
    for _ in 0..3 {
        let start = Instant::now();
        let f = fx.engine.foreign(t).unwrap();
        times.push(elapsed_ms(start));
        foreign_direct = f.len();
    }
    report(
        "foreign",
        plan.mods,
        total_files,
        total_bytes,
        "warm",
        median_ms(times),
    );
    println!("# {label}: foreign direct found={foreign_direct}");

    // ---- builds_offline: cached official-index.json (builds only; mods list empty) ----
    let cache_dir = fx.dirs.cache();
    fs::create_dir_all(&cache_dir).unwrap();
    let mut index_builds = default_builds();
    let mut marker = index_builds[0].clone();
    marker.id = "bench-extra-build".into();
    marker.name = "Bench extra build".into();
    index_builds.push(marker);
    let index = Index {
        schema: 1,
        generated: "2026-12-29T00:00:00Z".into(),
        builds: index_builds,
        mods: vec![],
    };
    let index_bytes = serde_json::to_vec(&index).unwrap();
    fs::write(cache_dir.join("official-index.json"), &index_bytes).unwrap();

    let mut session = Session::open_at(fx.dirs.home.clone(), fx.http.clone(), fx.probe.clone())
        .expect("open session");
    session.config.upsert_install(fx.install.clone());
    session.save().unwrap();
    let mut times = Vec::with_capacity(5);
    let mut n_builds = 0;
    for _ in 0..5 {
        let start = Instant::now();
        let builds = session.builds_offline();
        times.push(elapsed_ms(start));
        n_builds = builds.len();
    }
    let marker_used = session
        .builds_offline()
        .iter()
        .any(|b| b.id == "bench-extra-build");
    report(
        "builds_offline",
        plan.mods,
        total_files,
        total_bytes,
        "warm",
        median_ms(times),
    );
    println!(
        "# {label}: builds_offline builds={n_builds} index_bytes={} cached_index_used={marker_used}",
        index_bytes.len()
    );
}

#[test]
#[ignore = "manual benchmark: run with --ignored --nocapture in release mode; no assertions"]
fn startup_bench() {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    println!("# host_cpus={cpus}");
    println!("name, mods, files, bytes, cache, ms");
    for (label, plan) in scenario_plans() {
        run_plan(label, &plan, cpus);
    }
    if let Ok(status) = fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if line.starts_with("VmHWM:") || line.starts_with("VmRSS:") {
                println!("# {}", line.trim());
            }
        }
    }
}
