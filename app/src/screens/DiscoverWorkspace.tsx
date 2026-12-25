import { useEffect, useLayoutEffect, useRef, type KeyboardEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { Compass, X } from 'lucide-react'
import { BROWSE_TAB_ID, stepTab, type DiscoverSession, type DiscoverTab } from '../discoverTabs'
import { useCatalog } from '../hooks/data'
import { Discover } from './Discover'
import { ModPage } from './ModPage'

interface Props {
  session: DiscoverSession
  query: string
  /** The Discover workspace is on screen (not My mods / Settings). */
  visible: boolean
  onOpen: (key: string) => void
  onActivate: (id: string) => void
  onClose: (id: string) => void
}

/**
 * Discover workspace: a tab strip over the Browse list and every opened mod.
 * All panels stay mounted; inactive ones use `hidden`, so list filters and
 * per-panel scroll positions survive tab switches and sidebar detours.
 */
export function DiscoverWorkspace({ session, query, visible, onOpen, onActivate, onClose }: Props) {
  const { t } = useTranslation()
  const catalog = useCatalog()
  const rootRef = useRef<HTMLDivElement>(null)
  const panels = useRef(new Map<string, HTMLDivElement>())
  const scrollTop = useRef(new Map<string, number>())
  const modKeys = useRef<string[]>([])

  const nameFor = (tab: DiscoverTab) => {
    if (tab.kind === 'browse') return t('discoverTabs.browse')
    return catalog.data?.mods.find((m) => m.key === tab.key)?.entry.name ?? tab.key
  }

  const focusTab = (id: string) => {
    const btn = rootRef.current?.querySelector<HTMLElement>(`[role="tab"][data-tab-id="${CSS.escape(id)}"]`)
    btn?.focus({ preventScroll: true })
  }

  const onTabKeyDown = (e: KeyboardEvent<HTMLButtonElement>, id: string) => {
    let next: string | null = null
    if (e.key === 'ArrowRight') next = stepTab(session, id, 1)
    else if (e.key === 'ArrowLeft') next = stepTab(session, id, -1)
    else if (e.key === 'Home') next = stepTab(session, id, 'first')
    else if (e.key === 'End') next = stepTab(session, id, 'last')
    if (next === null) return
    e.preventDefault()
    onActivate(next)
    focusTab(next)
  }

  // Restore the scroll offset of the panel that becomes active.
  useLayoutEffect(() => {
    const panel = panels.current.get(session.active)
    const saved = scrollTop.current.get(session.active)
    if (panel && saved !== undefined) panel.scrollTop = saved
  }, [session.active])

  // After closing a tab, return focus to the card that opened it on Browse,
  // or else to the newly active tab.
  useEffect(() => {
    const current = session.tabs.flatMap((tab) => (tab.kind === 'mod' ? [tab.key] : []))
    const closed = modKeys.current.filter((key) => !current.includes(key))
    modKeys.current = current
    if (!visible || closed.length === 0) return
    if (session.active === BROWSE_TAB_ID) {
      for (const key of closed) {
        const card = rootRef.current?.querySelector<HTMLElement>(
          `[data-discover-panel="browse"] [data-mod-key="${CSS.escape(key)}"] .link-title`,
        )
        if (card) {
          card.focus({ preventScroll: true })
          return
        }
      }
    }
    focusTab(session.active)
  }, [session, visible])

  return (
    <div className="discover-workspace" hidden={!visible} ref={rootRef}>
      <div className="discover-tabs" role="tablist" aria-label={t('discoverTabs.tabs')}>
        {session.tabs.map((tab) => {
          const selected = tab.id === session.active
          const name = nameFor(tab)
          return (
            <div className={selected ? 'discover-tab-item on' : 'discover-tab-item'} role="presentation" key={tab.id}>
              <button
                type="button"
                role="tab"
                id={`discover-tab-${tab.id}`}
                data-tab-id={tab.id}
                className="discover-tab"
                aria-selected={selected}
                aria-controls={`discover-panel-${tab.id}`}
                tabIndex={selected ? 0 : -1}
                onClick={() => onActivate(tab.id)}
                onKeyDown={(e) => onTabKeyDown(e, tab.id)}
              >
                {tab.kind === 'browse' && <Compass size={14} />}
                <span className="discover-tab-label">{name}</span>
              </button>
              {tab.kind === 'mod' && (
                <button
                  type="button"
                  className="discover-tab-close"
                  aria-label={t('discoverTabs.close', { name })}
                  title={t('discoverTabs.close', { name })}
                  onClick={() => onClose(tab.id)}
                >
                  <X size={13} />
                </button>
              )}
            </div>
          )
        })}
      </div>
      <div className="discover-panels">
        {session.tabs.map((tab) => (
          <div
            key={tab.id}
            role="tabpanel"
            id={`discover-panel-${tab.id}`}
            aria-labelledby={`discover-tab-${tab.id}`}
            className="discover-panel"
            data-discover-panel={tab.kind}
            hidden={tab.id !== session.active}
            ref={(el) => {
              if (el) panels.current.set(tab.id, el)
              else panels.current.delete(tab.id)
            }}
            onScroll={(e) => scrollTop.current.set(tab.id, e.currentTarget.scrollTop)}
          >
            {tab.kind === 'browse' ? (
              <Discover query={query} onOpen={(key) => onOpen(key)} />
            ) : (
              <ModPage modKey={tab.key} onBack={() => onActivate(BROWSE_TAB_ID)} />
            )}
          </div>
        ))}
      </div>
    </div>
  )
}
