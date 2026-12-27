import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Star } from 'lucide-react'
import { toUiError } from '../api'
import { ErrorBox } from '../components/ErrorBox'
import { Loading } from '../components/Visuals'
import { newestFirst } from '../favorites'
import { buildName, useCatalog, useInstalled } from '../hooks/data'
import { useFavorites, useSetFavorite } from '../hooks/favorites'
import { ModCard } from './Discover'

/** The mods the player gave a star, newest first. */
export function Favorites({ onOpen, onDiscover }: { onOpen: (key: string) => void; onDiscover: () => void }) {
  const { t } = useTranslation()
  const favorites = useFavorites()
  const catalog = useCatalog()
  const installed = useInstalled()
  const set = useSetFavorite()
  // A star taken away by accident can be given back: the card stays until the page is left.
  const [seen, setSeen] = useState<string[]>([])

  if (favorites.isPending || catalog.isPending) return <Loading label={t('common.loading')} />
  if (favorites.isError) return <ErrorBox error={toUiError(favorites.error)} action={() => void favorites.refetch()} />
  if (catalog.isError) return <ErrorBox error={toUiError(catalog.error)} action={() => void catalog.refetch()} />

  const mine = favorites.data
  const now = newestFirst(mine)
  if (now.some((k) => !seen.includes(k))) setSeen([...now.filter((k) => !seen.includes(k)), ...seen])
  const known = new Map(catalog.data.mods.map((m) => [m.key, m]))
  const cards = seen.flatMap((k) => known.get(k) ?? [])
  const gone = now.filter((k) => !known.has(k))
  const build = buildName(catalog.data, installed.data?.build_id)

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1>{t('favorites.title')}</h1>
          <p className="muted">{t('favorites.intro')}</p>
        </div>
      </div>
      {seen.length === 0 ? (
        <div className="empty">
          <div className="state-icon muted" aria-hidden="true">
            <Star size={28} />
          </div>
          <p>{t('favorites.empty')}</p>
          <button type="button" className="btn-primary" onClick={onDiscover}>
            {t('nav.discover')}
          </button>
        </div>
      ) : (
        <ul className="grid">
          {cards.map((m) => (
            <li key={m.key} className={m.key in mine ? undefined : 'fav-gone'}>
              <ModCard mod={m} installed={installed.data} build={build} onOpen={() => onOpen(m.key)} />
            </li>
          ))}
        </ul>
      )}
      {gone.length > 0 && (
        <section className="fav-lost">
          <h2>{t('favorites.lost')}</h2>
          <ul className="mod-list">
            {gone.map((k) => (
              <li key={k} className="mod-row">
                <div className="mod-row-main static">
                  <strong>{mine[k].name}</strong>
                </div>
                <button type="button" className="btn-secondary small" onClick={() => void set(k, mine[k].name, false)}>
                  {t('common.remove')}
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  )
}
