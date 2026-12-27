// The order options of the mod list (pure: tested without React or Tauri).

export type Sort = 'popular' | 'new' | 'updated' | 'name'

/** What the orders by date and by name need of a mod. */
export interface Sortable {
  name: string
  created: string
  updated: string
}

/**
 * Which of two mods comes first for an order that does not look at popularity; `null` for
 * 'popular', where the caller's ranking decides.
 */
export function bySort(a: Sortable, b: Sortable, sort: Sort): number | null {
  if (sort === 'new') return b.created.localeCompare(a.created)
  if (sort === 'updated') return b.updated.localeCompare(a.updated)
  if (sort === 'name') return a.name.localeCompare(b.name)
  return null
}
