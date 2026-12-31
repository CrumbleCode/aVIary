// The quick search of My mods: what the player typed against the words each row shows.
// Plain functions, no React, so the tests can run them as they are.

import { normalizeQuery, search } from './search.ts'

export { normalizeQuery }

type Field = string | undefined | null

/** Rows that fit the query, by their names and the other words shown. Empty query: all rows. */
export function filterBy<T>(rows: T[], query: string, names: (row: T) => Field[], rest: (row: T) => Field[]): T[] {
  if (!normalizeQuery(query)) return rows
  const found = search(rows, query, names, rest)
  return rows.filter((r) => found.has(r))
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
  filterBy(rows, query, (m) => [m.name, m.key], (m) => [m.version, m.kind, m.source, m.off_for, m.host?.key, m.host?.helper, ...shown(m)])

export interface AddedRow {
  id: string
  mod?: { entry: { name: string; author?: string } }
  source?: { id: string; name: string; detail: string }
}

export const filterAdded = <T extends AddedRow>(rows: T[], query: string, shown: (row: T) => Field[] = () => []) =>
  filterBy(rows, query, (a) => [a.mod?.entry.name, a.source?.name, a.id], (a) => [a.mod?.entry.author, a.source?.id, a.source?.detail, ...shown(a)])

export interface ForeignRow {
  path: string
  name: string
  off_for?: string
}

export const filterForeign = <T extends ForeignRow>(rows: T[], query: string) => filterBy(rows, query, (f) => [f.name, f.path], (f) => [f.off_for])
