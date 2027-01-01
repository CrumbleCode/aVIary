import type { Catalog, CatalogMod, SourceView } from './api'

/** Source id of mods added from a file on this computer. */
export const LOCAL = 'local'

/** What the player typed: a mod's page on GitHub, or something else. */
export function isRepoLink(text: string): boolean {
  return /^(?:https?:\/\/)?(?:www\.)?github\.com\/[^/\s]+\/[^/\s?#]+/i.test(text.trim()) && !/\.json(?:[?#].*)?$/i.test(text.trim())
}

/** The link as the backend reads it: `github.com/a/b/releases/tag/1` is the mod `https://github.com/a/b`. */
export function repoLink(text: string): string {
  const m = /github\.com\/([^/\s]+)\/([^/\s?#]+)/i.exec(text.trim())
  return m ? `https://github.com/${m[1]}/${m[2].replace(/\.git$/i, '')}` : text.trim()
}

/** The form on GitHub to ask for a mod in aVIary's list, with its page filled in. `repo` is `github.com/a/b`. */
export const submitLink = (repo: string) => {
  const link = repoLink(repo)
  const fields = new URLSearchParams({ template: 'submit-mod.yml', title: `Submit: ${link.split('/').pop()}`, repo: link })
  return `https://github.com/CrumbleCode/aVIary-registry/issues/new?${fields}`
}

/** A mod the player added that is not in the game now. */
export interface Added {
  id: string
  /** The mod, unless GitHub has nothing (or nothing yet) to offer. */
  mod?: CatalogMod
  source?: SourceView
  /** Why there is no mod: `kind` of the error. */
  problem?: string
}

/** Everything the player added that is not installed here: followed repos first, then files. */
export function addedMods(catalog: Catalog | undefined, sources: SourceView[], installed: string[]): Added[] {
  const has = new Set(installed)
  const repos = sources
    .filter((s) => s.kind === 'github')
    .flatMap((s): Added[] => {
      // Its key starts with the source's id, also when the catalog could not be loaded.
      if (installed.some((k) => k.startsWith(`${s.id}/`))) return []
      const mod = catalog?.mods.find((m) => m.source_id === s.id)
      return [{ id: s.id, source: s, mod, problem: catalog?.problems.find((p) => p.source_id === s.id)?.kind }]
    })
  const files = (catalog?.mods ?? []).filter((m) => m.source_id === LOCAL && !has.has(m.key)).map((mod): Added => ({ id: mod.key, mod }))
  return [...repos, ...files]
}

const PLACES: Record<string, string> = { '{exe}/plugins': 'plugins', '{exe}/scripts': 'scripts', '{mods}': 'mods', '{exe}': 'game' }

/** The name of a folder files go to, as a text key (`place.plugins`). */
export const placeKey = (dir: string) => `addmod.place.${PLACES[dir] ?? 'game'}`
