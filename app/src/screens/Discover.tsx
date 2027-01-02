import { normalizeQuery, search } from '../search'
import { useDeferredValue, useMemo, useState } from 'react'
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


export function Discover({ query, onOpen }: { query: string; onOpen: (key: string) => void }) {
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
  const q = useDeferredValue(normalizeQuery(query))
  const lang = i18n.language
  const buildId = installed.data?.build_id
  const favorites = useListedCounts()

  const { mods, hidden } = useMemo(() => {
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
    // The id too: it stays the same when a mod gets another name.
    const found = search(listed, q, (m) => [m.entry.name, m.entry.id], (m) => [m.entry.author, tr(m.entry.summary, lang), ...m.entry.category])
    const list = [...found.keys()]
    const released = (m: CatalogMod) => latestVersion(m.entry)?.released ?? ''
    const created = (m: CatalogMod) => m.entry.repo_created ?? m.entry.versions.map((v) => v.released).sort()[0] ?? ''
    const rank = (m: CatalogMod) => {
      const f = modFit(m, buildId)
      return unavailable(f) ? 2 : f.fit === 'broken' ? 1 : 0
    }
    const sorted = list.sort((a, b) => {
      if (rank(a) !== rank(b)) return rank(a) - rank(b)
      if (found.get(a) !== found.get(b)) return (found.get(b) ?? 0) - (found.get(a) ?? 0)
      const by = bySort(
        { name: a.entry.name, created: created(a), updated: released(a) },
        { name: b.entry.name, created: created(b), updated: released(b) },
        sort,
      )
      if (by !== null) return by
      const trust = (m: CatalogMod) => (m.trust === 'checked' ? 0 : m.trust === 'signed' ? 1 : 2)
      return (
        popularity(b.entry, favorites?.[b.key]).score - popularity(a.entry, favorites?.[a.key]).score || trust(a) - trust(b) || a.entry.name.localeCompare(b.entry.name)
      )
    })
    return { mods: sorted, hidden }
  }, [catalog.data, installed.data, q, cat, have, sort, lang, buildId, showAll, favorites])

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
          {mods.map((m) => (
            <li key={m.key}>
              <ModCard mod={m} installed={installed.data} build={build} onOpen={() => onOpen(m.key)} />
            </li>
          ))}
        </ul>
      )}
      {(hidden > 0 || showAll) && (
        <div className="show-all">
          <button type="button" className="btn-ghost" onClick={() => setShowAll((s) => !s)}>
            {showAll ? t('discover.hideUnavailable', { build }) : t('discover.showUnavailable', { count: hidden, build })}
          </button>
        </div>
      )}
    </div>
  )
}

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

export function ModCard({ mod, installed, build, onOpen }: { mod: CatalogMod; installed: Installed | null | undefined; build: string; onOpen: () => void }) {
  const { t, i18n } = useTranslation()
  const flow = useFlow()
  const status = modStatus(mod, installed)
  const off = unavailable(modFit(mod, installed?.build_id))
  return (
    <article className={off ? 'card unavailable' : 'card'}>
      <button type="button" className="card-open" onClick={onOpen} aria-label={mod.entry.name} tabIndex={-1}>
        <ModImage entry={mod.entry} className="card-img" lazy />
      </button>
      <FavoriteButton mod={mod} look="card" />
      <div className="card-body">
        <h3>
          <button type="button" className="link-title" onClick={onOpen}>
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
}
