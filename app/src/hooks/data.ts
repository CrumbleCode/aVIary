import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useCallback } from 'react'
import { api, latestVersion, compareVersions, type Catalog, type CatalogMod, type Installed, type Fit, type ModEntry } from '../api'

export const keys = {
  boot: ['boot'] as const,
  catalog: ['catalog'] as const,
  installed: ['installed'] as const,
  sources: ['sources'] as const,
  storage: ['storage'] as const,
  lists: ['lists'] as const,
  community: ['community'] as const,
  comments: ['comments'] as const,
  review: ['review'] as const,
  sites: ['sites'] as const,
  favorites: ['favorites'] as const,
  favoriteCounts: ['favorites-count'] as const,
  servers: ['servers'] as const,
}

export function useBoot() {
  return useQuery({ queryKey: keys.boot, queryFn: api.bootstrap, staleTime: Infinity })
}

let catalogLoaded = false

/**
 * The mod catalog. After start the saved list is shown at once (no network wait) and the sources
 * are asked right after, on screen; later loads (every 10 minutes, and when the window comes back
 * after 5) ask the sources again, which costs little: unchanged lists answer "not modified".
 */
export function useCatalog(enabled = true) {
  const qc = useQueryClient()
  return useQuery({
    queryKey: keys.catalog,
    queryFn: async () => {
      if (!catalogLoaded) {
        const saved = await api.catalogCached().catch(() => null)
        if (saved) {
          catalogLoaded = true
          // The saved list is on screen now; ask the sources right behind it and swap in the answer.
          window.setTimeout(() => {
            void api
              .catalog(true)
              .then((fresh) => qc.setQueryData(keys.catalog, fresh))
              .catch(() => {})
          }, 0)
          return saved
        }
      }
      const c = await api.catalog(catalogLoaded)
      catalogLoaded = true
      return c
    },
    enabled,
    staleTime: 5 * 60_000,
    refetchInterval: 10 * 60_000,
    refetchOnWindowFocus: true,
  })
}

export function useInstalled(enabled = true) {
  return useQuery({ queryKey: keys.installed, queryFn: api.installed, enabled, staleTime: 0 })
}

/** Refreshes what changes after an action on mods. */
export function useRefresh() {
  const qc = useQueryClient()
  return useCallback(
    (what: { catalog?: boolean; boot?: boolean } = {}) => {
      void qc.invalidateQueries({ queryKey: keys.installed })
      void qc.invalidateQueries({ queryKey: keys.lists })
      if (what.catalog) void qc.invalidateQueries({ queryKey: keys.catalog })
      if (what.boot) void qc.invalidateQueries({ queryKey: keys.boot })
    },
    [qc],
  )
}

export type ModStatus = 'none' | 'installed' | 'update'

export function modStatus(mod: CatalogMod, installed: Installed | null | undefined): ModStatus {
  const im = installed?.state.mods[mod.key]
  if (!im) return 'none'
  if (installed?.state.pinned?.includes(mod.key)) return 'installed'
  const latest = latestVersion(mod.entry)
  if (latest && compareVersions(latest.version, im.version) > 0) return 'update'
  return 'installed'
}

/** How well a mod fits the build, as the engine judged it (family members count, helpers too). */
export function modFit(mod: CatalogMod, buildId: string | undefined): Fit {
  return (buildId && mod.fit?.[buildId]) || { fit: 'untested' }
}

/** A mod that cannot be installed on this build at all. One known not to work there ('broken') is
 * still shown, with a note, and can be installed. */
export function unavailable(f: Fit): boolean {
  return f.fit === 'impossible'
}

export function buildName(catalog: Catalog | undefined, id: string | undefined): string {
  return catalog?.builds.find((b) => b.id === id)?.name ?? id ?? ''
}

export type PopTier = 'hot' | 'popular' | 'rising' | 'new' | 'quiet'

export interface Popularity {
  score: number
  tier: PopTier
  stars?: number
  forks?: number
  downloads?: number
  /** For mods that do not live on GitHub: the numbers of the site they live on. */
  external?: ModEntry['external_stats']
}

/**
 * One popularity number from what we know: GitHub downloads, stars and forks, or the numbers of the
 * site a mod lives on (filled in by a curator), and the favourites in aVIary. A star, favourite or fork weighs more than a download, because
 * downloads also count updates.
 */
export function popularity(e: ModEntry, favorites = 0, now = Date.now()): Popularity {
  const ext = e.external_stats
  const downloads = e.downloads ?? ext?.downloads
  const score = (downloads ?? 0) + 15 * ((e.stars ?? 0) + favorites) + 25 * (e.forks ?? 0) + 10 * (ext?.likes ?? 0)
  const since = e.repo_created ?? e.versions.map((v) => v.released).filter(Boolean).sort()[0]
  const ageDays = since ? Math.max(1, (now - Date.parse(since)) / 86_400_000) : 365
  let tier: PopTier = 'quiet'
  if (score >= 1500) tier = 'hot'
  else if (score >= 400) tier = 'popular'
  else if (ageDays <= 10 && score / ageDays >= 25) tier = 'rising'
  else if (ageDays <= 7) tier = 'new'
  return { score, tier, stars: e.stars, forks: e.forks, downloads: e.downloads, external: ext }
}

export function useModLists(enabled = true) {
  return useQuery({ queryKey: keys.lists, queryFn: api.modLists, enabled, staleTime: 0 })
}

/** Mod lists and followed GitHub mods. */
export function useSources() {
  return useQuery({ queryKey: keys.sources, queryFn: api.sources })
}
