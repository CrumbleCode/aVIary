// Mods that their own installer puts in place and takes out (tested without Tauri).

interface Placed {
  key: string
  requires: string[]
  installer?: unknown
}

/**
 * The mods whose own installer has to run when `key` is removed: `key` itself and everything that
 * needs it, directly or through another mod. What needs another one comes first.
 */
export function ownInstallersFor<M extends Placed>(key: string, mods: Record<string, M>): M[] {
  const seen = new Set<string>()
  const out: M[] = []
  const visit = (k: string) => {
    if (seen.has(k) || !mods[k]) return
    seen.add(k)
    for (const m of Object.values(mods)) if (m.requires.includes(k)) visit(m.key)
    if (mods[k].installer) out.push(mods[k])
  }
  visit(key)
  return out
}
