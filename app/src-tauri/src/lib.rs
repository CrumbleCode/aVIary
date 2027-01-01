//! Tauri shell for aVIary: a thin layer that exposes `aviary-core` to the React UI.
//!
//! Every command runs its work on a blocking thread so the window never freezes, and returns errors as
//! `{ kind, detail }`; the UI turns `kind` into one plain sentence and one button.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use aviary_core::catalog::{
    Catalog, CatalogMod, OFFICIAL_ID, ask_github_again, github_source_from_url, look_up, with_own,
};
use aviary_core::community::{Community, FavoriteCount, FavoriteCounts, Me};
use aviary_core::config::{ImportChoice, Origin, SourceConfig, SourceKind};
use aviary_core::detect::{self, Detected};
use aviary_core::engine::{Engine, InstallPlan, PlannedMod, Report, Target};
use aviary_core::favorites::{Favorite, Favorites};
use aviary_core::guess::Place;
use aviary_core::net::Cancel;
use aviary_core::own::{self, FileLook, LOCAL_ID};
use aviary_core::session::Session;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

/// Error shape the UI understands.
#[derive(Debug, Serialize)]
pub struct UiError {
    kind: String,
    detail: String,
}

impl From<aviary_core::Error> for UiError {
    fn from(e: aviary_core::Error) -> Self {
        let detail = aviary_core::paths::redact(&e.to_string());
        log::warn!("{}: {detail}", e.kind());
        UiError {
            kind: e.kind().into(),
            detail,
        }
    }
}

impl From<String> for UiError {
    fn from(detail: String) -> Self {
        UiError {
            kind: "other".into(),
            detail,
        }
    }
}

type Res<T> = Result<T, UiError>;

struct App {
    session: Mutex<Session>,
    catalog: Mutex<Option<Arc<Catalog>>>,
    /// Serializes full catalog loads so two refreshes never write the cache files at once.
    catalog_load: Mutex<()>,
    /// Bumped whenever `catalog` is cleared or replaced, so an in-flight load cannot store a
    /// stale result over a newer change.
    catalog_generation: AtomicU64,
    /// Set once the work files a crash left behind have been cleaned up.
    leftovers_cleaned: AtomicBool,
    scan_stop: AtomicBool,
    /// aviary:// links the app was opened with and the window has not picked up yet.
    links: Mutex<Vec<String>>,
    /// Set to stop the extra being set up.
    extra_stop: Arc<AtomicBool>,
    /// An extra is being set up (one at a time).
    extra_busy: AtomicBool,
    /// The cancel token of the running apply/update/fix (one at a time), so `cancel_job` can stop it.
    job_cancel: Mutex<Option<Cancel>>,
    /// One job that changes the build or its install state at a time. The session lock is no longer
    /// held while a job downloads, so this keeps placing files and saving the state apart from
    /// commands like switching a mod on or off, uninstall and refresh. `cancel_job` does not need it.
    job_lock: Mutex<()>,
    /// Comments and votes; `None` in a version without them.
    community: Option<Community>,
    favorites: Favorites,
}

/// The aviary:// links among command-line arguments (Windows passes the clicked link as one).
fn links_in(args: &[String]) -> Vec<String> {
    args.iter()
        .filter(|a| a.len() < 20_000 && a.to_ascii_lowercase().starts_with("aviary://"))
        .take(4)
        .cloned()
        .collect()
}

/// Hands the links the app was opened with to the window (once).
#[tauri::command]
fn take_links(app: AppState<'_>) -> Vec<String> {
    std::mem::take(&mut *lock(&app.links))
}

type AppState<'a> = State<'a, Arc<App>>;

/// Milliseconds since the process started: the start timings in the log are all from one clock.
fn since_start() -> u128 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis()
}

/// Runs blocking work off the UI thread.
async fn blocking<T, F>(f: F) -> Res<T>
where
    T: Send + 'static,
    F: FnOnce() -> Res<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| UiError::from(e.to_string()))?
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Holds the running job's cancel token in `App::job_cancel` for as long as the job runs and
/// clears it when the job ends, also when it unwinds. Taken inside `job_lock`, so a second job
/// that waits for the lock cannot overwrite the token of the one still running, and a finished
/// job cannot clear the token of the next one.
struct JobToken<'a> {
    app: &'a App,
}

impl<'a> JobToken<'a> {
    fn set(app: &'a App, cancel: &Cancel) -> Self {
        *lock(&app.job_cancel) = Some(cancel.clone());
        JobToken { app }
    }
}

impl Drop for JobToken<'_> {
    fn drop(&mut self) {
        *lock(&self.app.job_cancel) = None;
    }
}

#[derive(Serialize)]
struct Boot {
    version: &'static str,
    first_run_done: bool,
    language: Option<String>,
    theme: String,
    safety_notice_seen: bool,
    installs: Vec<aviary_core::config::Install>,
    active: Option<String>,
    americas_found: bool,
    americas_choice: Option<ImportChoice>,
    americas_launcher_exe: bool,
    /// Whether the player added mod sources of their own (they pick downloads by build).
    sources_enabled: bool,
}

fn boot_info(s: &Session) -> Boot {
    Boot {
        version: aviary_core::VERSION,
        first_run_done: s.config.first_run_done,
        language: s.config.language.clone(),
        theme: s.config.theme.clone(),
        safety_notice_seen: s.config.safety_notice_seen,
        installs: s.config.installs.clone(),
        active: s.config.active.clone(),
        americas_found: aviary_core::americas::detect().is_some_and(|i| !i.candidates.is_empty()),
        americas_choice: s.config.americas_import,
        americas_launcher_exe: aviary_core::americas::launcher_exe().is_some(),
        sources_enabled: s.config.sources.iter().any(|x| x.enabled),
    }
}

#[tauri::command]
async fn bootstrap(app: AppState<'_>) -> Res<Boot> {
    let app = app.inner().clone();
    let boot = blocking(move || Ok(boot_info(&lock(&app.session)))).await;
    log::info!("start: window info at {} ms", since_start());
    boot
}

#[derive(Deserialize)]
struct Prefs {
    language: Option<Option<String>>,
    theme: Option<String>,
    first_run_done: Option<bool>,
    safety_notice_seen: Option<bool>,
    americas_declined: Option<bool>,
}

#[tauri::command]
async fn set_prefs(app: AppState<'_>, prefs: Prefs) -> Res<Boot> {
    let app = app.inner().clone();
    blocking(move || {
        let mut s = lock(&app.session);
        if let Some(l) = prefs.language {
            s.config.language = l;
        }
        if let Some(t) = prefs.theme {
            s.config.theme = t;
        }
        if let Some(f) = prefs.first_run_done {
            s.config.first_run_done = f;
        }
        if let Some(n) = prefs.safety_notice_seen {
            s.config.safety_notice_seen = n;
        }
        if prefs.americas_declined == Some(true) {
            s.config.americas_import = Some(ImportChoice::Declined);
        }
        s.save()?;
        Ok(boot_info(&s))
    })
    .await
}

#[tauri::command]
async fn americas_preview() -> Res<Option<aviary_core::americas::AlImport>> {
    blocking(|| Ok(aviary_core::americas::detect())).await
}

#[tauri::command]
async fn americas_import(app: AppState<'_>) -> Res<Boot> {
    let app = app.inner().clone();
    blocking(move || {
        let mut s = lock(&app.session);
        s.import_americas()?;
        s.save()?;
        store_catalog(&app, None);
        Ok(boot_info(&s))
    })
    .await
}

#[tauri::command]
async fn scan(handle: AppHandle, app: AppState<'_>) -> Res<Vec<Detected>> {
    let app = app.inner().clone();
    app.scan_stop.store(false, Ordering::Relaxed);
    blocking(move || {
        let builds = lock(&app.session).builds_offline();
        let last = Mutex::new(std::time::Instant::now());
        let found = detect::scan(
            &detect::default_scan_roots(&builds),
            &builds,
            4,
            Duration::from_secs(10),
            &app.scan_stop,
            &|p| {
                let mut l = lock(&last);
                if l.elapsed() > Duration::from_millis(100) {
                    *l = std::time::Instant::now();
                    let _ = handle.emit(
                        "scan-progress",
                        aviary_core::paths::redact(&p.to_string_lossy()),
                    );
                }
            },
        );
        Ok(found)
    })
    .await
}

#[tauri::command]
fn scan_stop(app: AppState<'_>) {
    app.scan_stop.store(true, Ordering::Relaxed);
}

#[tauri::command]
async fn resolve_folder(app: AppState<'_>, path: PathBuf) -> Res<Vec<Detected>> {
    let app = app.inner().clone();
    blocking(move || {
        // A dropped program (larp.exe) counts as its folder.
        let path = if path.is_file() {
            path.parent().map(PathBuf::from).unwrap_or(path)
        } else {
            path
        };
        if !path.is_dir() {
            return Err(aviary_core::Error::FolderMissing(path).into());
        }
        Ok(lock(&app.session).resolve_folder(&path))
    })
    .await
}

#[tauri::command]
async fn add_install(app: AppState<'_>, detected: Detected, make_active: bool) -> Res<Boot> {
    let app = app.inner().clone();
    blocking(move || {
        let mut s = lock(&app.session);
        let id = s.add_detected(&detected, Origin::Manual, None, None);
        if make_active {
            s.config.active = Some(id);
        }
        s.save()?;
        store_catalog(&app, None);
        Ok(boot_info(&s))
    })
    .await
}

#[tauri::command]
async fn remove_install(app: AppState<'_>, id: String) -> Res<Boot> {
    let app = app.inner().clone();
    blocking(move || {
        let mut s = lock(&app.session);
        s.remove_install(&id)?;
        s.save()?;
        Ok(boot_info(&s))
    })
    .await
}

#[tauri::command]
async fn set_active(app: AppState<'_>, id: String) -> Res<Boot> {
    let app = app.inner().clone();
    blocking(move || {
        let mut s = lock(&app.session);
        if s.config.installs.iter().any(|i| i.id == id) {
            s.config.active = Some(id);
            s.save()?;
        }
        // The catalog already holds the fit of every mod on every build. Only the extra sources
        // the player added pick their download by build: load again for those, and only then
        // (reloading means fetching the whole mod list, which made switching builds slow).
        if s.config.sources.iter().any(|x| x.enabled) {
            store_catalog(&app, None);
        }
        Ok(boot_info(&s))
    })
    .await
}

/// Replaces the cached catalog with `c` (`None` clears it) and bumps the generation, so a load
/// already running cannot store its result over this change.
fn store_catalog(app: &App, c: Option<Arc<Catalog>>) {
    app.catalog_generation.fetch_add(1, Ordering::SeqCst);
    *lock(&app.catalog) = c;
}

fn catalog_for(app: &App, refresh: bool) -> Arc<Catalog> {
    if !refresh && let Some(c) = lock(&app.catalog).clone() {
        return c;
    }
    // Only one full load at a time: concurrent refreshes would otherwise write the same cache
    // files. The session lock is not held here or across the load, so a toggle never waits for
    // the network.
    let _loading = lock(&app.catalog_load);
    if !refresh && let Some(c) = lock(&app.catalog).clone() {
        return c;
    }
    // A config or own-file change while the load runs bumps the generation and clears the cache.
    // Such a result must not be stored; load once more with the newer state (bounded), and if the
    // second attempt also races, return it without caching so the next call reloads.
    for attempt in 0..2 {
        // Snapshot what a full load needs under a short session lock and drop the guard before any
        // network or parse work.
        let (http, dirs, config, build, generation) = {
            let s = lock(&app.session);
            (
                s.engine.http.clone(),
                s.dirs.clone(),
                s.config.clone(),
                s.config.active_install().map(|i| i.build_id.clone()),
                app.catalog_generation.load(Ordering::SeqCst),
            )
        };
        let c = Arc::new(aviary_core::catalog::load(
            http.as_ref(),
            &dirs,
            &config,
            build.as_deref(),
        ));
        // Once per run, before this first list is handed out: nothing can be downloading or
        // extracting yet, so what a crash left behind can go.
        if !app.leftovers_cleaned.swap(true, Ordering::SeqCst)
            && let Err(e) = aviary_core::library::cleanup_leftovers(&dirs, &c)
        {
            log::warn!("cleaning up leftover work files: {e}");
        }
        // Check and store under the catalog lock: invalidation bumps the generation before taking
        // that lock to clear, so an invalidation is never lost behind a store that started first.
        let mut slot = lock(&app.catalog);
        if app.catalog_generation.load(Ordering::SeqCst) == generation {
            *slot = Some(c.clone());
            return c;
        }
        drop(slot);
        if attempt == 1 {
            return c;
        }
    }
    unreachable!("the loop returns on its last attempt")
}

/// The catalog as far as it is already known: the saved official list, read from the cache
/// without going online. `None` before the first good load (the window then waits for [`catalog`]).
#[tauri::command]
async fn catalog_cached(app: AppState<'_>) -> Res<Option<Arc<Catalog>>> {
    let app = app.inner().clone();
    blocking(move || {
        if let Some(c) = lock(&app.catalog).clone() {
            return Ok(Some(c));
        }
        let cached = {
            let dirs = lock(&app.session).dirs.clone();
            aviary_core::catalog::load_cached(&dirs, Some(&aviary_core::catalog::official_key()))
                .map(Arc::new)
        };
        match &cached {
            Some(c) => log::info!(
                "start: saved catalog of {} mods at {} ms",
                c.mods.len(),
                since_start()
            ),
            None => log::info!("start: no saved catalog at {} ms", since_start()),
        }
        Ok(cached)
    })
    .await
}

#[tauri::command]
async fn catalog(app: AppState<'_>, refresh: bool, now: Option<bool>) -> Res<Arc<Catalog>> {
    let app = app.inner().clone();
    let t = Instant::now();
    let c = blocking(move || {
        // The player asked: followed GitHub mods are looked up again too.
        if now == Some(true) {
            let dirs = lock(&app.session).dirs.clone();
            ask_github_again(&dirs);
        }
        Ok(catalog_for(&app, refresh))
    })
    .await?;
    log::info!(
        "catalog: {} mods in {} ms (refresh: {refresh})",
        c.mods.len(),
        t.elapsed().as_millis()
    );
    Ok(c)
}

/// Everything "My mods" shows for the active install.
#[derive(Serialize)]
struct Installed {
    state: aviary_core::state::InstallState,
    foreign: Vec<aviary_core::engine::ForeignFile>,
    repair: aviary_core::engine::RepairReport,
    build_id: String,
    build_name: String,
    mods_dir: PathBuf,
    can_play: bool,
}

#[tauri::command]
async fn installed(app: AppState<'_>) -> Res<Option<Installed>> {
    let app = app.inner().clone();
    let clock = Instant::now();
    let out = blocking(move || {
        let s = lock(&app.session);
        if s.config.active_install().is_none() {
            return Ok(None);
        }
        let builds = s.builds_offline();
        let t = s.target(&builds, None)?;
        let health = s.engine.health(t)?;
        Ok(Some(Installed {
            state: health.state,
            foreign: health.foreign,
            repair: health.repair,
            build_id: t.build.id.clone(),
            build_name: t.build.name.clone(),
            mods_dir: t.roots().mods,
            can_play: s.play_target(t).is_some(),
        }))
    })
    .await?;
    match &out {
        Some(i) => log::info!(
            "installed: {} mods, {} foreign, {} problems in {} ms (at {} ms after start)",
            i.state.mods.len(),
            i.foreign.len(),
            i.repair.problems.len(),
            clock.elapsed().as_millis(),
            since_start()
        ),
        None => log::info!(
            "installed: no game chosen in {} ms (at {} ms after start)",
            clock.elapsed().as_millis(),
            since_start()
        ),
    }
    Ok(out)
}

#[tauri::command]
async fn plan_install(
    handle: AppHandle,
    app: AppState<'_>,
    key: String,
    version: Option<String>,
) -> Res<InstallPlan> {
    let app = app.inner().clone();
    blocking(move || {
        learn_needs(&app, &key, version.as_deref(), &progress_emitter(handle));
        let cat = catalog_for(&app, false);
        let s = lock(&app.session);
        let builds = cat.builds.clone();
        let t = s.target(&builds, None)?;
        Ok(s.engine.plan_install(t, &cat, &key, version.as_deref())?)
    })
    .await
}

/// A mod followed from GitHub does not say which helpers it needs; its files do. They are fetched
/// before the plan is made, so that the plan can include VISE or ViceHook. A large download is asked
/// about first, and a failure shows when the mod is installed.
fn learn_needs(app: &App, key: &str, version: Option<&str>, progress: aviary_core::net::Progress) {
    let cat = catalog_for(app, false);
    let Some(m) = cat
        .get(key)
        .filter(|m| aviary_core::own::is_own(&m.source_id) && m.source_id != LOCAL_ID)
    else {
        return;
    };
    let v = match version {
        Some(v) => m.entry.version(v),
        None => m.entry.latest(),
    };
    let Some(v) = v.filter(|v| v.asset.size < aviary_core::archive::LARGE_DOWNLOAD_BYTES) else {
        return;
    };
    let fetched = (|| {
        let (dirs, http, probe, install, build) = {
            let s = lock(&app.session);
            let t = s.target(&cat.builds, None)?;
            (
                s.engine.dirs.clone(),
                s.engine.http.clone(),
                s.engine.probe.clone(),
                t.install.clone(),
                t.build.clone(),
            )
        };
        let t = Target {
            install: &install,
            build: &build,
        };
        Engine::new(dirs, http, probe).prefetch(t, &cat, key, Some(&v.version), progress)
    })();
    if let Err(e) = fetched {
        log::warn!("looking into {key}: {e}");
        return;
    }
    let dirs = lock(&app.session).dirs.clone();
    let mut held = lock(&app.catalog);
    if let Some(c) = held.take() {
        app.catalog_generation.fetch_add(1, Ordering::SeqCst);
        *held = Some(Arc::new(with_own(Arc::unwrap_or_clone(c), &dirs)));
    }
}

fn progress_emitter(handle: AppHandle) -> impl Fn(u64, Option<u64>) + Sync {
    let last = Mutex::new(std::time::Instant::now() - Duration::from_secs(1));
    move |done, total| {
        let mut l = lock(&last);
        if l.elapsed() > Duration::from_millis(80) || total == Some(done) {
            *l = std::time::Instant::now();
            let _ = handle.emit("download-progress", (done, total));
        }
    }
}

#[tauri::command]
async fn apply(
    handle: AppHandle,
    app: AppState<'_>,
    steps: Vec<PlannedMod>,
    disable_first: Vec<String>,
) -> Res<Report> {
    let app = app.inner().clone();
    let app2 = app.clone();
    let cancel = Cancel::new();
    blocking(move || {
        let _job = lock(&app2.job_lock);
        let _token = JobToken::set(&app2, &cancel);
        let cat = catalog_for(&app2, false);
        let (dirs, http, probe, install, build) = {
            let s = lock(&app2.session);
            let builds = cat.builds.clone();
            let t = s.target(&builds, None)?;
            (
                s.engine.dirs.clone(),
                s.engine.http.clone(),
                s.engine.probe.clone(),
                t.install.clone(),
                t.build.clone(),
            )
        };
        let engine = Engine::new(dirs, http, probe).with_cancel(cancel);
        let t = Target {
            install: &install,
            build: &build,
        };
        let progress = progress_emitter(handle);
        Ok(engine.apply(t, &cat, &steps, &disable_first, &progress)?)
    })
    .await
}

#[tauri::command]
async fn set_enabled(
    app: AppState<'_>,
    key: String,
    enabled: bool,
    cascade: bool,
    disable_first: Vec<String>,
) -> Res<Report> {
    let app = app.inner().clone();
    blocking(move || {
        let _job = lock(&app.job_lock);
        let s = lock(&app.session);
        let builds = s.builds_offline();
        let t = s.target(&builds, None)?;
        Ok(s.engine
            .set_enabled(t, &key, enabled, cascade, &disable_first)?)
    })
    .await
}

#[tauri::command]
async fn update_mod(
    handle: AppHandle,
    app: AppState<'_>,
    key: String,
    version: Option<String>,
) -> Res<Report> {
    let app = app.inner().clone();
    let app2 = app.clone();
    let cancel = Cancel::new();
    blocking(move || {
        let _job = lock(&app2.job_lock);
        let _token = JobToken::set(&app2, &cancel);
        let cat = catalog_for(&app2, false);
        let (dirs, http, probe, install, build) = {
            let s = lock(&app2.session);
            let builds = cat.builds.clone();
            let t = s.target(&builds, None)?;
            (
                s.engine.dirs.clone(),
                s.engine.http.clone(),
                s.engine.probe.clone(),
                t.install.clone(),
                t.build.clone(),
            )
        };
        let engine = Engine::new(dirs, http, probe).with_cancel(cancel);
        let t = Target {
            install: &install,
            build: &build,
        };
        let progress = progress_emitter(handle);
        Ok(engine.update(t, &cat, &key, version.as_deref(), &progress)?)
    })
    .await
}

/// Fetches the files an update of `key` would need into the library, without touching the build:
/// "Update all" calls this for the next mod while the current one is being placed. The session
/// lock is only taken to copy what the engine needs, not held while downloading.
#[tauri::command]
async fn prefetch_mod(app: AppState<'_>, key: String, version: Option<String>) -> Res<()> {
    let app = app.inner().clone();
    blocking(move || {
        let cat = catalog_for(&app, false);
        let (dirs, http, probe, install, build) = {
            let s = lock(&app.session);
            let builds = cat.builds.clone();
            let t = s.target(&builds, None)?;
            (
                s.engine.dirs.clone(),
                s.engine.http.clone(),
                s.engine.probe.clone(),
                t.install.clone(),
                t.build.clone(),
            )
        };
        let engine = Engine::new(dirs, http, probe);
        let t = Target {
            install: &install,
            build: &build,
        };
        let progress = |_: u64, _: Option<u64>| {};
        Ok(engine.prefetch(t, &cat, &key, version.as_deref(), &progress)?)
    })
    .await
}

/// Places installed versions again whose list entry changed (run once per install after start).
#[tauri::command]
async fn refresh_installed(handle: AppHandle, app: AppState<'_>) -> Res<Report> {
    let app = app.inner().clone();
    blocking(move || {
        let _job = lock(&app.job_lock);
        let cat = catalog_for(&app, false);
        let s = lock(&app.session);
        let builds = cat.builds.clone();
        let t = s.target(&builds, None)?;
        let progress = progress_emitter(handle);
        Ok(s.engine.refresh_installed(t, &cat, &progress)?)
    })
    .await
}

#[tauri::command]
async fn previous_version(app: AppState<'_>, key: String) -> Res<Option<String>> {
    let app = app.inner().clone();
    blocking(move || {
        let cat = catalog_for(&app, false);
        let s = lock(&app.session);
        let builds = cat.builds.clone();
        let t = s.target(&builds, None)?;
        Ok(s.engine.previous_version(t, &cat, &key)?)
    })
    .await
}

#[tauri::command]
async fn uninstall(app: AppState<'_>, key: String, cascade: bool) -> Res<Report> {
    let app = app.inner().clone();
    blocking(move || {
        let _job = lock(&app.job_lock);
        let s = lock(&app.session);
        let builds = s.builds_offline();
        let t = s.target(&builds, None)?;
        Ok(s.engine.uninstall(t, &key, cascade)?)
    })
    .await
}

// ----- mod lists -----------------------------------------------------------------------------------

use aviary_core::lists::{ImportPreview, ListsView, SharedCodes};

/// Runs `f` with the engine and the active install.
fn with_target<T: Send + 'static>(
    app: &App,
    f: impl FnOnce(
        &aviary_core::session::Session,
        aviary_core::engine::Target,
    ) -> aviary_core::Result<T>,
) -> Res<T> {
    let s = lock(&app.session);
    let builds = s.builds_offline();
    let t = s.target(&builds, None)?;
    Ok(f(&s, t)?)
}

#[tauri::command]
async fn set_pinned(app: AppState<'_>, key: String, pinned: bool) -> Res<()> {
    let app = app.inner().clone();
    blocking(move || with_target(&app, |s, t| s.engine.set_pinned(t, &key, pinned))).await
}

#[tauri::command]
async fn mod_lists(app: AppState<'_>) -> Res<ListsView> {
    let app = app.inner().clone();
    blocking(move || with_target(&app, |s, t| s.engine.lists(t))).await
}

#[tauri::command]
async fn save_list(app: AppState<'_>, name: String, mods: Option<Vec<String>>) -> Res<ListsView> {
    let app = app.inner().clone();
    blocking(move || with_target(&app, |s, t| s.engine.save_list(t, &name, mods))).await
}

#[tauri::command]
async fn rename_list(app: AppState<'_>, from: String, to: String) -> Res<ListsView> {
    let app = app.inner().clone();
    blocking(move || with_target(&app, |s, t| s.engine.rename_list(t, &from, &to))).await
}

#[tauri::command]
async fn delete_list(app: AppState<'_>, name: String) -> Res<ListsView> {
    let app = app.inner().clone();
    blocking(move || with_target(&app, |s, t| s.engine.delete_list(t, &name))).await
}

#[tauri::command]
async fn switch_list(app: AppState<'_>, name: String) -> Res<Report> {
    let app = app.inner().clone();
    blocking(move || {
        let _job = lock(&app.job_lock);
        with_target(&app, |s, t| s.engine.switch_list(t, &name))
    })
    .await
}

/// A list to share: one line of text, and the short code for a link.
#[tauri::command]
async fn export_list(app: AppState<'_>, name: String) -> Res<SharedCodes> {
    let app = app.inner().clone();
    blocking(move || {
        let cat = catalog_for(&app, false);
        with_target(&app, |s, t| {
            let view = s.engine.lists(t)?;
            let list = view
                .lists
                .iter()
                .find(|l| l.name == name)
                .ok_or_else(|| aviary_core::Error::NotFound(name.clone()))?;
            let state = s.engine.state(t)?;
            let build = t.build.family.clone().unwrap_or_else(|| t.build.id.clone());
            let shared = aviary_core::lists::share(
                &list.name,
                &list.mods,
                &cat,
                &s.config.sources,
                &state,
                &build,
            );
            Ok(SharedCodes {
                code: aviary_core::lists::encode(&shared),
                short: aviary_core::lists::encode_short(&shared),
            })
        })
    })
    .await
}

/// What importing a pasted list would do here.
#[tauri::command]
async fn import_preview(app: AppState<'_>, text: String) -> Res<ImportPreview> {
    let app = app.inner().clone();
    blocking(move || {
        let list = aviary_core::lists::decode(&text)?;
        let cat = catalog_for(&app, true);
        with_target(&app, |s, t| {
            let state = s.engine.state(t)?;
            Ok(aviary_core::lists::preview(
                list,
                &cat,
                &s.config.sources,
                &state,
            ))
        })
    })
    .await
}

/// Another install's active list, ready to import here: what "Import from another install" offers.
#[derive(serde::Serialize)]
struct OtherInstallList {
    id: String,
    label: String,
    /// Build name of that install (e.g. LarpCity).
    build: String,
    /// The same list as a share line, so a later import re-reads it once new sources are added.
    code: String,
    preview: ImportPreview,
}

/// The other installs aVIary manages, each with the mods of its active list as importing them into
/// the current install would go. Installs whose list has no mods to bring along are left out.
#[tauri::command]
async fn other_install_lists(app: AppState<'_>) -> Res<Vec<OtherInstallList>> {
    let app = app.inner().clone();
    blocking(move || {
        let cat = catalog_for(&app, true);
        let s = lock(&app.session);
        let builds = s.builds_offline();
        let here = s.target(&builds, None)?;
        let here_state = s.engine.state(here)?;
        let mut out = vec![];
        for i in &s.config.installs {
            if i.id == here.install.id {
                continue;
            }
            let Ok(t) = s.target(&builds, Some(&i.id)) else {
                continue;
            };
            let state = s.engine.state(t)?;
            let build = t.build.family.clone().unwrap_or_else(|| t.build.id.clone());
            let shared = aviary_core::lists::active_shared(&state, &cat, &s.config.sources, &build);
            if shared.mods.is_empty() {
                continue;
            }
            let code = aviary_core::lists::encode(&shared);
            let preview = aviary_core::lists::preview(shared, &cat, &s.config.sources, &here_state);
            out.push(OtherInstallList {
                id: i.id.clone(),
                label: i.label.clone(),
                build: t.build.name.clone(),
                code,
                preview,
            });
        }
        Ok(out)
    })
    .await
}

/// Starts one of a mod's own programs (a co-op launcher, a companion app). Only a file aVIary placed
/// for that mod and that is unchanged since; it runs from its own folder and aVIary does not wait.
#[tauri::command]
async fn launch_program(app: AppState<'_>, key: String, index: usize) -> Res<()> {
    let app = app.inner().clone();
    blocking(move || {
        let s = lock(&app.session);
        let builds = s.builds_offline();
        let t = s.target(&builds, None)?;
        let p = s.engine.program(t, &key, index)?;
        drop(s);
        log::info!("starting a program of {key}");
        spawn(&p).map(|_| ())
    })
    .await
}

/// Runs the installer of a mod that only its own installer can put in place, and waits until the
/// user closes it. Returns whether the mod is there now (`None` when that is not known).
#[tauri::command]
async fn run_installer(app: AppState<'_>, key: String, uninstall: bool) -> Res<Option<bool>> {
    let app = app.inner().clone();
    blocking(move || {
        let cat = catalog_for(&app, false);
        let s = lock(&app.session);
        let builds = cat.builds.clone();
        let t = s.target(&builds, None)?;
        let p = s.engine.installer(t, &cat, &key, uninstall)?;
        drop(s);
        log::info!("running the installer of {key} (uninstall: {uninstall})");
        let status = spawn(&p)?
            .wait()
            .map_err(|e| UiError::from(e.to_string()))?;
        let s = lock(&app.session);
        let t = s.target(&builds, None)?;
        let placed = s.engine.installer_placed(t, &cat, &key)?;
        log::info!("the installer of {key} closed ({status}), placed: {placed:?}");
        Ok(placed)
    })
    .await
}

/// What setting up an extra part of a mod needs (disk space), before it starts.
#[tauri::command]
async fn extra_plan(
    app: AppState<'_>,
    key: String,
    id: String,
) -> Res<aviary_core::extras::ExtraPlan> {
    let app = app.inner().clone();
    blocking(move || {
        let cat = catalog_for(&app, false);
        let s = lock(&app.session);
        let builds = cat.builds.clone();
        let t = s.target(&builds, None)?;
        Ok(s.engine.extra_plan(t, &cat, &key, &id)?)
    })
    .await
}

#[derive(Clone, Serialize)]
struct ExtraLog {
    key: String,
    id: String,
    line: String,
}

/// Sets up an extra part of a mod (e.g. local voices). Takes minutes; its output comes as
/// `extra-log` events. The session stays free meanwhile.
#[tauri::command]
async fn install_extra(handle: AppHandle, app: AppState<'_>, key: String, id: String) -> Res<()> {
    let app = app.inner().clone();
    if app.extra_busy.swap(true, Ordering::SeqCst) {
        return Err(UiError::from(
            "Another part is being set up; wait until it is done.".to_string(),
        ));
    }
    app.extra_stop.store(false, Ordering::SeqCst);
    let app2 = app.clone();
    let r = blocking(move || {
        let _job = lock(&app2.job_lock);
        let cat = catalog_for(&app2, false);
        let (engine, install) = {
            let s = lock(&app2.session);
            let install = s.install(None)?.clone();
            let e = aviary_core::engine::Engine::new(
                s.engine.dirs.clone(),
                s.engine.http.clone(),
                s.engine.probe.clone(),
            );
            (e, install)
        };
        let build = cat
            .build(&install.build_id)
            .cloned()
            .ok_or_else(|| UiError::from(format!("unknown build '{}'", install.build_id)))?;
        let t = aviary_core::engine::Target {
            install: &install,
            build: &build,
        };
        log::info!("setting up extra {id} of {key}");
        let log_line = |line: &str| {
            let _ = handle.emit(
                "extra-log",
                ExtraLog {
                    key: key.clone(),
                    id: id.clone(),
                    line: aviary_core::paths::redact(line),
                },
            );
        };
        Ok(engine.install_extra(t, &cat, &key, &id, &log_line, &app2.extra_stop)?)
    })
    .await;
    app.extra_busy.store(false, Ordering::SeqCst);
    r
}

#[tauri::command]
fn cancel_extra(app: AppState<'_>) {
    app.extra_stop.store(true, Ordering::SeqCst);
}

#[tauri::command]
async fn remove_extra(app: AppState<'_>, key: String, id: String) -> Res<()> {
    let app = app.inner().clone();
    blocking(move || {
        let _job = lock(&app.job_lock);
        let s = lock(&app.session);
        let builds = s.builds_offline();
        let t = s.target(&builds, None)?;
        Ok(s.engine.remove_extra(t, &key, &id)?)
    })
    .await
}

fn spawn(p: &aviary_core::engine::RunProgram) -> Res<std::process::Child> {
    let mut cmd = std::process::Command::new(&p.path);
    cmd.args(&p.args);
    if let Some(dir) = p.path.parent() {
        cmd.current_dir(dir);
    }
    cmd.spawn().map_err(|e| {
        if e.raw_os_error() == Some(740) {
            UiError::from("This program asks for administrator rights, which aVIary does not give. Start it yourself from its folder if you trust it.".to_string())
        } else {
            UiError::from(e.to_string())
        }
    })
}

#[tauri::command]
async fn set_foreign_enabled(app: AppState<'_>, path: String, enabled: bool) -> Res<()> {
    let app = app.inner().clone();
    blocking(move || {
        let _job = lock(&app.job_lock);
        let s = lock(&app.session);
        let builds = s.builds_offline();
        let t = s.target(&builds, None)?;
        Ok(s.engine.set_foreign_enabled(t, &path, enabled)?)
    })
    .await
}

#[tauri::command]
async fn safe_mode(app: AppState<'_>, on: bool) -> Res<()> {
    let app = app.inner().clone();
    blocking(move || {
        let _job = lock(&app.job_lock);
        let s = lock(&app.session);
        let builds = s.builds_offline();
        let t = s.target(&builds, None)?;
        if on {
            s.engine.safe_mode_on(t)?;
        } else {
            s.engine.safe_mode_off(t)?;
        }
        Ok(())
    })
    .await
}

#[tauri::command]
async fn fix(handle: AppHandle, app: AppState<'_>, key: String) -> Res<Report> {
    let app = app.inner().clone();
    let app2 = app.clone();
    let cancel = Cancel::new();
    blocking(move || {
        let _job = lock(&app2.job_lock);
        let _token = JobToken::set(&app2, &cancel);
        let cat = catalog_for(&app2, false);
        let (dirs, http, probe, install, build) = {
            let s = lock(&app2.session);
            let builds = cat.builds.clone();
            let t = s.target(&builds, None)?;
            (
                s.engine.dirs.clone(),
                s.engine.http.clone(),
                s.engine.probe.clone(),
                t.install.clone(),
                t.build.clone(),
            )
        };
        let engine = Engine::new(dirs, http, probe).with_cancel(cancel);
        let t = Target {
            install: &install,
            build: &build,
        };
        let progress = progress_emitter(handle);
        Ok(engine.fix(t, &cat, &key, &progress)?)
    })
    .await
}

/// Stop the running download/apply/update/fix (if any) at its next check.
#[tauri::command]
async fn cancel_job(app: AppState<'_>) -> Res<()> {
    if let Some(cancel) = lock(&app.job_cancel).as_ref() {
        cancel.cancel();
    }
    Ok(())
}

/// Starts the game: the build's own launcher, or Americas Launcher for a build it set up. `false` when
/// neither is known.
#[tauri::command]
async fn play(handle: AppHandle, app: AppState<'_>) -> Res<bool> {
    let app = app.inner().clone();
    let target = blocking(move || {
        let s = lock(&app.session);
        let builds = s.builds_offline();
        let t = s.target(&builds, None)?;
        s.engine.guard(t).map_err(UiError::from)?;
        Ok(s.play_target(t))
    })
    .await?;
    match target {
        Some(p) => {
            handle
                .opener()
                .open_path(p.to_string_lossy(), None::<&str>)
                .map_err(|e| UiError::from(e.to_string()))?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// Opens the folder a mod is in, or the one most mods are in.
#[tauri::command]
async fn open_mods_folder(handle: AppHandle, app: AppState<'_>, key: Option<String>) -> Res<()> {
    let app = app.inner().clone();
    let dir = blocking(move || {
        let s = lock(&app.session);
        let builds = s.builds_offline();
        let t = s.target(&builds, None)?;
        Ok(s.engine.folder_to_show(t, key.as_deref())?)
    })
    .await?;
    handle
        .opener()
        .open_path(dir.to_string_lossy(), None::<&str>)
        .map_err(|e| UiError::from(e.to_string()))
}

/// Opens a web page. Only the hosts mods come from (GitHub and the trusted Gitea hosts), so
/// content from mod lists cannot open arbitrary sites.
#[tauri::command]
fn open_link(handle: AppHandle, url: String) -> Res<()> {
    if !aviary_core::forge::trusted_web(&url) {
        return Err(UiError {
            kind: "invalid".into(),
            detail: "only links to GitHub and the mod hosts aVIary knows can be opened".into(),
        });
    }
    handle
        .opener()
        .open_url(url, None::<&str>)
        .map_err(|e| UiError::from(e.to_string()))
}

#[derive(Serialize)]
struct SourceView {
    id: String,
    name: String,
    kind: String,
    detail: String,
    enabled: bool,
    removable: bool,
    /// Test versions are offered too (GitHub only).
    prereleases: bool,
}

fn sources_view(s: &Session) -> Vec<SourceView> {
    let mut v = vec![SourceView {
        id: OFFICIAL_ID.into(),
        name: "aVIary".into(),
        kind: "official".into(),
        detail: "github.com/CrumbleCode/aVIary-registry".into(),
        enabled: true,
        removable: false,
        prereleases: false,
    }];
    for src in &s.config.sources {
        let (kind, detail) = match &src.kind {
            SourceKind::Registry { url, public_key } => (
                if public_key.is_some() {
                    "registry_signed"
                } else {
                    "registry"
                },
                url.clone(),
            ),
            SourceKind::Github { owner, repo, .. } => {
                ("github", format!("github.com/{owner}/{repo}"))
            }
        };
        v.push(SourceView {
            id: src.id.clone(),
            name: src.name.clone(),
            kind: kind.into(),
            detail,
            enabled: src.enabled,
            removable: true,
            prereleases: matches!(
                src.kind,
                SourceKind::Github {
                    prereleases: true,
                    ..
                }
            ),
        });
    }
    v
}

#[tauri::command]
async fn sources(app: AppState<'_>) -> Res<Vec<SourceView>> {
    let app = app.inner().clone();
    blocking(move || Ok(sources_view(&lock(&app.session)))).await
}

#[tauri::command]
async fn add_source(
    app: AppState<'_>,
    url: String,
    public_key: Option<String>,
) -> Res<Vec<SourceView>> {
    let app = app.inner().clone();
    blocking(move || {
        let url = url.trim().to_string();
        let src = if url.contains("github.com/") && !url.ends_with(".json") {
            github_source_from_url(&url)?
        } else {
            if !url.starts_with("https://") {
                return Err(aviary_core::Error::Invalid(
                    "the link must start with https://".into(),
                )
                .into());
            }
            SourceConfig {
                id: format!(
                    "list-{}",
                    &aviary_core::crypto::sha256_bytes(url.as_bytes())[..8]
                ),
                name: url
                    .trim_start_matches("https://")
                    .split('/')
                    .next()
                    .unwrap_or("list")
                    .to_string(),
                kind: SourceKind::Registry {
                    url,
                    public_key: public_key.filter(|k| !k.trim().is_empty()),
                },
                enabled: true,
            }
        };
        let mut s = lock(&app.session);
        if !s.config.sources.iter().any(|x| x.id == src.id) {
            s.config.sources.push(src);
            s.save()?;
        }
        store_catalog(&app, None);
        Ok(sources_view(&s))
    })
    .await
}

#[tauri::command]
async fn set_source(
    app: AppState<'_>,
    id: String,
    enabled: Option<bool>,
    remove: bool,
) -> Res<Vec<SourceView>> {
    let app = app.inner().clone();
    blocking(move || {
        let mut s = lock(&app.session);
        if remove {
            s.config.sources.retain(|x| x.id != id);
        } else if let Some(e) = enabled
            && let Some(src) = s.config.sources.iter_mut().find(|x| x.id == id)
        {
            src.enabled = e;
        }
        s.save()?;
        store_catalog(&app, None);
        Ok(sources_view(&s))
    })
    .await
}

/// A mod behind a GitHub link, before it is followed.
#[derive(Serialize)]
struct RepoLook {
    #[serde(rename = "mod")]
    found: CatalogMod,
    /// The same mod in aVIary's own list.
    known: Option<String>,
    /// It is followed already.
    followed: bool,
}

#[tauri::command]
async fn modder_refresh(app: AppState<'_>, id: String) -> Res<CatalogMod> {
    let app = app.inner().clone();
    blocking(move || {
        let _loading = lock(&app.catalog_load);
        let (http, dirs, src, build, generation) = {
            let s = lock(&app.session);
            let src = s
                .config
                .sources
                .iter()
                .find(|x| x.id == id && x.enabled && matches!(&x.kind, SourceKind::Github { .. }))
                .ok_or_else(|| aviary_core::Error::NotFound(id.clone()))?;
            (
                s.engine.http.clone(),
                s.dirs.clone(),
                src.clone(),
                s.config.active_install().map(|i| i.build_id.clone()),
                app.catalog_generation.load(Ordering::SeqCst),
            )
        };
        if !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        {
            return Err("Invalid GitHub source identifier".to_string().into());
        }
        let marker = dirs.cache().join(format!("gh-{id}-releases.json.asked"));
        match std::fs::remove_file(&marker) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.to_string().into()),
        }
        let found = look_up(http.as_ref(), &dirs, &src, build.as_deref())?;
        if !marker.is_file() {
            return Err(
                "GitHub did not confirm the release list. Keeping cached versions."
                    .to_string()
                    .into(),
            );
        }
        let mut slot = lock(&app.catalog);
        if app.catalog_generation.load(Ordering::SeqCst) != generation {
            return Err("Sources changed during refresh. Try again."
                .to_string()
                .into());
        }
        if let Some(cat) = slot.as_mut() {
            let c = Arc::make_mut(cat);
            c.mods.retain(|m| m.source_id != id);
            c.mods.push(found.clone());
            let fits = c
                .builds
                .iter()
                .map(|b| (b.id.clone(), aviary_core::compat::fit(c, &found, b)))
                .collect();
            c.mods.last_mut().unwrap().fit = fits;
            c.problems.retain(|p| p.source_id != id);
        }
        Ok(found)
    })
    .await
}

#[tauri::command]
async fn look_up_repo(app: AppState<'_>, url: String) -> Res<RepoLook> {
    let app = app.inner().clone();
    blocking(move || {
        let src = github_source_from_url(&url)?;
        let cat = catalog_for(&app, false);
        let known = cat
            .mods
            .iter()
            .find(|m| {
                m.source_id == OFFICIAL_ID
                    && aviary_core::validate::github_owner_repo(&m.entry.homepage)
                        .is_some_and(|(o, r)| format!("{o}/{r}").eq_ignore_ascii_case(&src.name))
            })
            .map(|m| m.key.clone());
        let (dirs, http, build, followed) = {
            let s = lock(&app.session);
            (
                s.dirs.clone(),
                s.engine.http.clone(),
                s.config.active_install().map(|i| i.build_id.clone()),
                s.config.sources.iter().any(|x| x.id == src.id && x.enabled),
            )
        };
        let found = look_up(http.as_ref(), &dirs, &src, build.as_deref())?;
        Ok(RepoLook {
            found,
            known,
            followed,
        })
    })
    .await
}

/// Whether test versions of a followed mod are offered.
#[tauri::command]
async fn set_prereleases(app: AppState<'_>, id: String, on: bool) -> Res<Vec<SourceView>> {
    let app = app.inner().clone();
    blocking(move || {
        let mut s = lock(&app.session);
        for x in s.config.sources.iter_mut().filter(|x| x.id == id) {
            if let SourceKind::Github { prereleases, .. } = &mut x.kind {
                *prereleases = on;
            }
        }
        s.save()?;
        store_catalog(&app, None);
        Ok(sources_view(&s))
    })
    .await
}

/// What aVIary makes of a file from the player's computer. Nothing is kept yet.
#[tauri::command]
async fn look_at_file(app: AppState<'_>, path: String, place: Option<Place>) -> Res<FileLook> {
    let app = app.inner().clone();
    blocking(move || {
        let cat = catalog_for(&app, false);
        let dirs = lock(&app.session).dirs.clone();
        Ok(own::look(&dirs, &cat, Path::new(&path), place)?)
    })
    .await
}

#[derive(Serialize)]
struct AddedFile {
    key: String,
    version: String,
    catalog: Arc<Catalog>,
}

/// The catalog after a change to the player's own files, without going online.
fn own_changed(app: &App) -> Arc<Catalog> {
    let cat = catalog_for(app, false);
    let dirs = lock(&app.session).dirs.clone();
    let cat = Arc::new(with_own(Arc::unwrap_or_clone(cat), &dirs));
    store_catalog(app, Some(cat.clone()));
    cat
}

/// Keeps a file as a mod, or as a new version of the mod `into`.
#[tauri::command]
async fn add_file(
    app: AppState<'_>,
    path: String,
    name: String,
    version: String,
    place: Option<Place>,
    into: Option<String>,
) -> Res<AddedFile> {
    let app = app.inner().clone();
    blocking(move || {
        let dirs = lock(&app.session).dirs.clone();
        let (key, version) = own::add(
            &dirs,
            Path::new(&path),
            &name,
            &version,
            place,
            into.as_deref(),
        )?;
        Ok(AddedFile {
            key,
            version,
            catalog: own_changed(&app),
        })
    })
    .await
}

#[tauri::command]
async fn remove_file(app: AppState<'_>, key: String) -> Res<Arc<Catalog>> {
    let app = app.inner().clone();
    blocking(move || {
        let dirs = lock(&app.session).dirs.clone();
        own::remove(&dirs, &key)?;
        Ok(own_changed(&app))
    })
    .await
}

#[derive(Serialize)]
struct Storage {
    library_bytes: u64,
}

#[tauri::command]
async fn storage(app: AppState<'_>) -> Res<Storage> {
    let app = app.inner().clone();
    blocking(move || {
        Ok(Storage {
            library_bytes: aviary_core::library::size(&lock(&app.session).dirs),
        })
    })
    .await
}

/// Removes downloaded copies that no install uses any more.
#[tauri::command]
async fn clean_up(app: AppState<'_>) -> Res<Storage> {
    let app = app.inner().clone();
    blocking(move || {
        let s = lock(&app.session);
        let mut in_use: Vec<(String, String)> = vec![];
        for i in &s.config.installs {
            if let Ok(st) = aviary_core::state::InstallState::load(&s.dirs, &i.id) {
                in_use.extend(st.mods.values().map(|m| (m.key.clone(), m.version.clone())));
            }
        }
        if let Ok(rd) = std::fs::read_dir(s.dirs.library()) {
            for e in rd.flatten() {
                let key_dir = e.file_name().to_string_lossy().to_string();
                let keep: Vec<&str> = in_use
                    .iter()
                    .filter(|(k, _)| {
                        k.replace(
                            |c: char| !(c.is_ascii_alphanumeric() || "-_.+".contains(c)),
                            "_",
                        ) == key_dir
                    })
                    .map(|(_, v)| v.as_str())
                    .collect();
                let _ = aviary_core::library::prune(&s.dirs, &key_dir, &keep, 0);
                let _ = std::fs::remove_dir(e.path());
            }
        }
        let _ = aviary_core::archive::remove_tree(&s.dirs.downloads());
        Ok(Storage {
            library_bytes: aviary_core::library::size(&s.dirs),
        })
    })
    .await
}

/// Text the user can paste when asking for help. Their user name is replaced by %USERPROFILE%.
#[tauri::command]
async fn diagnostics(app: AppState<'_>) -> Res<String> {
    let app = app.inner().clone();
    blocking(move || {
        let s = lock(&app.session);
        let mut out = format!(
            "aVIary {}\nWindows: {}\n\n",
            aviary_core::VERSION,
            std::env::consts::OS
        );
        out.push_str(&format!(
            "Language: {:?}, theme: {}\n",
            s.config.language, s.config.theme
        ));
        out.push_str(&format!(
            "Americas Launcher import: {:?}\n\nGames:\n",
            s.config.americas_import
        ));
        let builds = s.builds_offline();
        for i in &s.config.installs {
            let active = if s.config.active.as_deref() == Some(i.id.as_str()) {
                "*"
            } else {
                " "
            };
            out.push_str(&format!(
                "{active} {} [{}] {}\n",
                i.label,
                i.build_id,
                i.exe.display()
            ));
            if let Some(b) = builds.iter().find(|b| b.id == i.build_id) {
                let t = aviary_core::engine::Target {
                    install: i,
                    build: b,
                };
                if let Ok(st) = s.engine.state(t) {
                    for m in st.mods.values() {
                        out.push_str(&format!(
                            "    {} {} {}\n",
                            if m.enabled { "on " } else { "off" },
                            m.key,
                            m.version
                        ));
                    }
                }
            }
        }
        out.push_str("\nSources:\n");
        for src in sources_view(&s) {
            out.push_str(&format!(
                "  {} ({}) {}\n",
                src.name,
                src.kind,
                if src.enabled { "" } else { "off" }
            ));
        }
        let log = s.dirs.logs().join("aviary.log");
        if let Ok(text) = std::fs::read_to_string(log) {
            out.push_str("\nRecent log:\n");
            let lines: Vec<&str> = text.lines().collect();
            for l in &lines[lines.len().saturating_sub(40)..] {
                out.push_str(l);
                out.push('\n');
            }
        }
        Ok(aviary_core::paths::redact(&out))
    })
    .await
}

// ---------- Comments and votes ----------

/// Runs a call to the comments service off the UI thread.
async fn community<T: Send + 'static>(
    app: AppState<'_>,
    f: impl FnOnce(&Community) -> aviary_core::Result<T> + Send + 'static,
) -> Res<T> {
    let app = app.inner().clone();
    blocking(move || {
        let c = app
            .community
            .as_ref()
            .ok_or_else(|| aviary_core::Error::Community("offline".into()))?;
        Ok(f(c)?)
    })
    .await
}

#[derive(Serialize)]
struct CommunityState {
    /// Whether this version of aVIary has comments at all.
    on: bool,
    me: Option<Me>,
}

#[tauri::command]
async fn community_state(app: AppState<'_>) -> Res<CommunityState> {
    let app = app.inner().clone();
    blocking(move || {
        Ok(CommunityState {
            on: app.community.is_some(),
            me: app.community.as_ref().and_then(Community::me),
        })
    })
    .await
}

#[tauri::command]
async fn community_read(
    app: AppState<'_>,
    mod_id: String,
    before: Option<u64>,
) -> Res<serde_json::Value> {
    community(app, move |c| c.read(&mod_id, before)).await
}

#[tauri::command]
async fn community_write(
    app: AppState<'_>,
    mod_id: String,
    body: String,
    build: Option<String>,
    version: Option<String>,
) -> Res<serde_json::Value> {
    community(app, move |c| {
        c.write(&mod_id, &body, build.as_deref(), version.as_deref())
    })
    .await
}

#[tauri::command]
async fn community_remove(app: AppState<'_>, id: u64) -> Res<()> {
    community(app, move |c| c.remove(id)).await
}

#[tauri::command]
async fn community_report(app: AppState<'_>, id: u64) -> Res<()> {
    community(app, move |c| c.report(id)).await
}

#[tauri::command]
async fn community_vote(
    app: AppState<'_>,
    mod_id: String,
    build: String,
    version: Option<String>,
    works: Option<bool>,
) -> Res<()> {
    community(app, move |c| {
        c.vote(&mod_id, &build, version.as_deref(), works)
    })
    .await
}

#[tauri::command]
async fn community_providers(app: AppState<'_>) -> Res<Vec<String>> {
    community(app, |c| c.providers()).await
}

/// Opens the sign-in page in the player's browser.
#[tauri::command]
async fn community_login(handle: AppHandle, app: AppState<'_>, provider: String) -> Res<()> {
    let url = community(app, move |c| c.login(&provider)).await?;
    handle
        .opener()
        .open_url(url, None::<&str>)
        .map_err(|e| UiError::from(e.to_string()))
}

#[tauri::command]
async fn community_finish(app: AppState<'_>, code: String) -> Res<Me> {
    community(app, move |c| c.finish(&code)).await
}

#[tauri::command]
async fn community_logout(app: AppState<'_>) -> Res<()> {
    community(app, |c| c.logout()).await
}

#[tauri::command]
async fn community_forget(app: AppState<'_>) -> Res<()> {
    community(app, |c| c.forget()).await
}

#[tauri::command]
async fn community_review(app: AppState<'_>) -> Res<serde_json::Value> {
    community(app, |c| c.review()).await
}

#[tauri::command]
async fn community_decide(app: AppState<'_>, id: u64, show: bool, ban: bool) -> Res<()> {
    community(app, move |c| c.decide(id, show, ban)).await
}

// ---------- Favourites ----------

type FavoriteList = std::collections::BTreeMap<String, Favorite>;

#[tauri::command]
async fn favorite_list(app: AppState<'_>) -> Res<FavoriteList> {
    let app = app.inner().clone();
    blocking(move || Ok(app.favorites.list())).await
}

#[tauri::command]
async fn favorite_set(app: AppState<'_>, key: String, name: String, on: bool) -> Res<FavoriteList> {
    let app = app.inner().clone();
    blocking(move || Ok(app.favorites.set(&key, &name, on)?)).await
}

/// Tells the service about new favourites; gives the new numbers of those mods.
#[tauri::command]
async fn favorite_send(
    app: AppState<'_>,
) -> Res<std::collections::BTreeMap<String, FavoriteCount>> {
    let all = app.inner().clone();
    community(app, move |c| all.favorites.send(c)).await
}

#[tauri::command]
async fn favorite_counts(app: AppState<'_>) -> Res<FavoriteCounts> {
    let all = app.inner().clone();
    community(app, move |c| all.favorites.counts(c)).await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = since_start();
    let session = match Session::open() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("aVIary could not open its data folder: {e}");
            std::process::exit(1);
        }
    };
    let logs = session.dirs.logs();
    let community = Community::open(&session.dirs.home);
    let favorites = Favorites::open(&session.dirs.home);
    let state = Arc::new(App {
        session: Mutex::new(session),
        catalog: Mutex::new(None),
        catalog_load: Mutex::new(()),
        catalog_generation: AtomicU64::new(0),
        leftovers_cleaned: AtomicBool::new(false),
        scan_stop: AtomicBool::new(false),
        links: Mutex::new(links_in(&std::env::args().collect::<Vec<_>>())),
        extra_stop: Arc::new(AtomicBool::new(false)),
        extra_busy: AtomicBool::new(false),
        job_cancel: Mutex::new(None),
        job_lock: Mutex::new(()),
        community,
        favorites,
    });

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            let links = links_in(&args);
            if !links.is_empty() {
                if let Some(st) = app.try_state::<Arc<App>>() {
                    lock(&st.links).extend(links);
                }
                let _ = app.emit("links", ());
            }
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(
            tauri_plugin_log::Builder::default()
                .level(log::LevelFilter::Info)
                .targets([
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Folder {
                        path: logs,
                        file_name: Some("aviary".into()),
                    }),
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout),
                ])
                .max_file_size(2_000_000)
                .build(),
        )
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            set_prefs,
            americas_preview,
            americas_import,
            scan,
            scan_stop,
            resolve_folder,
            add_install,
            remove_install,
            set_active,
            catalog,
            catalog_cached,
            installed,
            plan_install,
            apply,
            set_enabled,
            update_mod,
            prefetch_mod,
            refresh_installed,
            previous_version,
            uninstall,
            launch_program,
            take_links,
            community_state,
            community_read,
            community_write,
            community_remove,
            community_report,
            community_vote,
            community_providers,
            community_login,
            community_finish,
            community_logout,
            community_forget,
            community_review,
            community_decide,
            favorite_list,
            favorite_set,
            favorite_send,
            favorite_counts,
            set_pinned,
            mod_lists,
            save_list,
            rename_list,
            delete_list,
            switch_list,
            export_list,
            import_preview,
            other_install_lists,
            run_installer,
            extra_plan,
            install_extra,
            cancel_extra,
            remove_extra,
            cancel_job,
            set_foreign_enabled,
            safe_mode,
            fix,
            play,
            open_mods_folder,
            open_link,
            sources,
            add_source,
            set_source,
            modder_archive,
            modder_scan,
            modder_switch,
            modder_folder,
            modder_log,
            modder_refresh,
            look_up_repo,
            set_prereleases,
            look_at_file,
            add_file,
            remove_file,
            storage,
            clean_up,
            diagnostics,
        ])
        .run(tauri::generate_context!())
        .expect("error while running aVIary");
}

#[tauri::command]
async fn modder_scan(app: AppState<'_>) -> Res<(bool, Vec<(String, String, String)>)> {
    let app = app.inner().clone();
    blocking(move || {
        let s = lock(&app.session);
        let b = s.builds_offline();
        let t = s.target(&b, None)?;
        Ok((s.engine.guard(t).is_err(), s.engine.component_scan(t)?))
    })
    .await
}

#[tauri::command]
async fn modder_switch(app: AppState<'_>, key: String, path: String, enabled: bool) -> Res<()> {
    let app = app.inner().clone();
    blocking(move || {
        let _job = lock(&app.job_lock);
        let s = lock(&app.session);
        let b = s.builds_offline();
        let t = s.target(&b, None)?;
        Ok(s.engine.switch_component(t, &key, &path, enabled)?)
    })
    .await
}

#[tauri::command]
async fn modder_folder(
    handle: AppHandle,
    app: AppState<'_>,
    key: String,
    path: Option<String>,
) -> Res<()> {
    let app = app.inner().clone();
    let dir = blocking(move || {
        let s = lock(&app.session);
        let b = s.builds_offline();
        let t = s.target(&b, None)?;
        let state = s.engine.state(t)?;
        let roots = t.roots();
        let dir = state
            .mods
            .get(&key)
            .into_iter()
            .flat_map(|m| &m.files)
            .filter(|f| path.as_ref().is_none_or(|p| f.path.to_string() == *p))
            .find_map(|f| {
                f.path
                    .resolve(&roots)
                    .parent()
                    .filter(|d| d.is_dir())
                    .map(Path::to_path_buf)
            })
            .ok_or_else(|| "No installed folder found".to_string())?;
        Ok(dir)
    })
    .await?;
    handle
        .opener()
        .open_path(dir.to_string_lossy(), None::<&str>)
        .map_err(|e| UiError::from(e.to_string()))
}

#[tauri::command]
async fn modder_log(app: AppState<'_>, filter: String, key: Option<String>) -> Res<String> {
    use std::io::{Read, Seek, SeekFrom};
    let app = app.inner().clone();
    blocking(move || {
        use aviary_core::modder_debug::{aliases, issue, mentions};
        let (dir, keys) = {
            let s = lock(&app.session);
            let b = s.builds_offline();
            let t = s.target(&b, None)?;
            let keys = if let Some(id) = key.as_ref() {
                let state = s.engine.state(t)?;
                let m = state
                    .mods
                    .get(id)
                    .ok_or_else(|| "Mod no longer installed".to_string())?;
                let names = m
                    .files
                    .iter()
                    .map(|f| f.path.file_name().to_string())
                    .collect::<Vec<_>>();
                aliases(&m.name, &names)
            } else {
                Vec::new()
            };
            (t.roots().exe, keys)
        };
        let term = filter.trim().to_lowercase();
        let mut files = vec![dir.join("vise.log")];
        if (key.is_some() || !term.is_empty())
            && let Ok(rd) = std::fs::read_dir(&dir)
        {
            files.extend(
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| {
                        let name = p
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_lowercase();
                        name.ends_with(".log")
                            && name != "vise.log"
                            && (if key.is_some() {
                                mentions(&name, &keys)
                            } else {
                                name.contains(&term)
                            })
                    })
                    .take(5),
            );
        }
        let mut result = String::new();
        let mut read_count = 0;
        for (i, p) in files.iter().enumerate() {
            if p.is_symlink() || !p.is_file() {
                continue;
            }
            let Ok(mut f) = std::fs::File::open(p) else {
                continue;
            };
            let Ok(meta) = f.metadata() else { continue };
            if f.seek(SeekFrom::Start(meta.len().saturating_sub(262144)))
                .is_err()
            {
                continue;
            }
            let mut data = Vec::new();
            if f.take(262144).read_to_end(&mut data).is_err() {
                continue;
            }
            let log = String::from_utf8_lossy(&data);
            read_count += 1;
            let lines = log
                .lines()
                .rev()
                .filter(|l| {
                    if key.is_some() {
                        issue(l) && (i != 0 || mentions(l, &keys))
                    } else {
                        i != 0 || l.to_lowercase().contains(&term)
                    }
                })
                .take(100)
                .collect::<Vec<_>>();
            if !lines.is_empty() {
                result.push_str(&format!(
                    "--- {} ---\n",
                    p.file_name().unwrap_or_default().to_string_lossy()
                ));
                for line in lines.into_iter().rev() {
                    result.extend(line.chars().take(800));
                    result.push('\n');
                }
            }
        }
        if key.is_some() && result.is_empty() {
            result = if read_count == 0 {
                "No readable VISE or matching plugin logs found."
            } else {
                "No matching warnings or errors in recent log tails."
            }
            .into();
        }
        Ok(aviary_core::paths::redact(&result))
    })
    .await
}

#[tauri::command]
async fn modder_archive(app: AppState<'_>, id: String, branch: String) -> Res<String> {
    let app = app.inner().clone();
    blocking(move || {
        if branch.len() > 160
            || branch.split('/').any(|p| {
                p.is_empty()
                    || p.starts_with('.')
                    || p.contains("..")
                    || !p
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            })
        {
            return Err("Invalid branch name".to_string().into());
        }
        let _job = lock(&app.job_lock);
        let (http, dir, url) = {
            let s = lock(&app.session);
            let source = s
                .config
                .sources
                .iter()
                .find(|x| x.id == id && x.enabled)
                .ok_or_else(|| aviary_core::Error::NotFound(id.clone()))?;
            let SourceKind::Github { owner, repo, .. } = &source.kind else {
                return Err("GitHub repository required".to_string().into());
            };
            if [owner, repo].iter().any(|part| {
                part.is_empty()
                    || part.starts_with('.')
                    || !part
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
            }) {
                return Err("Invalid repository".to_string().into());
            }
            (
                s.engine.http.clone(),
                s.dirs.cache().join("modder"),
                format!("https://github.com/{owner}/{repo}/archive/refs/heads/{branch}.zip"),
            )
        };
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let file = dir.join(format!("source-{stamp}.zip"));
        if let Err(e) = http.download(&url, &[], &file, 128 * 1024 * 1024, &|_, _| {}) {
            let _ = std::fs::remove_file(&file);
            return Err(e.into());
        }
        Ok(file.to_string_lossy().into_owned())
    })
    .await
}
