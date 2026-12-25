import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  BROWSE_TAB_ID,
  CLOSED_TAB_HISTORY_LIMIT,
  activateBrowse,
  activateTab,
  closeTab,
  initialDiscoverSession,
  modTabId,
  openModTab,
  reopenClosedTab,
  stepTab,
} from '../src/discoverTabs.ts'

const keys = (session) => session.tabs.map((t) => t.id)
const modKeys = (session) => session.tabs.flatMap((t) => (t.kind === 'mod' ? [t.key] : []))

test('starts with one permanent Browse tab', () => {
  assert.deepEqual(keys(initialDiscoverSession), [BROWSE_TAB_ID])
  assert.equal(initialDiscoverSession.active, BROWSE_TAB_ID)
  assert.equal(initialDiscoverSession.tabs[0].kind, 'browse')
})

test('opening a mod adds a tab and activates it', () => {
  const s = openModTab(initialDiscoverSession, 'gameplay/foo')
  assert.deepEqual(modKeys(s), ['gameplay/foo'])
  assert.equal(s.active, modTabId('gameplay/foo'))
  assert.equal(s.tabs.length, 2)
  assert.equal(initialDiscoverSession.tabs.length, 1, 'input is not mutated')
})

test('opening an already open mod activates it without duplicating', () => {
  let s = openModTab(initialDiscoverSession, 'a')
  s = openModTab(s, 'b')
  s = openModTab(s, 'a')
  assert.deepEqual(modKeys(s), ['a', 'b'])
  assert.equal(s.tabs.length, 3)
  assert.equal(s.active, modTabId('a'))
})

test('activateTab selects an existing tab and ignores unknown ids', () => {
  let s = openModTab(openModTab(initialDiscoverSession, 'a'), 'b')
  const back = activateTab(s, modTabId('a'))
  assert.equal(back.active, modTabId('a'))
  const browse = activateBrowse(back)
  assert.equal(browse.active, BROWSE_TAB_ID)
  const unknown = activateTab(back, modTabId('nope'))
  assert.equal(unknown.active, back.active)
  assert.equal(unknown, back, 'unknown activation returns the same state')
})

test('closing an inactive tab keeps the active one', () => {
  let s = openModTab(openModTab(initialDiscoverSession, 'a'), 'b')
  s = closeTab(s, modTabId('a'))
  assert.deepEqual(modKeys(s), ['b'])
  assert.equal(s.active, modTabId('b'))
})

test('closing the active tab selects the next tab to the right', () => {
  let s = openModTab(openModTab(openModTab(initialDiscoverSession, 'a'), 'b'), 'c')
  s = activateTab(s, modTabId('b'))
  s = closeTab(s, modTabId('b'))
  assert.deepEqual(modKeys(s), ['a', 'c'])
  assert.equal(s.active, modTabId('c'))
})

test('closing the active last tab falls back to the left neighbor, then Browse', () => {
  let s = openModTab(openModTab(initialDiscoverSession, 'a'), 'b')
  s = closeTab(s, modTabId('b'))
  assert.equal(s.active, modTabId('a'))
  s = closeTab(s, modTabId('a'))
  assert.equal(s.active, BROWSE_TAB_ID)
  assert.deepEqual(keys(s), [BROWSE_TAB_ID])
})

test('the Browse tab cannot be closed and unknown ids are ignored', () => {
  const s0 = openModTab(initialDiscoverSession, 'a')
  assert.equal(closeTab(s0, BROWSE_TAB_ID), s0)
  assert.equal(closeTab(s0, modTabId('missing')), s0)
})

test('repeated open/close cycles stay consistent and immutable', () => {
  let s = initialDiscoverSession
  const snapshots = []
  for (let i = 0; i < 5; i++) {
    s = openModTab(s, `mod-${i}`)
    snapshots.push(s)
    if (i % 2 === 0) s = closeTab(s, modTabId(`mod-${i}`))
  }
  // Every snapshot is a distinct object; older ones kept their lists.
  assert.equal(new Set(snapshots).size, snapshots.length)
  assert.deepEqual(modKeys(snapshots[0]), ['mod-0'])
  assert.deepEqual(modKeys(s), ['mod-1', 'mod-3'])
  assert.equal(s.active, modTabId('mod-3'))
  // Closing the same tab twice is a no-op the second time.
  const once = closeTab(s, modTabId('mod-3'))
  assert.equal(closeTab(once, modTabId('mod-3')), once)
})

test('keyboard stepping wraps around and supports Home/End', () => {
  let s = openModTab(openModTab(initialDiscoverSession, 'a'), 'b')
  const ids = keys(s)
  assert.equal(stepTab(s, ids[0], 1), ids[1])
  assert.equal(stepTab(s, ids[0], -1), ids[ids.length - 1])
  assert.equal(stepTab(s, ids[ids.length - 1], 1), ids[0])
  assert.equal(stepTab(s, ids[1], 'first'), ids[0])
  assert.equal(stepTab(s, ids[0], 'last'), ids[ids.length - 1])
  s = activateTab(s, ids[0])
  assert.equal(s.active, BROWSE_TAB_ID)
})

test('starts with empty session-only closed-tab history', () => {
  assert.deepEqual(initialDiscoverSession.closed, [])
})

test('closing pushes mod tabs most-recent first, including inactive tabs', () => {
  let s = openModTab(openModTab(initialDiscoverSession, 'a'), 'b')
  s = closeTab(s, modTabId('a'))
  s = closeTab(s, modTabId('b'))
  assert.deepEqual(s.closed, ['b', 'a'])
  assert.equal(s.active, BROWSE_TAB_ID)
  assert.equal(closeTab(s, BROWSE_TAB_ID), s, 'Browse does not enter history')
})

test('closed-tab history is capped at ten entries', () => {
  let s = initialDiscoverSession
  for (let i = 0; i < CLOSED_TAB_HISTORY_LIMIT + 2; i += 1) s = openModTab(s, `mod-${i}`)
  for (let i = 0; i < CLOSED_TAB_HISTORY_LIMIT + 2; i += 1) s = closeTab(s, modTabId(`mod-${i}`))
  assert.equal(s.closed.length, CLOSED_TAB_HISTORY_LIMIT)
  assert.deepEqual(
    s.closed,
    Array.from({ length: CLOSED_TAB_HISTORY_LIMIT }, (_, i) => `mod-${CLOSED_TAB_HISTORY_LIMIT + 1 - i}`),
  )
})

test('reopening a specific closed tab activates it and removes only that entry', () => {
  let original = openModTab(openModTab(openModTab(initialDiscoverSession, 'a'), 'b'), 'c')
  original = closeTab(closeTab(original, modTabId('c')), modTabId('b'))
  assert.deepEqual(original.closed, ['b', 'c'])
  const s = reopenClosedTab(original, 'c')
  assert.equal(s.active, modTabId('c'))
  assert.deepEqual(s.closed, ['b'])
  assert.deepEqual(original.closed, ['b', 'c'], 'input is not mutated')
  assert.equal(reopenClosedTab(s, 'missing'), s, 'unknown entries are ignored')
})

test('opening a mod again deduplicates its closed history entry', () => {
  let s = closeTab(openModTab(initialDiscoverSession, 'a'), modTabId('a'))
  s = openModTab(s, 'a')
  assert.deepEqual(s.closed, [], 'normal open removes the stale entry')
  s = closeTab(s, modTabId('a'))
  s = reopenClosedTab(s, 'a')
  s = closeTab(s, modTabId('a'))
  assert.deepEqual(s.closed, ['a'], 'close/reopen cycles never accumulate duplicates')
})
