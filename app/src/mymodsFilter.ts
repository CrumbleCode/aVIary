// The quick search of My mods: what the player typed against the words each row shows.
// Plain functions, no React, so the tests can run them as they are.

type Field = string | undefined | null

/** What the player typed, ready to compare: no outer spaces, no capitals. */
export const normalizeQuery = (text: string) => text.trim().toLowerCase()

/** Rows that have the query in at least one of their fields. Empty query: all rows. */
export function filterBy<T>(rows: T[], query: string, fields: (row: T) => Field[]): T[] {
  const q = normalizeQuery(query)
  if (!q) return rows
  return rows.filter((r) => fields(r).some((f) => !!f && f.toLowerCase().includes(q)))
}

export interface InstalledRow {
  key: string
  name: string
  source: string
  version: string
  kind: string
  off_for?: string
  host?: { key: string; helper: string }
}

/** `shown`: more words the row shows or comes from (the catalog's author and summary, a replacement's name, a source's name). */
export const filterInstalled = <T extends InstalledRow>(rows: T[], query: string, shown: (row: T) => Field[] = () => []) =>
  filterBy(rows, query, (m) => [m.name, m.key, m.version, m.kind, m.source, m.off_for, m.host?.key, m.host?.helper, ...shown(m)])

export interface AddedRow {
  id: string
  mod?: { entry: { name: string; author?: string } }
  source?: { id: string; name: string; detail: string }
}

export const filterAdded = <T extends AddedRow>(rows: T[], query: string, shown: (row: T) => Field[] = () => []) =>
  filterBy(rows, query, (a) => [a.id, a.mod?.entry.name, a.mod?.entry.author, a.source?.id, a.source?.name, a.source?.detail, ...shown(a)])

export interface ForeignRow {
  path: string
  name: string
  off_for?: string
}

export const filterForeign = <T extends ForeignRow>(rows: T[], query: string) => filterBy(rows, query, (f) => [f.path, f.name, f.off_for])
