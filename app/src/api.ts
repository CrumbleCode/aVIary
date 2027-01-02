// Typed wrappers around the Rust commands. Types mirror the serde shapes in aviary-core.
import type { Counted, FavoriteCounts } from './favorites'
import { invoke } from '@tauri-apps/api/core'

export type Text = Record<string, string>
export type Trust = 'checked' | 'signed' | 'unverified'
export type BuildStatus = 'works' | 'untested' | 'broken'

export interface BuildDef {
  id: string
  name: string
  exe: string[]
  mods_dirs: string[]
  processes: string[]
  exe_files?: boolean
}

export interface ModVersion {
  version: string
  released: string
  asset: { url: string; sha256: string; size: number }
  builds: Record<string, BuildStatus>
  install: { from: string; to: string; program?: boolean }[]
  keep_on_update: string[]
  launch?: { from: string; label: Text }[]
  installer?: { file: string; install_args?: string[]; uninstall_args?: string[]; uninstall_help?: Text }
  ini?: { file: string; section: string; key: string; value: string }[]
  extras?: ExtraSpec[]
  reviewed?: { by: string; on: string; notes: string }
  changelog?: Text
  available?: boolean
}

export interface ModEntry {
  id: string
  name: string
  author: string
  homepage: string
  license: string
  kind: 'mod' | 'framework'
  category: string[]
  summary: Text
  description: Text
  how_to_use: Text
  images: string[]
  claims: { files: string[]; hotkeys: string[] }
  requires: { id: string; min?: string }[]
  conflicts: string[]
  /** Mods that add to this one; they are installed along with it. */
  extensions?: string[]
  /** Older mods this one takes the place of. */
  replaces?: string[]
  versions: ModVersion[]
  downloads?: number
  repo_created?: string
  stars?: number
  forks?: number
  external_stats?: ExternalStats
}

/** Popularity numbers from a site other than GitHub, filled in by a curator. */
export interface ExternalStats {
  site: string
  url: string
  downloads?: number
  likes?: number
  checked: string
}

/** A mod the player gave a star. */
export interface Favorite {
  name: string
  at: number
}

/** How well a mod fits a build (computed by the engine, including the helpers it needs). */
export type Fit =
  | { fit: 'works' }
  | { fit: 'likely'; via: string }
  | { fit: 'untested' }
  | { fit: 'made_for'; builds: string[] }
  | { fit: 'broken' }
  | { fit: 'impossible'; reason: 'exe_files' | 'other_build' }

export interface CatalogMod {
  key: string
  source_id: string
  source_name: string
  trust: Trust
  entry: ModEntry
  /** Per build id. */
  fit?: Record<string, Fit>
}

export interface Catalog {
  builds: BuildDef[]
  mods: CatalogMod[]
  problems: { source_id: string; source_name: string; kind: string; detail: string }[]
  offline: boolean
  generated: string | null
}

export interface Install {
  id: string
  build_id: string
  exe: string
  label: string
  origin: 'scan' | 'americas_launcher' | 'manual'
  mods_dir?: string
  version?: string
}

export interface Boot {
  version: string
  first_run_done: boolean
  language: string | null
  theme: string
  safety_notice_seen: boolean
  installs: Install[]
  active: string | null
  americas_found: boolean
  americas_choice: 'imported' | 'declined' | null
  americas_launcher_exe: boolean
  sources_enabled: boolean
  /** Changes in one game are made in the others too. */
  same_mods: boolean
}

/** What making a game the same would do there, by name. */
export interface SameDifference {
  id: string
  label: string
  on: string[]
  off: string[]
  error: UiError | null
}

export interface SameResult {
  id: string
  label: string
  changed: string[]
  skipped: {
    key: string
    name: string
    why: 'not_in_list' | 'broken' | 'own_installer' | 'blocked' | 'conflict' | 'failed'
    detail?: string
  }[]
  error: UiError | null
}

export interface Detected {
  build_id: string
  build_name: string
  exe: string
  label: string
  has_mods_dir: boolean
}

export interface AlCandidate {
  build_id: string
  exe: string
  label: string
  mods_dir: string | null
  version: string | null
  preferred: boolean
}

export interface AlImport {
  config_path: string
  game_folder: string | null
  language: string | null
  candidates: AlCandidate[]
}

export interface ExtraSpec {
  id: string
  label: Text
  about?: Text
  disk_mb: number
}

export interface ExtraRecord {
  id: string
  dir: string
  spec: string
  installed_at: string
}

export interface ExtraPlan {
  need_bytes: number
  free_bytes: number | null
  enough_space: boolean
}

export interface InstalledMod {
  key: string
  id: string
  name: string
  source: string
  version: string
  enabled: boolean
  kind: 'mod' | 'framework'
  files: { path: string; sha256: string; size: number }[]
  requires: string[]
  installed_at: string
  how_to_use: Text
  programs?: { label: Text; path: string }[]
  installer?: { file: string; uninstall_args: string[]; uninstall_help: Text }
  extras?: ExtraRecord[]
  /** Set while it runs on another mod's copy of a helper (a ViceHook mod on VISE). */
  host?: { key: string; helper: string }
  provides?: { key: string; version: string; files?: string[] }[]
  /** Set on a helper switched off because this mod brings its own copy of it (ViceHook for VISE). */
  off_for?: string
}

export interface InstallState {
  mods: Record<string, InstalledMod>
  install_id: string
  safe_mode: { ours: string[]; foreign: string[]; since: string } | null
  pinned?: string[]
}

export interface ForeignFile {
  path: string
  name: string
  enabled: boolean
  size: number
  /** Name of the mod (VISE) whose own copy runs instead. */
  off_for?: string
  /** When the file came into this folder. */
  added?: string
  /** Its settings and logs, which go along when it is removed. */
  beside?: string[]
}

export interface Problem {
  key: string
  name: string
  path: string
  kind: 'missing' | 'changed'
}

export interface Installed {
  state: InstallState
  foreign: ForeignFile[]
  repair: { recovery: string | null; problems: Problem[]; roots_missing: boolean }
  build_id: string
  build_name: string
  mods_dir: string
  can_play: boolean
}

export type Action = 'install' | 'update' | 'enable' | 'nothing'

export interface PlannedMod {
  key: string
  name: string
  version: string
  action: Action
  dependency: boolean
  /** The mod it comes along with, as an extension. */
  extension_of?: string
  /** Installed mods that go because this one takes their place. */
  replaces?: string[]
  trust: Trust
  kind: 'mod' | 'framework'
}

export type PlanWarning =
  | { kind: 'broken'; key: string; name: string; build: string }
  | { kind: 'likely'; key: string; name: string; via: string }
  | { kind: 'unverified'; key: string; name: string; source: string }
  | { kind: 'hotkey'; key: string; name: string; other: string; hotkey: string }
  | { kind: 'foreign_file'; path: string }
  | { kind: 'large_download'; bytes: number; need: number; free: number | null; enough_space: boolean }
  | { kind: 'host'; host: string; helper: string; mods: string[]; off: string | null; own?: string[]; loose: string[] }

export interface InstallPlan {
  steps: PlannedMod[]
  conflicts: { new_key: string; new_name: string; other_key: string; other_name: string; path: string }[]
  warnings: PlanWarning[]
  blocked: string | null
}

export interface Report {
  done: string[]
  changed_files: string[]
  backed_up: string[]
  how_to_use: Record<string, Text>
  run_installers?: string[]
  /** Mods that moved onto another mod's copy of a helper, by that mod's name. */
  moved_on?: Record<string, string[]>
  moved_back?: string[]
  /** Mods placed again because their list entry changed. */
  refreshed?: string[]
  /** The game's own copies of a helper switched off because a mod that is on brings its own (VISE). */
  foreign_off?: string[]
  /** Such copies switched back on. */
  foreign_on?: string[]
  /** Extensions that came along with a mod, by name, and those that could not be downloaded. */
  extensions?: string[]
  extensions_failed?: string[]
  /** Mods that went because another one took their place: that one's name, and theirs. */
  replaced?: Record<string, string[]>
}

export interface SourceView {
  id: string
  name: string
  kind: 'official' | 'github' | 'registry' | 'registry_signed'
  detail: string
  enabled: boolean
  removable: boolean
  /** Test versions are offered too (GitHub only). */
  prereleases: boolean
}

/** A folder the player can send a mod's files to. */
export type Place = 'mods' | 'plugins' | 'scripts'

/** A mod behind a GitHub link, before it is followed. */
export interface RepoLook {
  mod: CatalogMod
  /** Key of the same mod in aVIary's own list. */
  known: string | null
  followed: boolean
}

/** What aVIary makes of a file, before it is added. */
export interface FileLook {
  file: string
  name: string
  version: string
  size: number
  /** Folders files go to, with how many. */
  places: [string, number][]
  left_out: number
  can_choose: boolean
  needs: string[]
  known: string | null
  like: string | null
}

/** What a failed command returns. `kind` picks the message and button in the UI. */
export type SignInSite = 'github' | 'discord' | 'fluxer'

export interface CommunityState {
  /** Whether this version of aVIary has comments and votes. */
  on: boolean
  me: { name: string; provider: string; admin: boolean } | null
}

export interface ModComment {
  id: number
  name: string
  provider: string
  body: string
  build: string | null
  version: string | null
  at: number
  mine?: boolean
}

export interface ModCommunity {
  /** Per build. */
  votes: Record<string, { yes: number; no: number }>
  my_votes: Record<string, boolean>
  comments: ModComment[]
  /** All visible comments, not only this page. */
  total: number
  more: boolean
}

export type ReviewComment = ModComment & { mod: string; hidden: boolean; reports: number }

export interface UiError {
  kind: string
  detail: string
}

export function isUiError(e: unknown): e is UiError {
  return typeof e === 'object' && e !== null && 'kind' in e && 'detail' in e
}

export function toUiError(e: unknown): UiError {
  if (isUiError(e)) return e
  return { kind: 'other', detail: String(e) }
}

export const api = {
  bootstrap: () => invoke<Boot>('bootstrap'),
  setPrefs: (prefs: {
    language?: string | null
    theme?: string
    first_run_done?: boolean
    safety_notice_seen?: boolean
    americas_declined?: boolean
    same_mods?: boolean
  }) => invoke<Boot>('set_prefs', { prefs }),
  americasPreview: () => invoke<AlImport | null>('americas_preview'),
  americasImport: () => invoke<Boot>('americas_import'),
  scan: () => invoke<Detected[]>('scan'),
  scanStop: () => invoke<void>('scan_stop'),
  resolveFolder: (path: string) => invoke<Detected[]>('resolve_folder', { path }),
  addInstall: (detected: Detected, makeActive = true) => invoke<Boot>('add_install', { detected, makeActive }),
  removeInstall: (id: string) => invoke<Boot>('remove_install', { id }),
  setActive: (id: string) => invoke<Boot>('set_active', { id }),
  /** `now` also asks GitHub again for mods it was asked about a moment ago. */
  catalog: (refresh = false, now = false) => invoke<Catalog>('catalog', { refresh, now }),
  catalogCached: () => invoke<Catalog | null>('catalog_cached'),
  installed: () => invoke<Installed | null>('installed'),
  planInstall: (key: string, version?: string) => invoke<InstallPlan>('plan_install', { key, version: version ?? null }),
  apply: (steps: PlannedMod[], disableFirst: string[] = []) => invoke<Report>('apply', { steps, disableFirst }),
  setEnabled: (key: string, enabled: boolean, cascade = false, disableFirst: string[] = []) =>
    invoke<Report>('set_enabled', { key, enabled, cascade, disableFirst }),
  updateMod: (key: string, version?: string) => invoke<Report>('update_mod', { key, version: version ?? null }),
  /** Fetches the next update's files into the library while another one is being placed. */
  prefetchMod: (key: string, version?: string) => invoke<null>('prefetch_mod', { key, version: version ?? null }),
  refreshInstalled: () => invoke<Report>('refresh_installed'),
  previousVersion: (key: string) => invoke<string | null>('previous_version', { key }),
  uninstall: (key: string, cascade = false) => invoke<Report>('uninstall', { key, cascade }),
  setPinned: (key: string, pinned: boolean) => invoke<void>('set_pinned', { key, pinned }),
  communityState: () => invoke<CommunityState>('community_state'),
  communityRead: (modId: string, before?: number) => invoke<ModCommunity>('community_read', { modId, before: before ?? null }),
  communityWrite: (modId: string, body: string, build?: string, version?: string) =>
    invoke<ModComment>('community_write', { modId, body, build: build ?? null, version: version ?? null }),
  communityRemove: (id: number) => invoke<void>('community_remove', { id }),
  communityReport: (id: number) => invoke<void>('community_report', { id }),
  communityVote: (modId: string, build: string, version: string | undefined, works: boolean | null) =>
    invoke<void>('community_vote', { modId, build, version: version ?? null, works }),
  communityProviders: () => invoke<string[]>('community_providers'),
  communityLogin: (provider: SignInSite) => invoke<void>('community_login', { provider }),
  communityFinish: (code: string) => invoke<{ name: string }>('community_finish', { code }),
  communityLogout: () => invoke<void>('community_logout'),
  communityForget: () => invoke<void>('community_forget'),
  favorites: () => invoke<Record<string, Favorite>>('favorite_list'),
  favoriteSet: (key: string, name: string, on: boolean) => invoke<Record<string, Favorite>>('favorite_set', { key, name, on }),
  favoriteSend: () => invoke<Record<string, Counted>>('favorite_send'),
  favoriteCounts: () => invoke<FavoriteCounts>('favorite_counts'),
  communityReview: () => invoke<{ comments: ReviewComment[] }>('community_review'),
  communityDecide: (id: number, show: boolean, ban: boolean) => invoke<void>('community_decide', { id, show, ban }),
  takeLinks: () => invoke<string[]>('take_links'),
  modLists: () => invoke<ListsView>('mod_lists'),
  saveList: (name: string, mods?: string[]) => invoke<ListsView>('save_list', { name, mods: mods ?? null }),
  renameList: (from: string, to: string) => invoke<ListsView>('rename_list', { from, to }),
  deleteList: (name: string) => invoke<ListsView>('delete_list', { name }),
  switchList: (name: string) => invoke<Report>('switch_list', { name }),
  exportList: (name: string) => invoke<SharedCodes>('export_list', { name }),
  importPreview: (text: string) => invoke<ImportPreview>('import_preview', { text }),
  sameModsPreview: () => invoke<SameDifference[]>('same_mods_preview'),
  sameModsNow: () => invoke<SameResult[]>('same_mods_now'),
  otherInstallLists: () => invoke<InstallList[]>('other_install_lists'),
  launchProgram: (key: string, index: number) => invoke<void>('launch_program', { key, index }),
  /** Says whether the mod is there once its installer closed; null when the list does not tell what to look for. */
  runInstaller: (key: string, uninstall: boolean) => invoke<boolean | null>('run_installer', { key, uninstall }),
  extraPlan: (key: string, id: string) => invoke<ExtraPlan>('extra_plan', { key, id }),
  installExtra: (key: string, id: string) => invoke<void>('install_extra', { key, id }),
  cancelExtra: () => invoke<void>('cancel_extra'),
  cancelJob: () => invoke<null>('cancel_job'),
  removeExtra: (key: string, id: string) => invoke<void>('remove_extra', { key, id }),
  removeForeign: (path: string) => invoke<void>('remove_foreign', { path }),
  showForeign: (path: string) => invoke<void>('show_foreign', { path }),
  setForeignEnabled: (path: string, enabled: boolean) => invoke<void>('set_foreign_enabled', { path, enabled }),
  safeMode: (on: boolean) => invoke<void>('safe_mode', { on }),
  fix: (key: string) => invoke<Report>('fix', { key }),
  play: () => invoke<boolean>('play'),
  /** The folder a mod is in; without one, the folder most mods are in. */
  openModsFolder: (key?: string) => invoke<void>('open_mods_folder', { key: key ?? null }),
  openLink: (url: string) => invoke<void>('open_link', { url }),
  sources: () => invoke<SourceView[]>('sources'),
  addSource: (url: string, publicKey?: string) => invoke<SourceView[]>('add_source', { url, publicKey: publicKey ?? null }),
  setSource: (id: string, enabled: boolean | null, remove = false) => invoke<SourceView[]>('set_source', { id, enabled, remove }),
  lookUpRepo: (url: string) => invoke<RepoLook>('look_up_repo', { url }),
  setPrereleases: (id: string, on: boolean) => invoke<SourceView[]>('set_prereleases', { id, on }),
  lookAtFile: (path: string, place?: Place) => invoke<FileLook>('look_at_file', { path, place: place ?? null }),
  addFile: (path: string, name: string, version: string, place?: Place, into?: string) =>
    invoke<{ key: string; version: string; catalog: Catalog }>('add_file', { path, name, version, place: place ?? null, into: into ?? null }),
  removeFile: (key: string) => invoke<Catalog>('remove_file', { key }),
  storage: () => invoke<{ library_bytes: number }>('storage'),
  cleanUp: () => invoke<{ library_bytes: number }>('clean_up'),
  diagnostics: () => invoke<string>('diagnostics'),
}

/** Text in the current language, falling back to English. */
export function tr(text: Text | undefined, lang: string): string {
  if (!text) return ''
  return text[lang] ?? text.en ?? Object.values(text)[0] ?? ''
}

export function compareVersions(a: string, b: string): number {
  const parse = (s: string) => s.replace(/^v/, '').split(/[.+-]/).map((p) => (/^\d+$/.test(p) ? Number(p) : p))
  const x = parse(a)
  const y = parse(b)
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    const p = x[i] ?? 0
    const q = y[i] ?? 0
    if (p === q) continue
    if (typeof p === 'number' && typeof q === 'number') return p - q
    return String(p).localeCompare(String(q))
  }
  return 0
}

export function latestVersion(entry: ModEntry): ModVersion | undefined {
  return entry.versions.filter((v) => v.available !== false).sort((a, b) => compareVersions(b.version, a.version))[0]
}

export interface ModList {
  name: string
  mods: string[]
}
export interface ListsView {
  active: string
  lists: ModList[]
}
/** A list to share: a line of text every version reads, and the short code for a link. */
export interface SharedCodes {
  code: string
  short: string
}
export type SharedSource = 'official' | { registry: { url: string; public_key?: string } } | { github: { repo: string } }
export interface ImportItem {
  id: string
  name: string
  version: string
  key: string | null
  status: 'installed' | 'install' | 'needs_source' | 'not_found' | 'not_switchable'
  source: SharedSource
}
export interface ImportPreview {
  list: { name: string; build: string; mods: { id: string; name: string; version: string }[] }
  items: ImportItem[]
  missing_sources: SharedSource[]
}
/** Another install's active list, as importing it here would go. */
export interface InstallList {
  id: string
  label: string
  /** Build name of that install, e.g. LarpCity. */
  build: string
  /** The list as a share line, to read again after new sources were added. */
  code: string
  preview: ImportPreview
}
