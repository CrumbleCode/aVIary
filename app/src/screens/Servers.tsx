import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useQuery } from '@tanstack/react-query'
import { ExternalLink, RefreshCw, Search, Users } from 'lucide-react'
import { api, toUiError, type Server } from '../api'
import { Dialog } from '../components/Dialog'
import { ErrorBox } from '../components/ErrorBox'
import { EmptyIcon, Loading } from '../components/Visuals'
import { keys } from '../hooks/data'
import { filterServers, isFull } from '../servers'

/** The public servers of AmericasM, a multiplayer apart from aVIary. Join hands over to that program. */
export function Servers() {
  const { t } = useTranslation()
  // Asked for when this page opens (a list younger than a minute is shown again) and on Refresh.
  const list = useQuery({ queryKey: keys.servers, queryFn: api.servers, staleTime: 60_000, retry: false, refetchOnReconnect: false })
  const [query, setQuery] = useState('')
  const [notice, setNotice] = useState<string | null>(null)

  // The message for "network" is about the mod list.
  const problem = (e: unknown) => {
    const { kind, detail } = toUiError(e)
    return { kind: kind === 'network' ? 'servers' : 'servers_answer', detail }
  }
  const join = (s: Server) =>
    api
      .serverJoin(s.id)
      .then(() => setNotice(t('servers.opening')))
      .catch((e) => setNotice(t(`errors.${toUiError(e).kind}`, { defaultValue: t('errors.other') })))

  if (list.isPending) return <Loading label={t('common.loading')} />
  if (!list.data) return <ErrorBox error={problem(list.error)} action={() => void list.refetch()} />

  const { servers, installed } = list.data
  const shown = filterServers(servers, query)
  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1>{t('servers.title')}</h1>
          <p className="muted">{t('servers.intro')}</p>
        </div>
      </div>
      {!installed && (
        <div className="banner info">
          <span>{t('servers.missing')}</span>
          <button type="button" className="btn-secondary small" onClick={() => void api.serversSite()}>
            <ExternalLink size={14} />
            americasm.tech
          </button>
        </div>
      )}
      {list.isError && (
        <div className="banner warn" role="status">
          <span>{t(`errors.${problem(list.error).kind}`)}</span>
        </div>
      )}
      <div className="toolbar">
        <label className="search-wrap">
          <Search size={15} />
          <input type="search" className="search" placeholder={t('servers.search')} aria-label={t('servers.search')} value={query} onChange={(e) => setQuery(e.target.value)} />
        </label>
        <button type="button" className="btn-secondary" disabled={list.isFetching} onClick={() => void list.refetch()}>
          <RefreshCw size={15} className={list.isFetching ? 'spin' : undefined} />
          {t('discover.refresh')}
        </button>
      </div>
      {shown.length === 0 ? (
        <div className="empty">
          <EmptyIcon />
          <p>{t(servers.length === 0 ? 'servers.none' : 'servers.empty')}</p>
        </div>
      ) : (
        <ul className="mod-list">
          {shown.map((s) => (
            <li key={s.id} className="mod-row">
              <div className="mod-row-main static server">
                <strong>{s.name}</strong>
                {(s.tags.length > 0 || s.about) && <span className="muted small">{[s.tags.join(', '), s.about].filter(Boolean).join(' · ')}</span>}
              </div>
              {s.whitelist && (
                <span className="badge untested" title={t('servers.whitelistHelp')}>
                  {t('servers.whitelist')}
                </span>
              )}
              {isFull(s) && <span className="badge plain">{t('servers.full')}</span>}
              <span className="muted small server-count" title={t('servers.players')}>
                <Users size={14} aria-hidden="true" />
                {s.places ? `${s.players} / ${s.places}` : s.players}
              </span>
              <button
                type="button"
                className="btn-primary small"
                disabled={!installed || isFull(s)}
                aria-label={t('servers.joinName', { name: s.name })}
                onClick={() => void join(s)}
              >
                {t('servers.join')}
              </button>
            </li>
          ))}
        </ul>
      )}
      <Dialog
        open={!!notice}
        title={notice ?? ''}
        onClose={() => setNotice(null)}
        actions={
          <button type="button" className="btn-primary" onClick={() => setNotice(null)} autoFocus>
            {t('common.close')}
          </button>
        }
      />
    </div>
  )
}
