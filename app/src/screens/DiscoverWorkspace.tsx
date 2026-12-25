import { createPortal } from 'react-dom'
import { useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent, type MouseEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { Compass, RotateCcw, X } from 'lucide-react'
import { BROWSE_TAB_ID, modTabId, stepTab, type DiscoverSession, type DiscoverTab } from '../discoverTabs'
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
  onReopen: (key: string) => void
}

interface TabMenuState {
  x: number
  y: number
  tabId: string | null
  returnFocusId: string
}

function enabledMenuItems(menu: HTMLElement): HTMLButtonElement[] {
  return Array.from(menu.querySelectorAll<HTMLButtonElement>('button[role="menuitem"]:not(:disabled)'))
}

/**
 * Discover workspace: a tab strip over the Browse list and every opened mod.
 * All panels stay mounted; inactive ones use `hidden`, so list filters and
 * per-panel scroll positions survive tab switches and sidebar detours.
 */
export function DiscoverWorkspace({ session, query, visible, onOpen, onActivate, onClose, onReopen }: Props) {
  const { t } = useTranslation()
  const catalog = useCatalog()
  const rootRef = useRef<HTMLDivElement>(null)
  const panels = useRef(new Map<string, HTMLDivElement>())
  const scrollTop = useRef(new Map<string, number>())
  const modKeys = useRef<string[]>([])
  const tabs = useRef(new Map<string, HTMLButtonElement>())
  const menuRef = useRef<HTMLDivElement>(null)
  const focusAfterMenu = useRef<string | null>(null)
  const [menu, setMenu] = useState<TabMenuState | null>(null)
  const menuId = useId()

  const modName = (key: string) => catalog.data?.mods.find((m) => m.key === key)?.entry.name ?? key
  const tabName = (tab: DiscoverTab) => (tab.kind === 'browse' ? t('discoverTabs.browse') : modName(tab.key))
  const menuTab = menu?.tabId ? session.tabs.find((tab) => tab.id === menu.tabId) : undefined

  const focusTab = (id: string) => {
    tabs.current.get(id)?.focus({ preventScroll: true })
  }

  // Restore the scroll offset of the panel that becomes active.
  useLayoutEffect(() => {
    const panel = panels.current.get(session.active)
    const saved = scrollTop.current.get(session.active)
    if (panel && saved !== undefined) panel.scrollTop = saved
  }, [session.active])

  useLayoutEffect(() => {
    if (visible) tabs.current.get(session.active)?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }, [session.active, visible])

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

  useLayoutEffect(() => {
    const element = menuRef.current
    if (!menu || !element) return
    const position = () => {
      const margin = 8
      element.style.left = `${Math.max(margin, Math.min(menu.x, window.innerWidth - element.offsetWidth - margin))}px`
      element.style.top = `${Math.max(margin, Math.min(menu.y, window.innerHeight - element.offsetHeight - margin))}px`
    }
    position()
    window.addEventListener('resize', position)
    return () => window.removeEventListener('resize', position)
  }, [menu])

  useEffect(() => {
    const element = menuRef.current
    if (!menu || !element) return
    const items = enabledMenuItems(element)
    if (items[0]) items[0].focus()
    else element.focus()
    const onPointerDown = (event: PointerEvent) => {
      if (!element.contains(event.target as Node)) {
        focusAfterMenu.current = null
        setMenu(null)
      }
    }
    const onFocusOut = (event: FocusEvent) => {
      const next = event.relatedTarget as Node | null
      if (next && !element.contains(next)) {
        focusAfterMenu.current = null
        setMenu(null)
      }
    }
    document.addEventListener('pointerdown', onPointerDown)
    element.addEventListener('focusout', onFocusOut)
    return () => {
      document.removeEventListener('pointerdown', onPointerDown)
      element.removeEventListener('focusout', onFocusOut)
    }
  }, [menu])

  useEffect(() => {
    if (menu || focusAfterMenu.current === null) return
    const id = focusAfterMenu.current
    focusAfterMenu.current = null
    const target = tabs.current.get(id) ?? tabs.current.get(session.active)
    target?.focus({ preventScroll: true })
  }, [menu, session.active, session.tabs])

  const dismissMenu = (focusId: string | null = menu?.returnFocusId ?? null) => {
    focusAfterMenu.current = focusId
    setMenu(null)
  }

  const showTabMenu = (event: MouseEvent<HTMLDivElement>, tabId: string) => {
    event.preventDefault()
    event.stopPropagation()
    setMenu({ x: event.clientX, y: event.clientY, tabId, returnFocusId: tabId })
  }

  const showStripMenu = (event: MouseEvent<HTMLDivElement>) => {
    event.preventDefault()
    setMenu({ x: event.clientX, y: event.clientY, tabId: null, returnFocusId: session.active })
  }

  const onTabKeyDown = (e: KeyboardEvent<HTMLButtonElement>, tab: DiscoverTab) => {
    if (e.key === 'ContextMenu' || (e.key === 'F10' && e.shiftKey)) {
      e.preventDefault()
      const rect = e.currentTarget.getBoundingClientRect()
      setMenu({ x: rect.left, y: rect.bottom, tabId: tab.id, returnFocusId: tab.id })
      return
    }
    const delta = e.key === 'ArrowRight' ? 1 : e.key === 'ArrowLeft' ? -1 : e.key === 'Home' ? 'first' : e.key === 'End' ? 'last' : null
    if (delta === null) return
    e.preventDefault()
    const next = stepTab(session, tab.id, delta)
    onActivate(next)
    focusTab(next)
  }

  const onMenuKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key === 'Escape') {
      event.preventDefault()
      dismissMenu()
      return
    }
    if (event.key === 'Tab') {
      event.preventDefault()
      dismissMenu()
      return
    }
    const items = menuRef.current ? enabledMenuItems(menuRef.current) : []
    const current = items.findIndex((item) => item === document.activeElement)
    if (event.key === 'Enter') {
      if (current !== -1) {
        event.preventDefault()
        items[current].click()
      }
      return
    }
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp' && event.key !== 'Home' && event.key !== 'End') return
    event.preventDefault()
    if (items.length === 0) return
    let next = 0
    if (event.key === 'ArrowUp') next = current <= 0 ? items.length - 1 : current - 1
    if (event.key === 'ArrowDown') next = current === -1 || current === items.length - 1 ? 0 : current + 1
    if (event.key === 'End') next = items.length - 1
    items[next].focus()
  }

  const closeMenuTab = () => {
    if (!menuTab || menuTab.kind !== 'mod') return
    const index = session.tabs.findIndex((tab) => tab.id === menuTab.id)
    const focusId = menuTab.id === session.active
      ? (session.tabs[index + 1] ?? session.tabs[index - 1])?.id ?? BROWSE_TAB_ID
      : session.active
    dismissMenu(focusId)
    onClose(menuTab.id)
  }

  const reopenMenuTab = (key: string) => {
    dismissMenu(modTabId(key))
    onReopen(key)
  }

  return (
    <div ref={rootRef} className="discover-workspace" hidden={!visible}>
      <div className="discover-tabs" role="tablist" aria-label={t('discoverTabs.tabs')} aria-orientation="horizontal" onContextMenu={showStripMenu}>
        {session.tabs.map((tab) => (
          <div key={tab.id} role="presentation" className={`discover-tab-item ${session.active === tab.id ? 'on' : ''}`} onContextMenu={(event) => showTabMenu(event, tab.id)}>
            <button
              type="button"
              ref={(el) => {
                if (el) tabs.current.set(tab.id, el)
                else tabs.current.delete(tab.id)
              }}
              className="discover-tab"
              role="tab"
              id={`discover-tab-${tab.id}`}
              aria-selected={session.active === tab.id}
              aria-controls={`discover-panel-${tab.id}`}
              aria-haspopup="menu"
              aria-expanded={menu?.tabId === tab.id}
              tabIndex={session.active === tab.id ? 0 : -1}
              title={tabName(tab)}
              onClick={() => onActivate(tab.id)}
              onKeyDown={(e) => onTabKeyDown(e, tab)}
            >
              {tab.kind === 'browse' && <Compass size={14} />}
              <span className="discover-tab-label">{tabName(tab)}</span>
            </button>
            {tab.kind === 'mod' && (
              <button
                type="button"
                className="discover-tab-close"
                aria-label={t('discoverTabs.close', { name: tabName(tab) })}
                title={t('discoverTabs.close', { name: tabName(tab) })}
                onClick={() => onClose(tab.id)}
              >
                <X size={14} />
              </button>
            )}
          </div>
        ))}
      </div>
      {menu &&
        createPortal(
          <div
            ref={menuRef}
          id={menuId}
          className="menu discover-tab-menu"
          role="menu"
          aria-label={t('discoverTabs.tabs')}
          tabIndex={-1}
          style={{ left: menu.x, top: menu.y }}
          onContextMenu={(event) => event.preventDefault()}
          onKeyDown={onMenuKeyDown}
        >
          <button type="button" role="menuitem" disabled={menuTab?.kind !== 'mod'} onClick={closeMenuTab}>
            <X size={16} />
            <span>{t('discoverTabs.closeTab')}</span>
          </button>
          <div className="discover-tab-menu-separator" role="separator" />
          <div className="discover-tab-menu-heading" role="none">
            <RotateCcw size={14} />
            {t('discoverTabs.reopen')}
          </div>
          <div role="group" aria-label={t('discoverTabs.reopen')}>
            {session.closed.length === 0 ? (
              <button type="button" role="menuitem" disabled>
                <span>{t('discoverTabs.noClosed')}</span>
              </button>
            ) : (
              session.closed.map((key) => (
                <button key={key} type="button" role="menuitem" title={modName(key)} onClick={() => reopenMenuTab(key)}>
                  <span>{modName(key)}</span>
                </button>
              ))
            )}
          </div>
        </div>,
        document.body,
      )}
      <div className="discover-panels">
        {session.tabs.map((tab) => (
          <div
            key={tab.id}
            className="discover-panel"
            role="tabpanel"
            id={`discover-panel-${tab.id}`}
            aria-labelledby={`discover-tab-${tab.id}`}
            hidden={session.active !== tab.id}
            data-discover-panel={tab.kind}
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
