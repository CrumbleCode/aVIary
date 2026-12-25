import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useQueryClient } from '@tanstack/react-query'
import { Compass, Layers, Play, Search, Settings as SettingsIcon, ShieldOff } from 'lucide-react'
import { api, toUiError } from './api'
import { Loading } from './components/Visuals'
import { ErrorBox } from './components/ErrorBox'
import { Dialog } from './components/Dialog'
import { TitleBar } from './components/TitleBar'
import { UpdateNotice } from './update/UpdateNotice'
import { FlowProvider } from './flow/Flow'
import { useFlow } from './flow/context'
import { listen } from '@tauri-apps/api/event'
import { parseLink } from './links'
import { keys, modStatus, useBoot, useCatalog, useInstalled } from './hooks/data'
import { resolveLanguage, setLanguage } from './i18n'
import {
  activateBrowse,
  activateTab,
  closeTab,
  initialDiscoverSession,
  openModTab,
  reopenClosedTab,
  type DiscoverSession,
} from './discoverTabs'
import { DiscoverWorkspace } from './screens/DiscoverWorkspace'
import { ModPage } from './screens/ModPage'
import { MyMods } from './screens/MyMods'
import { Settings } from './screens/Settings'
import { Wizard } from './screens/Wizard'

type Tab = 'discover' | 'mymods' | 'settings'
type View = { name: Tab } | { name: 'mod'; key: string } | { name: 'addgame' }

export default function App() {
  const { t } = useTranslation()
  const boot = useBoot()

  useEffect(() => {
    if (!boot.data) return
    setLanguage(resolveLanguage(boot.data.language))
    document.documentElement.dataset.theme = boot.data.theme === 'light' ? 'light' : 'dark'
  }, [boot.data])

  let body
  if (boot.isPending) body = <Loading label={t('common.loading')} />
  else if (boot.isError) body = <ErrorBox error={toUiError(boot.error)} action={() => void boot.refetch()} />
  else if (!boot.data.first_run_done || boot.data.installs.length === 0)
    body = <Wizard boot={boot.data} onDone={() => void boot.refetch()} />
  else
    return (
      <FlowProvider>
        <Shell />
      </FlowProvider>
    )
  return (
    <div className="app">
      <TitleBar />
      {body}
      <UpdateNotice />
    </div>
  )
}

function Shell() {
  const { t } = useTranslation()
  const boot = useBoot().data!
  const installed = useInstalled()
  const qc = useQueryClient()
  const flow = useFlow()
  const [view, setView] = useState<View>({ name: 'discover' })
  const [discover, setDiscover] = useState<DiscoverSession>(initialDiscoverSession)
  const [query, setQuery] = useState('')
  const [notice, setNotice] = useState<string | null>(null)
  const [importText, setImportText] = useState<string | null>(null)

  // Links clicked on the web (aviary://mod/<id>, aviary://list/<code>): show the mod or the list.
  useEffect(() => {
    const handle = (links: string[]) => {
      for (const raw of links) {
        const l = parseLink(raw)
        if (!l) setNotice(t('links.bad'))
        else if (l.kind === 'mod') {
          setDiscover((s) => openModTab(s, l.id))
          setView({ name: 'discover' })
        } else {
          setImportText(l.text)
          setView({ name: 'mymods' })
        }
      }
    }
    void api.takeLinks().then(handle)
    const un = listen('links', () => void api.takeLinks().then(handle))
    return () => void un.then((f) => f())
  }, [t])

  const nav = (name: Tab) => setView({ name })
  const tab = view.name === 'mod' ? 'mymods' : view.name
  const mods = Object.values(installed.data?.state.mods ?? {})
  const catalog = useCatalog(!!installed.data)
  const updates = (catalog.data?.mods ?? []).filter((m) => modStatus(m, installed.data) === 'update').length
  // Files placed by hand (e.g. a mod you are making yourself) count as well.
  const onCount = mods.filter((m) => m.enabled).length + (installed.data?.foreign ?? []).filter((f) => f.enabled).length
  const safe = !!installed.data?.state.safe_mode

  const startGame = async () => {
    const started = await api.play()
    setNotice(started ? t('dialogs.playStarted') : t('dialogs.playUnknown'))
  }
  const play = (withoutMods: boolean) =>
    flow.run(t('common.loading'), async () => {
      if (withoutMods) await api.safeMode(true)
      await startGame()
    })

  const switchGame = (id: string) =>
    void api.setActive(id).then((b) => {
      qc.setQueryData(keys.boot, b)
      void qc.invalidateQueries({ queryKey: keys.installed })
      // The catalog has every mod's fit for every build: switching needs no new download of the
      // mod list (the backend drops its copy itself when the player's extra sources need it).
      if (b.sources_enabled) void qc.invalidateQueries({ queryKey: keys.catalog })
    })

  const search = (
    <label className="search-wrap">
      <Search size={15} />
      <input
        type="search"
        className="search"
        placeholder={t('discover.search')}
        aria-label={t('discover.search')}
        value={query}
        onChange={(e) => {
          setQuery(e.target.value)
          setDiscover((s) => activateBrowse(s))
          setView({ name: 'discover' })
        }}
      />
    </label>
  )

  if (view.name === 'addgame') {
    return (
      <div className="app">
        <TitleBar />
        <Wizard
          boot={boot}
          addOnly
          onDone={() => {
            void qc.invalidateQueries({ queryKey: keys.boot })
            setView({ name: 'settings' })
          }}
        />
      </div>
    )
  }

  const items: { id: Tab; icon: typeof Compass; count?: number; updates?: number }[] = [
    { id: 'discover', icon: Compass },
    { id: 'mymods', icon: Layers, count: mods.length || undefined, updates: updates || undefined },
    { id: 'settings', icon: SettingsIcon },
  ]

  return (
    <div className="app">
      <UpdateNotice />
      <TitleBar>{search}</TitleBar>
      <div className="shell">
        <nav className="sidebar" aria-label="aVIary">
          <div className="nav-label">{t('nav.menu')}</div>
          <ul>
            {items.map(({ id, icon: Icon, count, updates }) => (
              <li key={id}>
                <button
                  type="button"
                  className={tab === id ? 'nav-item on' : 'nav-item'}
                  aria-current={tab === id ? 'page' : undefined}
                  onClick={() => nav(id)}
                >
                  <Icon size={18} />
                  {t(`nav.${id}`)}
                  {updates !== undefined ? (
                    <span className="nav-count update" title={t('mymods.updatesWaiting', { count: updates })}>
                      ↑{updates}
                    </span>
                  ) : (
                    count !== undefined && <span className="nav-count">{count}</span>
                  )}
                </button>
              </li>
            ))}
          </ul>

          <div className="game-card">
            <span className="eyebrow">{t('nav.game')}</span>
            <select className="select" value={boot.active ?? ''} onChange={(e) => switchGame(e.target.value)} aria-label={t('nav.game')}>
              {boot.installs.map((i) => (
                <option key={i.id} value={i.id}>
                  {i.label}
                </option>
              ))}
            </select>
            <div className="game-meta">
              <span className={safe ? 'status-dot off' : 'status-dot'} />
              {safe ? t('mymods.safeModeBanner') : t('nav.modsOn', { count: onCount })}
            </div>
            <button type="button" className="btn-play" onClick={() => play(false)} disabled={installed.data?.repair.roots_missing}>
              <Play size={18} fill="currentColor" />
              {t('nav.play')}
            </button>
            <button type="button" className="btn-link small play-alt" onClick={() => play(true)}>
              <ShieldOff size={14} />
              {t('nav.playWithoutMods')}
            </button>
          </div>
        </nav>
        <main className="content">
          <DiscoverWorkspace
            session={discover}
            query={query}
            visible={view.name === 'discover'}
            onOpen={(key) => {
              setDiscover((s) => openModTab(s, key))
              setView({ name: 'discover' })
            }}
            onActivate={(id) => setDiscover((s) => activateTab(s, id))}
            onClose={(id) => setDiscover((s) => closeTab(s, id))}
            onReopen={(key) => setDiscover((s) => reopenClosedTab(s, key))}
          />
          {view.name === 'mymods' && (
            <MyMods
              onOpen={(key) => setView({ name: 'mod', key })}
              onChooseAgain={() => setView({ name: 'addgame' })}
              onDiscover={() => nav('discover')}
              importText={importText}
              onImportShown={() => setImportText(null)}
            />
          )}
          {view.name === 'mod' && <ModPage key={view.key} modKey={view.key} onBack={() => nav('mymods')} />}
          {view.name === 'settings' && <Settings boot={boot} onAddGame={() => setView({ name: 'addgame' })} />}
        </main>
      </div>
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
