/**
 * Discover workspace tabs: one permanent Browse tab plus mod tabs keyed by CatalogMod.key.
 * Pure, session-only state (no disk persistence, no router, no reordering).
 */
export const BROWSE_TAB_ID = 'browse'
export const CLOSED_TAB_HISTORY_LIMIT = 10

export type DiscoverTab =
  | { kind: 'browse'; id: typeof BROWSE_TAB_ID }
  | { kind: 'mod'; id: string; key: string }

export interface DiscoverSession {
  /** Always starts with the Browse tab at index 0, which can never be closed. */
  tabs: DiscoverTab[]
  active: string
  /** Recently closed mod keys, most recent first. Session-only and capped. */
  closed: string[]
}

export function modTabId(key: string): string {
  return `mod:${key}`
}

export const initialDiscoverSession: DiscoverSession = {
  tabs: [{ kind: 'browse', id: BROWSE_TAB_ID }],
  active: BROWSE_TAB_ID,
  closed: [],
}

function hasTab(session: DiscoverSession, id: string): boolean {
  return session.tabs.some((t) => t.id === id)
}

/** Open a mod in its tab; if that mod already has a tab, just activate it. */
export function openModTab(session: DiscoverSession, key: string): DiscoverSession {
  if (!key) return session
  const id = modTabId(key)
  if (hasTab(session, id)) return session.active === id ? session : { ...session, active: id }
  return {
    tabs: [...session.tabs, { kind: 'mod', id, key }],
    active: id,
    closed: session.closed.filter((closedKey) => closedKey !== key),
  }
}

/** Activate an existing tab; unknown ids are ignored. */
export function activateTab(session: DiscoverSession, id: string): DiscoverSession {
  if (!hasTab(session, id) || session.active === id) return session
  return { ...session, active: id }
}

export function activateBrowse(session: DiscoverSession): DiscoverSession {
  return activateTab(session, BROWSE_TAB_ID)
}

/** Reopen a specific entry from closed-tab history and activate it. */
export function reopenClosedTab(session: DiscoverSession, key: string): DiscoverSession {
  if (!session.closed.includes(key) || hasTab(session, modTabId(key))) return session
  return openModTab(session, key)
}

/**
 * Close a mod tab. Closing the active tab selects the nearest remaining tab
 * (the next one to the right, else the one to the left), falling back to Browse.
 * The Browse tab cannot be closed and unknown ids are ignored.
 */
export function closeTab(session: DiscoverSession, id: string): DiscoverSession {
  if (id === BROWSE_TAB_ID) return session
  const index = session.tabs.findIndex((t) => t.id === id)
  if (index === -1) return session
  const tab = session.tabs[index]
  if (tab.kind !== 'mod') return session
  const tabs = session.tabs.filter((t) => t.id !== id)
  const active = session.active === id ? (tabs[Math.min(index, tabs.length - 1)] ?? tabs[0])?.id ?? BROWSE_TAB_ID : session.active
  return {
    tabs,
    active,
    closed: [tab.key, ...session.closed.filter((key) => key !== tab.key)].slice(0, CLOSED_TAB_HISTORY_LIMIT),
  }
}

/** Move keyboard focus across tabs in list order (wraps around). */
export function stepTab(session: DiscoverSession, fromId: string, delta: number | 'first' | 'last'): string {
  const count = session.tabs.length
  if (count === 0) return BROWSE_TAB_ID
  if (delta === 'first') return session.tabs[0].id
  if (delta === 'last') return session.tabs[count - 1].id
  const current = session.tabs.findIndex((t) => t.id === fromId)
  if (current === -1) return session.tabs[0].id
  const next = ((current + delta) % count + count) % count
  return session.tabs[next].id
}
