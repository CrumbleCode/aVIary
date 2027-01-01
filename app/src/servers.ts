// The Servers page: which rows show. Plain functions, no React, so the tests can run them as they are.

import { filterBy } from './mymodsFilter.ts'

export interface ServerRow {
  name: string
  about: string
  tags: string[]
  players: number
  places: number
}

/** Rows that fit the query, in the order they came: the fullest first. */
export const filterServers = <T extends ServerRow>(rows: T[], query: string) => filterBy(rows, query, (s) => [s.name], (s) => [s.about, ...s.tags])

/** Nobody fits in. A server that does not say how many places it has is never full. */
export const isFull = (s: ServerRow) => s.places > 0 && s.players >= s.places
