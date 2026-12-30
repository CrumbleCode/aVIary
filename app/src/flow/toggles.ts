import type { ForeignFile, Installed, InstalledMod } from '../api'

/** The installed list with the toggle fields the engine also stores (older state files omit them). */
export type ToggleMod = InstalledMod & {
  /** Keys of the extensions that came with this mod. */
  extensions?: string[]
  /** Set on an extension that went off because the mod it adds to was switched off. */
  off_with?: string
}

export type ToggleInstalled = Omit<Installed, 'state' | 'foreign'> & {
  state: Omit<Installed['state'], 'mods'> & { mods: Record<string, ToggleMod> }
  foreign: ForeignFile[]
}

type ModField = 'enabled' | 'off_for' | 'off_with' | 'host'
type ForeignField = 'enabled' | 'off_for'

/** One field of one mod that an optimistic toggle changes. */
export interface ModFieldChange {
  key: string
  field: ModField
  before: unknown
  after: unknown
}

/** One field of one hand-placed file that an optimistic toggle changes. */
export interface ForeignFieldChange {
  path: string
  field: ForeignField
  before: unknown
  after: unknown
}

export interface ToggleChange {
  mods: ModFieldChange[]
  foreign: ForeignFieldChange[]
}

export interface OptimisticResult {
  next: ToggleInstalled
  change: ToggleChange
}

const MOD_FIELDS: ModField[] = ['enabled', 'off_for', 'off_with', 'host']
const FOREIGN_FIELDS: ForeignField[] = ['enabled', 'off_for']

/** Key under which a hand-placed file is tracked while being switched. */
export function foreignToggleKey(path: string): string {
  return `file:${path}`
}

/** Pending keys (mod keys and `file:<path>`) a change touches, so a toggle can be held while one is in flight. */
export function toggleKeys(change: ToggleChange): string[] {
  const keys = new Set<string>()
  for (const m of change.mods) keys.add(m.key)
  for (const f of change.foreign) keys.add(foreignToggleKey(f.path))
  return [...keys]
}

/** The mod that is on and brings its own copy of helper `helper`, as the engine's `provider` finds it. */
function providerOf(mods: Record<string, ToggleMod>, helper: string): ToggleMod | undefined {
  return Object.values(mods).find((m) => m.enabled && (m.provides ?? []).some((p) => p.key === helper))
}

/** Whether `d` runs on `key`'s copy of a helper and can go back to the helper itself instead of going off. */
function goesBackToHelper(mods: Record<string, ToggleMod>, d: ToggleMod, key: string): boolean {
  if (d.requires.includes(key)) return false
  const h = d.host
  if (!h || h.key !== key) return false
  if (mods[h.helper]) return true
  return Object.values(mods).some((o) => o.off_for === key && (o.provides ?? []).some((p) => p.key === h.helper))
}

/**
 * Same rule as the engine: mods that need `key`, and mods that run on its copy of a helper with
 * nothing else to run on (behind its own helper, a mod stays on).
 */
export function dependentsOf(mods: Record<string, ToggleMod>, key: string, enabledOnly: boolean): ToggleMod[] {
  return Object.values(mods).filter((m) => {
    if (m.key === key || (enabledOnly && !m.enabled)) return false
    if (m.requires.includes(key)) return true
    return m.host?.key === key && !goesBackToHelper(mods, m, key)
  })
}

function modFieldValue(m: ToggleMod | undefined, field: ModField): unknown {
  return m ? m[field] : undefined
}

function foreignFieldValue(f: ForeignFile | undefined, field: ForeignField): unknown {
  return f ? f[field] : undefined
}

/** Every field that differs between `prev` and `next`, for rollback and tests. */
export function diffToggle(prev: ToggleInstalled, next: ToggleInstalled): ToggleChange {
  const change: ToggleChange = { mods: [], foreign: [] }
  const keys = new Set([...Object.keys(prev.state.mods), ...Object.keys(next.state.mods)])
  for (const key of keys) {
    for (const field of MOD_FIELDS) {
      const before = modFieldValue(prev.state.mods[key], field)
      const after = modFieldValue(next.state.mods[key], field)
      if (!Object.is(before, after)) change.mods.push({ key, field, before, after })
    }
  }
  const paths = new Set([...prev.foreign.map((f) => f.path), ...next.foreign.map((f) => f.path)])
  for (const path of paths) {
    const before = prev.foreign.find((f) => f.path === path)
    const after = next.foreign.find((f) => f.path === path)
    for (const field of FOREIGN_FIELDS) {
      const b = foreignFieldValue(before, field)
      const a = foreignFieldValue(after, field)
      if (!Object.is(b, a)) change.foreign.push({ path, field, before: b, after: a })
    }
  }
  return change
}

/**
 * The installed list as the engine will leave it after switching `key` on or off, following
 * `Engine::set_enabled` (crates/core/src/engine.rs:1346-1436): helpers it needs come on, a helper
 * it brings its own copy of goes off with `off_for`, its extensions come back on, dependents go
 * off with it (or move back to their helper), and files/helpers the change stood in for come back.
 * Everything else in the list stays as it is.
 */
export function optimisticToggle(prev: ToggleInstalled, key: string, enabled: boolean, cascade: boolean): OptimisticResult {
  const me = prev.state.mods[key]
  if (!me) return { next: prev, change: { mods: [], foreign: [] } }
  const mods: Record<string, ToggleMod> = { ...prev.state.mods }
  let foreign = prev.foreign
  const edit = (k: string, patch: Partial<Pick<ToggleMod, ModField>>) => {
    const cur = mods[k]
    if (cur) mods[k] = { ...cur, ...patch }
  }
  const editForeign = (path: string, patch: Partial<Pick<ForeignFile, ForeignField>>) => {
    if (foreign === prev.foreign) foreign = [...prev.foreign]
    foreign = foreign.map((f) => (f.path === path ? { ...f, ...patch } : f))
  }

  if (enabled) {
    // Switching on clears the "off because of" marks a helper or extension carries.
    edit(key, { enabled: true, off_for: undefined, off_with: undefined })
    // Helpers it needs come on too, unless an enabled mod brings its own copy of one. A mod that ran
    // on such a copy (its host) needs the host mod itself when the helper is not installed.
    const helpers = me.requires.filter((r) => !providerOf(prev.state.mods, r))
    if (me.host && !prev.state.mods[me.host.helper] && !helpers.includes(me.host.key)) helpers.push(me.host.key)
    for (const r of helpers) {
      const dep = mods[r]
      if (dep && !dep.enabled) edit(r, { enabled: true, off_for: undefined, off_with: undefined })
    }
    // A helper it brings its own copy of goes off (it comes back on when this mod goes), and the
    // game's own copy of its files (hand-placed, not owned by another mod) goes off too.
    for (const p of me.provides ?? []) {
      const h = mods[p.key]
      if (h?.enabled) edit(p.key, { enabled: false, off_with: undefined, off_for: key })
      const files = new Set((p.files ?? []).map((f) => f.toLowerCase()))
      if (!files.size) continue
      const owned = (path: string) =>
        Object.values(prev.state.mods).some((m) => m.files.some((f) => f.path.toLowerCase() === path))
      for (const f of prev.foreign) {
        const path = f.path.toLowerCase()
        if (f.enabled && files.has(path) && !owned(path)) editForeign(f.path, { enabled: false, off_for: key })
      }
    }
    // Its extensions that went off with it come back on with it.
    for (const k of me.extensions ?? []) {
      const x = mods[k]
      if (x && !x.enabled && x.off_with === key) edit(k, { enabled: true, off_for: undefined, off_with: undefined })
    }
    const next: ToggleInstalled = { ...prev, state: { ...prev.state, mods }, foreign }
    return { next, change: diffToggle(prev, next) }
  }

  // Switching off clears the "off because of" marks as the engine's toggle() does: off_with, and
  // off_for too (a helper switched off for another mod's copy no longer carries that mark once it
  // is switched by hand). Settle-driven host moves are left to the reconcile refetch.
  edit(key, { enabled: false, off_for: undefined, off_with: undefined })
  if (cascade) {
    for (const d of dependentsOf(prev.state.mods, key, true)) {
      edit(d.key, {
        enabled: false,
        off_for: undefined,
        off_with: (me.extensions ?? []).includes(d.key) ? key : undefined,
      })
    }
  }
  // Mods that can go back to the helper itself stay on and leave this mod's copy.
  for (const d of Object.values(prev.state.mods)) {
    if (d.key !== key && d.enabled && d.host?.key === key && goesBackToHelper(prev.state.mods, d, key)) {
      edit(d.key, { host: undefined })
    }
  }
  // Files this mod stood in for (or switched off) come back on.
  for (const f of prev.foreign) {
    if (f.off_for === key) editForeign(f.path, { enabled: true, off_for: undefined })
  }
  // A helper that was switched off for a copy that is now gone comes back when an enabled mod needs it.
  const needed = new Set<string>()
  for (const m of Object.values(mods)) {
    if (m.enabled) for (const r of m.requires) needed.add(r)
  }
  for (const r of needed) {
    const dep = mods[r]
    if (dep && !dep.enabled && dep.off_for !== undefined && !providerOf(mods, r)) {
      edit(r, { enabled: true, off_for: undefined, off_with: undefined })
    }
  }
  const next: ToggleInstalled = { ...prev, state: { ...prev.state, mods }, foreign }
  return { next, change: diffToggle(prev, next) }
}

/** The hand-placed file as `set_foreign_enabled` leaves it: switched, and any "off because of" mark cleared. */
export function optimisticForeign(prev: ToggleInstalled, path: string, enabled: boolean): OptimisticResult {
  const f = prev.foreign.find((x) => x.path === path)
  if (!f) return { next: prev, change: { mods: [], foreign: [] } }
  const foreign = prev.foreign.map((x) => (x.path === path ? { ...x, enabled, off_for: undefined } : x))
  const next: ToggleInstalled = { ...prev, foreign }
  return { next, change: diffToggle(prev, next) }
}

/**
 * Undo an optimistic change, but only on fields that still hold the value the optimistic change
 * wrote: a field another action has changed since is left alone (the post-error refetch carries
 * the real state). Anything not touched by the change is kept as it is.
 */
export function rollbackToggle(cur: ToggleInstalled, change: ToggleChange): ToggleInstalled {
  let touched = false
  let mods = cur.state.mods
  for (const c of change.mods) {
    const now = mods[c.key]
    if (!now || !Object.is(modFieldValue(now, c.field), c.after)) continue
    if (mods === cur.state.mods) mods = { ...cur.state.mods }
    mods[c.key] = { ...mods[c.key], [c.field]: c.before } as ToggleMod
    touched = true
  }
  let foreign = cur.foreign
  let foreignTouched = false
  for (const c of change.foreign) {
    const idx = foreign.findIndex((f) => f.path === c.path)
    if (idx === -1 || !Object.is(foreignFieldValue(foreign[idx], c.field), c.after)) continue
    if (!foreignTouched) foreign = [...foreign]
    foreign[idx] = { ...foreign[idx], [c.field]: c.before } as ForeignFile
    foreignTouched = true
  }
  if (!touched && !foreignTouched) return cur
  return { ...cur, state: touched ? { ...cur.state, mods } : cur.state, foreign }
}
