// Mods that another mod took the place of (tested without Tauri).

interface ListedMod {
  key: string
  source_id: string
  entry: { replaces?: string[] }
}

const keyOf = (source: string, id: string) => (source === 'official' ? id : `${source}/${id}`)

/**
 * For each installed mod that a mod of the list takes the place of: that new mod. One kept at its
 * version on purpose is left alone.
 */
export function replacements<M extends ListedMod>(installed: string[], pinned: string[], mods: M[]): Map<string, M> {
  const out = new Map<string, M>()
  for (const m of mods) {
    for (const id of m.entry.replaces ?? []) {
      const key = keyOf(m.source_id, id)
      if (key !== m.key && installed.includes(key) && !pinned.includes(key) && !out.has(key)) out.set(key, m)
    }
  }
  return out
}
