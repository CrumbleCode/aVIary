// Which mod of the list a file placed by hand belongs to (tested without Tauri).

interface ListedMod {
  key: string
  entry: { versions: { install: { from: string; to: string }[]; available?: boolean }[] }
}

const GLOB = /[*?[\]{}]/

/** Where an install rule puts a single file, or undefined for a folder or a pattern. */
function target(rule: { from: string; to: string }): string | undefined {
  if (!rule.to.endsWith('/')) return rule.to.toLowerCase()
  const name = rule.from.split('/').pop() ?? ''
  return name && !GLOB.test(name) ? (rule.to + name).toLowerCase() : undefined
}

/**
 * For each file placed by hand, the one mod of the list that puts a file in that exact place. A file
 * several mods bring (a shared helper) gives no answer: guessing could install the wrong mod.
 */
export function takeovers<M extends ListedMod>(paths: string[], mods: M[]): Map<string, M> {
  const wanted = new Set(paths.map((p) => p.toLowerCase()))
  const owners = new Map<string, Set<M>>()
  for (const m of mods) {
    if (!m.entry.versions.some((v) => v.available !== false)) continue
    for (const v of m.entry.versions) {
      for (const r of v.install) {
        const to = target(r)
        if (!to || !wanted.has(to)) continue
        const s = owners.get(to) ?? new Set<M>()
        s.add(m)
        owners.set(to, s)
      }
    }
  }
  const out = new Map<string, M>()
  for (const p of paths) {
    const s = owners.get(p.toLowerCase())
    if (s?.size === 1) out.set(p, [...s][0])
  }
  return out
}
