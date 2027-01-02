import { useCallback, useDeferredValue, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { useQueryClient } from '@tanstack/react-query'
import { BookOpen, Compass, Layers, Play, Search, Settings as SettingsIcon, ShieldOff, Star } from 'lucide-react'
import { api, toUiError } from './api'
import { Loading } from './components/Visuals'
import { ErrorBox } from './components/ErrorBox'
import { Dialog } from './components/Dialog'
import { TitleBar } from './components/TitleBar'
import { UpdateNotice } from './update/UpdateNotice'
import { FlowProvider } from './flow/Flow'
import { SameModsProvider } from './components/SameMods'
import { useFlow } from './flow/context'
import { listen } from '@tauri-apps/api/event'
import { parseLink } from './links'
import { keys, modStatus, useBoot, useCatalog, useInstalled } from './hooks/data'
import { useFavorites } from './hooks/favorites'
import { resolveLanguage, setLanguage } from './i18n'
import { Discover } from './screens/Discover'
import { Favorites } from './screens/Favorites'
import { Guides } from './screens/Guides'
import { ModPage } from './screens/ModPage'
import { replacements } from './replaced'
import { MyMods } from './screens/MyMods'
import { Settings } from './screens/Settings'
import { Wizard } from './screens/Wizard'

type Tab = 'discover' | 'favorites' | 'mymods' | 'guides' | 'settings'
type View = { name: Tab } | { name: 'mod'; key: string; from: Exclude<Tab, 'settings'> } | { name: 'addgame' }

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
        <SameModsProvider>
          <Shell />
        </SameModsProvider>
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
  const [query, setQuery] = useState('')
  // The box shows a letter at once; the list follows right behind it.
  const listQuery = useDeferredValue(query)
  const openFromDiscover = useCallback((key: string) => setView({ name: 'mod', key, from: 'discover' }), [])
  const [notice, setNotice] = useState<string | null>(null)
  const [importText, setImportText] = useState<string | null>(null)

  // Links clicked on the web (aviary://mod/<id>, aviary://list/<code>): show the mod or the list.
  useEffect(() => {
    const handle = (links: string[]) => {
      for (const raw of links) {
        const l = parseLink(raw)
        if (!l) setNotice(t('links.bad'))
        else if (l.kind === 'mod') setView({ name: 'mod', key: l.id, from: 'discover' })
        else if (l.kind === 'login')
          api
            .communityFinish(l.code)
            .catch(() => setNotice(t('community.no.sign_in')))
            .finally(() => {
              void qc.invalidateQueries({ queryKey: keys.community })
              void qc.invalidateQueries({ queryKey: keys.comments })
            })
        else {
          setImportText(l.text)
          setView({ name: 'mymods' })
        }
      }
    }
    void api.takeLinks().then(handle)
    const un = listen('links', () => void api.takeLinks().then(handle))
    return () => void un.then((f) => f())
  }, [t, qc])

  // Every page opens where the player left it: back from a mod, the list is still at that mod.
  const content = useRef<HTMLElement>(null)
  const places = useRef<Partial<Record<View['name'], number>>>({})
  useLayoutEffect(() => {
    if (content.current) content.current.scrollTop = view.name === 'mod' ? 0 : (places.current[view.name] ?? 0)
  }, [view])

  const nav = (name: Tab) => setView({ name })
  const tab = view.name === 'mod' ? view.from : view.name
  const mods = Object.values(installed.data?.state.mods ?? {})
  const catalog = useCatalog(!!installed.data)
  const stars = Object.keys(useFavorites().data ?? {}).length
  const successors = replacements(Object.keys(installed.data?.state.mods ?? {}), installed.data?.state.pinned ?? [], catalog.data?.mods ?? [])
  const updates = (catalog.data?.mods ?? []).filter((m) => modStatus(m, installed.data) === 'update' && !successors.has(m.key)).length + successors.size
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
          // Another search is another list: start at its top.
          places.current.discover = 0
          if (view.name === 'discover' && content.current) content.current.scrollTop = 0
          if (view.name !== 'discover') setView({ name: 'discover' })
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
    { id: 'favorites', icon: Star, count: stars || undefined },
    { id: 'mymods', icon: Layers, count: mods.length || undefined, updates: updates || undefined },
    { id: 'guides', icon: BookOpen },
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
        <main
          className="content"
          ref={content}
          onScroll={(e) => {
            if (view.name !== 'mod') places.current[view.name] = e.currentTarget.scrollTop
          }}
        >
          {/* Stays alive while another page shows, so its filter, sorting and place are kept. */}
          <div hidden={view.name !== 'discover'}>
            <Discover query={listQuery} onOpen={openFromDiscover} />
          </div>
          {view.name === 'favorites' && <Favorites onOpen={(key) => setView({ name: 'mod', key, from: 'favorites' })} onDiscover={() => nav('discover')} />}
          {view.name === 'mymods' && (
            <MyMods
              onOpen={(key) => setView({ name: 'mod', key, from: 'mymods' })}
              onChooseAgain={() => setView({ name: 'addgame' })}
              onDiscover={() => nav('discover')}
              importText={importText}
              onImportShown={() => setImportText(null)}
            />
          )}
          {view.name === 'guides' && (
            <Guides onOpen={(key) => setView({ name: 'mod', key, from: 'guides' })} onDiscover={() => nav('discover')} />
          )}
          {view.name === 'mod' && <ModPage key={view.key} modKey={view.key} onBack={() => nav(view.from)} />}
          {view.name === 'settings' && <Settings boot={boot} onAddGame={() => setView({ name: 'addgame' })} onAddMod={() => nav('mymods')} />}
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
