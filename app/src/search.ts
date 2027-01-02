// The search boxes: what the player typed against the words of a mod. Plain functions, no React.

type Field = string | undefined | null

/** What the player typed, ready to compare: no outer spaces, no capitals. */
export const normalizeQuery = (text: string) => text.trim().toLowerCase()

/** Lower case, accents off, the rest of the signs as spaces: "Auto-Loot é" becomes "auto loot e". */
const plain = (text: string) =>
  text
    .normalize('NFKD')
    .replace(/\p{M}+/gu, '')
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, ' ')
    .trim()

const plains = new Map<string, string>()

/** `plain` for the words of a mod, which stay the same with every letter typed. */
function plainField(text: string): string {
  let p = plains.get(text)
  if (p === undefined) {
    p = plain(text)
    plains.set(text, p)
  }
  return p
}

/** At most one letter added, left out, changed or swapped with its neighbour. */
function oneOff(a: string, b: string): boolean {
  if (a === b) return true
  if (Math.abs(a.length - b.length) > 1) return false
  let i = 0
  while (i < a.length && a[i] === b[i]) i++
  if (a.length === b.length) {
    if (a.slice(i + 1) === b.slice(i + 1)) return true
    return a[i] === b[i + 1] && a[i + 1] === b[i] && a.slice(i + 2) === b.slice(i + 2)
  }
  return a.length > b.length ? a.slice(i + 1) === b.slice(i) : a.slice(i) === b.slice(i + 1)
}

/**
 * How well a query fits a mod: 3 as typed, 2 apart from spaces and signs ("autoloot" for "Auto Loot"),
 * 1 with every word somewhere, 0.5 with a typing mistake in a word of the name, 0 not at all.
 * `names`: the name (and id); `rest`: the other words shown. An empty query fits everything.
 */
export function searchScore(query: string, names: Field[], rest: Field[] = []): number {
  const q = normalizeQuery(query)
  if (!q) return 3
  const all = [...names, ...rest].filter((f): f is string => !!f)
  if (all.some((f) => f.toLowerCase().includes(q))) return 3
  const words = plain(q).split(' ').filter(Boolean)
  if (words.length === 0) return 0
  const joined = words.join('')
  const fields = all.map(plainField)
  // Words run together: only from three letters on, or two letters across a space would fit anything.
  if (joined.length >= 3 && names.some((f) => !!f && plainField(f).replaceAll(' ', '').includes(joined))) return 2
  if (words.every((w) => fields.some((f) => f.includes(w)))) return 1
  const nameWords = names.flatMap((f) => (f ? [...plainField(f).split(' '), plainField(f).replaceAll(' ', '')] : []))
  const close = (w: string) => fields.some((f) => f.includes(w)) || (w.length >= 4 && nameWords.some((n) => oneOff(w, n)))
  return words.every(close) || (joined.length >= 5 && nameWords.some((n) => oneOff(joined, n))) ? 0.5 : 0
}

/**
 * The rows that fit a query, each with its score. Rows with a typing mistake only count when nothing
 * fits better: "vise" is not a mistake for every mod with "Vice" in its name.
 */
export function search<T>(rows: T[], query: string, names: (row: T) => Field[], rest: (row: T) => Field[] = () => []): Map<T, number> {
  const found = new Map<T, number>()
  for (const r of rows) {
    const s = searchScore(query, names(r), rest(r))
    if (s > 0) found.set(r, s)
  }
  if ([...found.values()].some((s) => s >= 1)) for (const [r, s] of found) if (s < 1) found.delete(r)
  return found
}
