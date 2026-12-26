// Small pure helpers for comments and votes (tested without Tauri).

export interface Count {
  yes: number
  no: number
}

/** "3 of 4" for a few votes, a percentage once it says something. */
export function score(c: Count): { kind: 'none' } | { kind: 'few'; yes: number; all: number } | { kind: 'percent'; percent: number; all: number } {
  const all = c.yes + c.no
  if (all <= 0) return { kind: 'none' }
  if (all < 10) return { kind: 'few', yes: c.yes, all }
  // Never 100% or 0% while somebody said otherwise.
  const raw = Math.round((c.yes / all) * 100)
  return { kind: 'percent', percent: c.no > 0 && raw === 100 ? 99 : c.yes > 0 && raw === 0 ? 1 : raw, all }
}

/** The other builds with votes, most votes first. */
export function otherBuilds(votes: Record<string, Count>, here: string | undefined): [string, Count][] {
  return Object.entries(votes)
    .filter(([b, c]) => b !== here && c.yes + c.no > 0)
    .sort((a, b) => b[1].yes + b[1].no - (a[1].yes + a[1].no) || a[0].localeCompare(b[0]))
}

/** "5 minutes ago", "yesterday"; a date from a month on. */
export function ago(at: number, now: number, lang: string): string {
  const s = Math.max(0, Math.round((now - at) / 1000))
  const f = new Intl.RelativeTimeFormat(lang, { numeric: 'auto' })
  if (s < 60) return f.format(0, 'second')
  if (s < 3600) return f.format(-Math.floor(s / 60), 'minute')
  if (s < 86_400) return f.format(-Math.floor(s / 3600), 'hour')
  if (s < 30 * 86_400) return f.format(-Math.floor(s / 86_400), 'day')
  return new Date(at).toLocaleDateString(lang, { year: 'numeric', month: 'short', day: 'numeric' })
}

/** One or two letters for the round picture next to a name. */
export function initials(name: string): string {
  const words = name.split(/[\s_.-]+/).filter((w) => /[\p{L}\p{N}]/u.test(w))
  const letters = words.length > 1 ? [words[0], words[1]].map((w) => [...w][0]) : [...(words[0] ?? name)].slice(0, 1)
  return letters.join('').toUpperCase()
}

/** A steady tint for a name, 0 to 5. */
export function tint(name: string): number {
  let h = 0
  for (const c of name) h = (h * 31 + c.codePointAt(0)!) >>> 0
  return h % 6
}
