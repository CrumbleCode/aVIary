// Importing a mod list: which mods are ticked, what sources that needs and what the new list
// holds. Plain functions so the import dialog and its tests share one set of rules.

export type PickStatus = 'installed' | 'install' | 'needs_source' | 'not_found' | 'not_switchable'

export interface Pickable {
  key: string | null
  status: PickStatus
  source: unknown
}

/** The ticked mods: everything except the ones the player unticked. */
export function ticked<T>(items: T[], unticked: ReadonlySet<number>): T[] {
  return items.filter((_, i) => !unticked.has(i))
}

/** Ticks or unticks one mod; returns a new set. */
export function setTicked(unticked: ReadonlySet<number>, index: number, on: boolean): Set<number> {
  const next = new Set(unticked)
  if (on) next.delete(index)
  else next.add(index)
  return next
}

/** How the ticked mods will go: what aVIary installs, and what is here already. */
export function counts(items: Pickable[]): { install: number; have: number } {
  return {
    install: items.filter((i) => i.status === 'install' || i.status === 'needs_source').length,
    have: items.filter((i) => i.status === 'installed').length,
  }
}

/** The sources the ticked mods need that this install does not have yet (each once). */
export function missingSources<T extends Pickable>(items: T[], all: T['source'][]): T['source'][] {
  const needed = new Set(items.filter((i) => i.status === 'needs_source').map((i) => JSON.stringify(i.source)))
  const seen = new Set<string>()
  return all.filter((s) => {
    const k = JSON.stringify(s)
    if (!needed.has(k) || seen.has(k)) return false
    seen.add(k)
    return true
  })
}

/** Catalog keys the new list remembers: the ticked mods that are here or will be installed. */
export function listKeys(items: Pickable[]): string[] {
  return items.filter((i) => i.key && (i.status === 'install' || i.status === 'installed')).map((i) => i.key!)
}
