// Typed wrappers around the Rust commands. Types mirror the serde shapes in aviary-core.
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

/** How well a mod fits a build (computed by the engine, including the helpers it needs). */
export type Fit =
  | { fit: 'works' }
  | { fit: 'likely'; via: string }
  | { fit: 'untested' }
  | { fit: 'made_for'; builds: string[] }
  | { fit: 'broken' }
  | { fit: 'impossible'; reason: 'exe_files' }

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
}

export interface SourceView {
  id: string
  name: string
  kind: 'official' | 'github' | 'registry' | 'registry_signed'
  detail: string
  enabled: boolean
  removable: boolean
}

/** What a failed command returns. `kind` picks the message and button in the UI. */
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
  }) => invoke<Boot>('set_prefs', { prefs }),
  americasPreview: () => invoke<AlImport | null>('americas_preview'),
  americasImport: () => invoke<Boot>('americas_import'),
  scan: () => invoke<Detected[]>('scan'),
  scanStop: () => invoke<void>('scan_stop'),
  resolveFolder: (path: string) => invoke<Detected[]>('resolve_folder', { path }),
  addInstall: (detected: Detected, makeActive = true) => invoke<Boot>('add_install', { detected, makeActive }),
  removeInstall: (id: string) => invoke<Boot>('remove_install', { id }),
  setActive: (id: string) => invoke<Boot>('set_active', { id }),
  catalog: (refresh = false) => invoke<Catalog>('catalog', { refresh }),
  installed: () => invoke<Installed | null>('installed'),
  planInstall: (key: string, version?: string) => invoke<InstallPlan>('plan_install', { key, version: version ?? null }),
  apply: (steps: PlannedMod[], disableFirst: string[] = []) => invoke<Report>('apply', { steps, disableFirst }),
  setEnabled: (key: string, enabled: boolean, cascade = false, disableFirst: string[] = []) =>
    invoke<Report>('set_enabled', { key, enabled, cascade, disableFirst }),
  updateMod: (key: string, version?: string) => invoke<Report>('update_mod', { key, version: version ?? null }),
  refreshInstalled: () => invoke<Report>('refresh_installed'),
  previousVersion: (key: string) => invoke<string | null>('previous_version', { key }),
  uninstall: (key: string, cascade = false) => invoke<Report>('uninstall', { key, cascade }),
  setPinned: (key: string, pinned: boolean) => invoke<void>('set_pinned', { key, pinned }),
  takeLinks: () => invoke<string[]>('take_links'),
  modLists: () => invoke<ListsView>('mod_lists'),
  saveList: (name: string, mods?: string[]) => invoke<ListsView>('save_list', { name, mods: mods ?? null }),
  renameList: (from: string, to: string) => invoke<ListsView>('rename_list', { from, to }),
  deleteList: (name: string) => invoke<ListsView>('delete_list', { name }),
  switchList: (name: string) => invoke<Report>('switch_list', { name }),
  exportList: (name: string) => invoke<SharedCodes>('export_list', { name }),
  importPreview: (text: string) => invoke<ImportPreview>('import_preview', { text }),
  launchProgram: (key: string, index: number) => invoke<void>('launch_program', { key, index }),
  runInstaller: (key: string, uninstall: boolean) => invoke<number | null>('run_installer', { key, uninstall }),
  extraPlan: (key: string, id: string) => invoke<ExtraPlan>('extra_plan', { key, id }),
  installExtra: (key: string, id: string) => invoke<void>('install_extra', { key, id }),
  cancelExtra: () => invoke<void>('cancel_extra'),
  removeExtra: (key: string, id: string) => invoke<void>('remove_extra', { key, id }),
  setForeignEnabled: (path: string, enabled: boolean) => invoke<void>('set_foreign_enabled', { path, enabled }),
  safeMode: (on: boolean) => invoke<void>('safe_mode', { on }),
  fix: (key: string) => invoke<Report>('fix', { key }),
  play: () => invoke<boolean>('play'),
  openModsFolder: () => invoke<void>('open_mods_folder'),
  openLink: (url: string) => invoke<void>('open_link', { url }),
  sources: () => invoke<SourceView[]>('sources'),
  addSource: (url: string, publicKey?: string) => invoke<SourceView[]>('add_source', { url, publicKey: publicKey ?? null }),
  setSource: (id: string, enabled: boolean | null, remove = false) => invoke<SourceView[]>('set_source', { id, enabled, remove }),
  storage: () => invoke<{ library_bytes: number }>('storage'),
  cleanUp: () => invoke<{ library_bytes: number }>('clean_up'),
  diagnostics: () => invoke<string>('diagnostics'),
  commentsSession: () => invoke<SessionInfo>('comments_session'),
  commentsSignUp: (email: string, username: string, password: string) =>
    invoke<SignUpResult>('comments_sign_up', { email, username, password }),
  commentsSignIn: (identifier: string, password: string) =>
    invoke<SessionInfo>('comments_sign_in', { identifier, password }),
  commentsSignOut: () => invoke<void>('comments_sign_out'),
  commentsTotpEnrollStart: () => invoke<TotpEnroll>('comments_totp_enroll_start'),
  commentsTotpEnrollVerify: (factorId: string, code: string) =>
    invoke<SessionInfo>('comments_totp_enroll_verify', { factorId, code }),
  commentsTotpChallengeVerify: (factorId: string, code: string) =>
    invoke<SessionInfo>('comments_totp_challenge_verify', { factorId, code }),
  commentsList: (topic: string, before: CommentCursor | null = null, limit: number | null = null) =>
    invoke<CommentPage>('comments_list', { topic, before, limit }),
  commentsAdd: (topic: string, body: string) => invoke<Comment>('comments_add', { topic, body }),
  commentsEdit: (id: string, body: string) => invoke<Comment>('comments_edit', { id, body }),
  commentsDelete: (id: string) => invoke<void>('comments_delete', { id }),
  commentsReport: (id: string, reason: CommentReportReason, note: string | null = null) =>
    invoke<void>('comments_report', { id, reason, note }),
}

// Comments: mirrored Rust shapes (aviary-core comments.rs) and topic-key helpers (comments.ts).
export type { ModTopicSource } from './comments'
export type { CommentViewer, ModTopicIdentity, SourceIdentity } from './comments'
export {
  MAX_BODY_CHARS,
  MAX_REPORT_NOTE_CHARS,
  PAGE_DEFAULT,
  PAGE_MAX,
  canEditComment,
  canReportComment,
  commentErrorKey,
  cursorForLast,
  draftState,
  encodeSegment,
  githubTopicKey,
  normalizeBody,
  normalizeTopic,
  officialTopicKey,
  parseGithubSlug,
  registryTopicKey,
  topicForMod,
  topicKeyFor,
  topicSourceForMod,
  validateEmail,
  validatePassword,
  validateReport,
  validateUsername,
} from './comments'

export type CommentReportReason = 'spam' | 'abuse' | 'off_topic' | 'other'

export interface CommentCursor {
  created_at: string
  id: string
}

export interface Comment {
  id: string
  topic: string
  author_id: string
  author_username: string
  body: string
  created_at: string
  edited_at: string | null
}

export interface CommentPage {
  comments: Comment[]
  next_cursor: CommentCursor | null
}

export interface Profile {
  user_id: string
  username: string
  created_at?: string | null
}

export interface SessionInfo {
  configured: boolean
  signed_in: boolean
  profile: Profile | null
  totp_enabled: boolean
}

export interface SignUpResult {
  needs_email_confirmation: boolean
  session: SessionInfo
}

export interface TotpEnroll {
  factor_id: string
  secret: string
  uri: string
  qr_code: string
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
