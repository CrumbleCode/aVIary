import { useTranslation } from 'react-i18next'
import { ExternalLink, Star } from 'lucide-react'
import { api, type CatalogMod } from '../api'
import { useFavoriteCount, useIsFavorite, useSetFavorite } from '../hooks/favorites'
import { hostLabel, repoPage } from '../links'
import { compact } from '../bytes'

/**
 * The star of a mod: a click adds it to the favourites. Its number is the stars on GitHub plus the
 * favourites in aVIary. `card`: small, on the picture; `page`: a full button with a label.
 */
export function FavoriteButton({ mod, look }: { mod: CatalogMod; look: 'card' | 'page' }) {
  const { t, i18n } = useTranslation()
  const on = useIsFavorite(mod.key)
  const here = useFavoriteCount(mod.key)
  const set = useSetFavorite()
  const total = (mod.entry.stars ?? 0) + here
  const what = t(on ? 'favorites.remove' : 'favorites.add')
  return (
    <button
      type="button"
      className={`${look === 'card' ? 'fav-pill' : 'btn-secondary big fav-button'}${on ? ' on' : ''}`}
      aria-pressed={on}
      aria-label={`${t('favorites.one')}: ${mod.entry.name}, ${t('pop.stars', { n: total })}`}
      title={what}
      onClick={() => void set(mod.key, mod.entry.name, !on)}
    >
      <Star size={look === 'card' ? 15 : 18} />
      {look === 'page' && <span>{t(on ? 'favorites.isOne' : 'favorites.one')}</span>}
      {total > 0 && <span className="fav-count">{compact(total, i18n.language)}</span>}
    </button>
  )
}

/** For a favourite: the way to its own page, where the player can give the maker a real star. */
export function StarThere({ mod }: { mod: CatalogMod }) {
  const { t } = useTranslation()
  const on = useIsFavorite(mod.key)
  const page = repoPage(mod.entry.homepage)
  if (!on || !page) return null
  const host = hostLabel(page)
  return (
    <button type="button" className="btn-ghost" title={t('favorites.thereHelp', { host })} onClick={() => void api.openLink(page)}>
      {t('favorites.there', { host })}
      <ExternalLink size={15} />
    </button>
  )
}
