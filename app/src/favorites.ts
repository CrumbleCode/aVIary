// Small pure helpers for favourites (tested without Tauri).

export interface Counted {
  count: number
  at: number
}

/** The favourites of all mods as the service last listed them, and what changed here since. */
export interface FavoriteCounts {
  counts: Record<string, number>
  at: number
  since?: Record<string, Counted>
}

/** A fresh list from the service, keeping the clicks here that are newer than that list. */
export function mergeCounts(old: FavoriteCounts | undefined, fresh: FavoriteCounts): FavoriteCounts {
  const since = Object.fromEntries(Object.entries(old?.since ?? {}).filter(([, c]) => c.at > fresh.at))
  return { counts: fresh.counts, at: fresh.at, since }
}

/** How many players have a mod as favourite. Your own always counts, also when the service has not heard of it yet. */
export function favoritesOf(key: string, counts: FavoriteCounts | undefined, mine: boolean): number {
  return Math.max(counts?.since?.[key]?.count ?? counts?.counts[key] ?? 0, mine ? 1 : 0)
}

/** The numbers right after a click, before the service answered. */
export function clicked(old: FavoriteCounts | undefined, key: string, on: boolean): FavoriteCounts {
  const c = old ?? { counts: {}, at: 0 }
  const n = Math.max(0, favoritesOf(key, c, !on) + (on ? 1 : -1))
  return { ...c, since: { ...c.since, [key]: { count: n, at: c.at + 1 } } }
}

/** What the service answered to a click. */
export function answered(old: FavoriteCounts | undefined, told: Record<string, Counted>): FavoriteCounts {
  const c = old ?? { counts: {}, at: 0 }
  return { ...c, since: { ...c.since, ...told } }
}

/** Favourites, newest first. */
export function newestFirst(list: Record<string, { at: number }>): string[] {
  return Object.keys(list).sort((a, b) => list[b].at - list[a].at || a.localeCompare(b))
}
