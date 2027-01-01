import type { InstalledMod } from './api'

/** What is on and at which version: when this changes, the other games have something to take over. */
export const signature = (mods: Record<string, Pick<InstalledMod, 'version' | 'enabled'>>): string =>
  Object.entries(mods)
    .filter(([, m]) => m.enabled)
    .map(([key, m]) => `${key}@${m.version}`)
    .sort()
    .join('\n')

export interface Seen {
  id: string
  sig: string
}

/**
 * Whether the other games should follow now. The first look at a game only remembers how it is: choosing
 * another game is not a change, and must not make that one the example for the rest.
 */
export function changed(seen: Seen | null, now: Seen): boolean {
  return !!seen && seen.id === now.id && seen.sig !== now.sig
}
