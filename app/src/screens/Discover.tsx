import { normalizeQuery, search } from '../search'
import { memo, useEffect, useMemo, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useQueryClient } from '@tanstack/react-query'
import { ArrowRight, CheckCircle2, Download, RefreshCw } from 'lucide-react'
import { api, latestVersion, toUiError, tr, type CatalogMod, type Installed } from '../api'
import { EmptyIcon, Loading, ModImage } from '../components/Visuals'
import { ErrorBox } from '../components/ErrorBox'
import { buildName, keys, modFit, modStatus, popularity, unavailable, useCatalog, useInstalled } from '../hooks/data'
import { PopularityLine } from '../components/Popularity'
import { FavoriteButton } from '../components/Favorite'
import { useListedCounts } from '../hooks/favorites'
import { useFlow } from '../flow/context'

import { LOCAL } from '../addMod'
import { bySort, type Sort } from '../sort'

const CATEGORIES = ['all', 'gameplay', 'characters', 'vehicles', 'music', 'camera', 'coop', 'menus', 'tools'] as const

/** How many cards come in at a time. */
const STEP = 60

/** `query` comes in a little after the search box, so that typing never waits for the list. */
export const Discover = memo(function Discover({ query, onOpen }: { query: string; onOpen: (key: string) => void }) {
  const { t, i18n } = useTranslation()
  const catalog = useCatalog()
  const installed = useInstalled()
  const qc = useQueryClient()
  const flow = useFlow()
  const [cat, setCat] = useState<(typeof CATEGORIES)[number]>('all')
  const [sort, setSort] = useState<Sort>('popular')
  const [have, setHave] = useState<'all' | 'no' | 'yes'>('all')
  const [refreshing, setRefreshing] = useState(false)
  const [showAll, setShowAll] = useState(false)
  const q = normalizeQuery(query)
  const lang = i18n.language
  const buildId = installed.data?.build_id
  const favorites = useListedCounts()

  // In order, before the search: a letter more or less changes which mods fit, not how they are sorted.
  const { ordered, hidden } = useMemo(() => {
    let hidden = 0
    const listed = (catalog.data?.mods ?? []).filter((m) => {
      // Files from this computer are in My mods; there is nothing to discover about them.
      if (m.source_id === LOCAL) return false
      if (have !== 'yes' && unavailable(modFit(m, buildId)) && !showAll) {
        hidden++
        return false
      }
      if (cat !== 'all' && !m.entry.category.includes(cat)) return false
      if (have !== 'all' && (modStatus(m, installed.data) === 'none') !== (have === 'no')) return false
      return true
    })
    const rows = listed.map((mod) => {
      const f = modFit(mod, buildId)
      return {
        mod,
        name: mod.entry.name,
        updated: latestVersion(mod.entry)?.released ?? '',
        created: mod.entry.repo_created ?? mod.entry.versions.map((v) => v.released).sort()[0] ?? '',
        rank: unavailable(f) ? 2 : f.fit === 'broken' ? 1 : 0,
        score: popularity(mod.entry, favorites?.[mod.key]).score,
        trust: mod.trust === 'checked' ? 0 : mod.trust === 'signed' ? 1 : 2,
      }
    })
    rows.sort(
      (a, b) => a.rank - b.rank || (bySort(a, b, sort) ?? (b.score - a.score || a.trust - b.trust || a.name.localeCompare(b.name))),
    )
    return { ordered: rows, hidden }
  }, [catalog.data, installed.data, cat, have, sort, buildId, showAll, favorites])

  const mods = useMemo(() => {
    if (!q) return ordered.map((r) => r.mod)
    // The id too: it stays the same when a mod gets another name.
    const found = search(ordered, q, (r) => [r.name, r.mod.entry.id], (r) => [r.mod.entry.author, tr(r.mod.entry.summary, lang), ...r.mod.entry.category])
    // Equal ones keep the order they had.
    return [...found].sort(([a, x], [b, y]) => a.rank - b.rank || y - x).map(([r]) => r.mod)
  }, [ordered, q, lang])

  // A screen or two of cards at first; more come in while scrolling.
  const list = [q, cat, have, sort, buildId].join('|')
  const [shown, setShown] = useState({ list, n: STEP })
  const count = shown.list === list ? shown.n : STEP
  const more = useRef<HTMLDivElement>(null)
  const waiting = mods.length > count
  useEffect(() => {
    const el = more.current
    if (!el || !waiting) return
    const watch = new IntersectionObserver(
      (seen) => {
        if (seen.some((e) => e.isIntersecting)) setShown({ list, n: count + STEP })
      },
      { root: el.closest('.content'), rootMargin: '1500px 0px' },
    )
    watch.observe(el)
    return () => watch.disconnect()
  }, [list, count, waiting])

  if (catalog.isPending) return <Loading label={t('common.loading')} />
  if (catalog.isError) return <ErrorBox error={toUiError(catalog.error)} action={() => void catalog.refetch()} />

  const retry = () => void api.catalog(true, true).then((c) => qc.setQueryData(keys.catalog, c))
  const build = buildName(catalog.data, buildId)
  // Featured: the most downloaded checked mod (not a helper) the player does not have yet.
  const featured =
    !q && cat === 'all' && have === 'all'
      ? mods.find((m) => m.trust === 'checked' && m.entry.kind === 'mod' && !unavailable(modFit(m, buildId)) && modStatus(m, installed.data) === 'none') ??
        mods.find((m) => m.trust === 'checked' && m.entry.kind === 'mod' && !unavailable(modFit(m, buildId)))
      : undefined

  return (
    <div className="page">
      {catalog.data.offline && (
        <div className="banner warn" role="status">
          <span>{t('discover.offline')}</span>
          <button type="button" className="btn-secondary small" onClick={retry}>
            {t('common.tryAgain')}
          </button>
        </div>
      )}
      {catalog.data.problems.length > 0 && !catalog.data.offline && (
        <details className="banner warn">
          <summary>{t('errors.sources')}</summary>
          <ul>
            {catalog.data.problems.map((p) => (
              <li key={p.source_id}>
                <strong>{p.source_name}</strong>: {t(`errors.${p.kind}`, { defaultValue: t('errors.other') })}
              </li>
            ))}
          </ul>
        </details>
      )}

      {featured && (
        <section className="hero" aria-label={t('discover.featured')}>
          <div className="hero-art">
            <ModImage entry={featured.entry} />
          </div>
          <div className="hero-body">
            <span className="eyebrow">{t('discover.featured')}</span>
            <h2>{featured.entry.name}</h2>
            <p>{tr(featured.entry.summary, lang)}</p>
            <TrustBadges mod={featured} buildId={buildId} build={build} />
            <div className="row">
              {modStatus(featured, installed.data) === 'none' && (
                <button type="button" className="btn-primary big" onClick={() => flow.install(featured)}>
                  <Download size={18} />
                  {t('discover.install')}
                </button>
              )}
              <button type="button" className="btn-secondary big" onClick={() => onOpen(featured.key)}>
                {t('discover.view')}
                <ArrowRight size={18} />
              </button>
            </div>
          </div>
        </section>
      )}

      <div className="page-head">
        <h1>{q ? `“${query.trim()}”` : t('discover.allMods')}</h1>
        <button
          type="button"
          className="btn-secondary refresh"
          disabled={refreshing}
          onClick={() => {
            setRefreshing(true)
            void api
              .catalog(true, true)
              .then((c) => qc.setQueryData(keys.catalog, c))
              .finally(() => setRefreshing(false))
          }}
          title={t('discover.refreshHelp')}
        >
          <RefreshCw size={15} className={refreshing ? 'spin' : undefined} />
          {t('discover.refresh')}
        </button>
        <select value={have} onChange={(e) => setHave(e.target.value as typeof have)} aria-label={t('discover.have')} className="select">
          <option value="all">{t('discover.haveAll')}</option>
          <option value="no">{t('discover.haveNo')}</option>
          <option value="yes">{t('discover.haveYes')}</option>
        </select>
        <select value={sort} onChange={(e) => setSort(e.target.value as Sort)} aria-label="sort" className="select">
          <option value="popular">{t('discover.sortPopular')}</option>
          <option value="new">{t('discover.sortNew')}</option>
          <option value="updated">{t('discover.sortUpdated')}</option>
          <option value="name">{t('discover.sortName')}</option>
        </select>
      </div>
      <div className="toolbar">
        <div className="chips" role="radiogroup" aria-label="categories">
          {CATEGORIES.map((c) => (
            <button key={c} type="button" role="radio" aria-checked={cat === c} className={cat === c ? 'chip on' : 'chip'} onClick={() => setCat(c)}>
              {t(`categories.${c}`)}
            </button>
          ))}
        </div>
      </div>
      {mods.length === 0 ? (
        <div className="empty">
          <EmptyIcon />
          <p>{t('discover.empty')}</p>
        </div>
      ) : (
        <ul className="grid">
          {mods.slice(0, count).map((m) => (
            <li key={m.key}>
              <ModCard mod={m} installed={installed.data} build={build} onOpen={onOpen} />
            </li>
          ))}
        </ul>
      )}
      {waiting && <div ref={more} aria-hidden="true" />}
      {(hidden > 0 || showAll) && (
        <div className="show-all">
          <button type="button" className="btn-ghost" onClick={() => setShowAll((s) => !s)}>
            {showAll ? t('discover.hideUnavailable', { build }) : t('discover.showUnavailable', { count: hidden, build })}
          </button>
        </div>
      )}
    </div>
  )
})

export function TrustBadges({ mod, buildId, build }: { mod: CatalogMod; buildId?: string; build: string }) {
  const { t } = useTranslation()
  const f = modFit(mod, buildId)
  return (
    <div className="badges">
      {f.fit === 'works' && <span className="badge works">{t('fit.works', { build })}</span>}
      {f.fit === 'likely' && (
        <span className="badge likely" title={t('fit.likelyHelp', { via: f.via, build })}>
          {t('fit.likely', { via: f.via })}
        </span>
      )}
      {f.fit === 'broken' && <span className="badge unverified">{t('fit.broken', { build })}</span>}
      {f.fit === 'impossible' && <span className="badge unverified">{t('fit.impossible', { build })}</span>}
      {mod.trust === 'unverified' && <span className="badge unverified">{t('discover.unverified')}</span>}
      {mod.entry.kind === 'framework' && <span className="badge plain">{t('discover.helper')}</span>}
    </div>
  )
}

/** Drawn again only when something of this mod changes. `onOpen` has to stay the same function for that. */
export const ModCard = memo(function ModCard({ mod, installed, build, onOpen }: { mod: CatalogMod; installed: Installed | null | undefined; build: string; onOpen: (key: string) => void }) {
  const open = () => onOpen(mod.key)
  const { t, i18n } = useTranslation()
  const flow = useFlow()
  const status = modStatus(mod, installed)
  const off = unavailable(modFit(mod, installed?.build_id))
  return (
    <article className={off ? 'card unavailable' : 'card'}>
      <button type="button" className="card-open" onClick={open} aria-label={mod.entry.name} tabIndex={-1}>
        <ModImage entry={mod.entry} className="card-img" lazy />
      </button>
      <FavoriteButton mod={mod} look="card" />
      <div className="card-body">
        <h3>
          <button type="button" className="link-title" onClick={open}>
            {mod.entry.name}
          </button>
        </h3>
        <span className="by">{t('discover.by', { author: mod.entry.author })}</span>
        <p className="summary">{tr(mod.entry.summary, i18n.language)}</p>
        <TrustBadges mod={mod} buildId={installed?.build_id} build={build} />
      </div>
      <div className="card-foot">
        <PopularityLine entry={mod.entry} modKey={mod.key} />
        {status === 'none' && !off && (
          <button type="button" className="btn-primary" onClick={() => flow.install(mod)}>
            {t('discover.install')}
          </button>
        )}
        {status === 'installed' && (
          <span className="installed-mark">
            <CheckCircle2 size={15} />
            {t('discover.installed')}
          </span>
        )}
        {status === 'update' && (
          <button type="button" className="btn-primary" onClick={() => flow.update(mod.key, mod.entry.name)}>
            {t('discover.update')}
          </button>
        )}
      </div>
    </article>
  )
})
