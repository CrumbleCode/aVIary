import { useQuery, useQueryClient } from '@tanstack/react-query'
import { api, type Favorite } from '../api'
import { answered, clicked, favoritesOf, mergeCounts, type FavoriteCounts } from '../favorites'
import { keys } from './data'

const listQuery = { queryKey: keys.favorites, queryFn: api.favorites, staleTime: Infinity }

/** The player's favourites by mod key. */
export function useFavorites() {
  return useQuery(listQuery)
}

export function useIsFavorite(key: string): boolean {
  return useQuery({ ...listQuery, select: (l: Record<string, Favorite>) => key in l }).data ?? false
}

function useCounts<T>(select: (c: FavoriteCounts) => T): T | undefined {
  const qc = useQueryClient()
  return useQuery({
    queryKey: keys.favoriteCounts,
    queryFn: async () => {
      const fresh = await api.favoriteCounts()
      return mergeCounts(qc.getQueryData<FavoriteCounts>(keys.favoriteCounts), fresh)
    },
    staleTime: 10 * 60_000,
    refetchInterval: 10 * 60_000,
    retry: false,
    select,
  }).data
}

/** How many players have this mod as favourite, this one included. */
export function useFavoriteCount(key: string): number {
  const mine = useIsFavorite(key)
  return useCounts((c) => favoritesOf(key, c, mine)) ?? (mine ? 1 : 0)
}

/** The numbers as last listed: for sorting, so that a mod does not jump away under your own click. */
export function useListedCounts(): Record<string, number> | undefined {
  return useCounts((c) => c.counts)
}

/** Adds or removes a favourite: here at once, at the service right behind it. */
export function useSetFavorite() {
  const qc = useQueryClient()
  return async (key: string, name: string, on: boolean) => {
    const change = (f: (c: FavoriteCounts | undefined) => FavoriteCounts) => qc.setQueryData<FavoriteCounts>(keys.favoriteCounts, f)
    qc.setQueryData(keys.favorites, await api.favoriteSet(key, name, on))
    change((c) => clicked(c, key, on))
    // Offline or busy: it is sent with the next click or the next start.
    const told = await api.favoriteSend().catch(() => null)
    if (told) change((c) => answered(c, told))
  }
}
