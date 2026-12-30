import test from 'node:test'
import assert from 'node:assert/strict'
import {
  dependentsOf,
  foreignToggleKey,
  optimisticForeign,
  optimisticToggle,
  rollbackToggle,
  toggleKeys,
} from '../src/flow/toggles.ts'

const mod = (key, extra = {}) => ({
  key,
  id: key,
  name: key,
  source: 'official',
  version: '1.0.0',
  enabled: true,
  kind: 'mod',
  files: [],
  requires: [],
  installed_at: '2026-01-01',
  how_to_use: {},
  ...extra,
})

const foreign = (path, extra = {}) => ({
  path,
  name: path.split('/').pop(),
  enabled: true,
  size: 1,
  ...extra,
})

const installed = (mods, files = []) => ({
  state: { mods: Object.fromEntries(mods.map((m) => [m.key, m])), safe_mode: null },
  foreign: files,
  repair: { recovery: null, problems: [], roots_missing: false },
  build_id: 'b',
  build_name: 'build',
  mods_dir: '/mods',
  can_play: true,
})

const byKey = (stateI, key) => stateI.state.mods[key]

test('enabling a mod switches on the helpers it needs that are off', () => {
  const prev = installed([mod('a', { enabled: false, requires: ['helper'] }), mod('helper', { enabled: false })])
  const { next } = optimisticToggle(prev, 'a', true, false)
  assert.equal(byKey(next, 'a').enabled, true)
  assert.equal(byKey(next, 'helper').enabled, true)
  // A helper an enabled mod brings its own copy of is not auto-enabled.
  const copy = installed([
    mod('a', { enabled: false, requires: ['helper'] }),
    mod('helper', { enabled: false }),
    mod('provider', { provides: [{ key: 'helper', version: '2' }] }),
  ])
  const r = optimisticToggle(copy, 'a', true, false)
  assert.equal(byKey(r.next, 'helper').enabled, false)
})

test('a mod that ran on a host needs the host itself when the helper is not installed', () => {
  const prev = installed([
    mod('host', { enabled: false }),
    mod('child', { enabled: false, host: { key: 'host', helper: 'vh' } }),
  ])
  const r = optimisticToggle(prev, 'child', true, false)
  assert.equal(byKey(r.next, 'host').enabled, true)
})

test('disabling a mod cascades to dependents that cannot go back to a helper', () => {
  const prev = installed([
    mod('base'),
    mod('dep', { requires: ['base'] }),
    mod('hosted', { host: { key: 'base', helper: 'vh' } }),
    mod('orphan', { host: { key: 'base', helper: 'ghost' } }),
    mod('vh'),
  ])
  const deps = dependentsOf(prev.state.mods, 'base', true)
  assert.deepEqual(deps.map((m) => m.key).sort(), ['dep', 'orphan'])
  const { next } = optimisticToggle(prev, 'base', false, true)
  assert.equal(byKey(next, 'base').enabled, false)
  assert.equal(byKey(next, 'dep').enabled, false)
  assert.equal(byKey(next, 'orphan').enabled, false)
  // On the provider's copy with its own helper installed: it stays on and goes back to the helper.
  assert.equal(byKey(next, 'hosted').enabled, true)
  assert.equal(byKey(next, 'hosted').host, undefined)
})

test('extension disabled with its mod gets off_with and comes back on when the mod is on', () => {
  const off = installed([
    mod('parent', { enabled: false, extensions: ['ext'] }),
    mod('ext', { enabled: false, off_with: 'parent' }),
  ])
  // An extension that needs its parent follows it off and gets off_with.
  const prev = installed([mod('parent', { extensions: ['ext'] }), mod('ext', { requires: ['parent'] })])
  const down = optimisticToggle(prev, 'parent', false, true)
  assert.equal(byKey(down.next, 'ext').enabled, false)
  assert.equal(byKey(down.next, 'ext').off_with, 'parent')
  // Switching the parent back on clears the mark and brings the extension back.
  const up = optimisticToggle(off, 'parent', true, false)
  assert.equal(byKey(up.next, 'parent').enabled, true)
  assert.equal(byKey(up.next, 'ext').enabled, true)
  assert.equal(byKey(up.next, 'ext').off_with, undefined)
})

test('off_for is set on a provided helper switched off and cleared when it comes back', () => {
  const prev = installed([
    mod('provider', { enabled: false, provides: [{ key: 'helper', version: '2', files: ['{mods}/ViceHook.dll'] }] }),
    mod('helper'),
  ])
  const on = optimisticToggle(prev, 'provider', true, false)
  assert.equal(byKey(on.next, 'helper').enabled, false)
  assert.equal(byKey(on.next, 'helper').off_for, 'provider')
  // Off with the copy still there: the helper stays off. A helper an enabled mod needs comes back
  // once the copy goes.
  const back = optimisticToggle(on.next, 'provider', false, false)
  assert.equal(byKey(back.next, 'helper').enabled, false)
  assert.equal(byKey(back.next, 'helper').off_for, 'provider')
  const needed = installed([
    mod('provider', { enabled: true, provides: [{ key: 'helper', version: '2' }] }),
    mod('helper', { enabled: false, off_for: 'provider' }),
    mod('user'),
  ])
  needed.state.mods.user.requires = ['helper']
  const sv = optimisticToggle(needed, 'provider', false, false)
  assert.equal(byKey(sv.next, 'helper').enabled, true)
  assert.equal(byKey(sv.next, 'helper').off_for, undefined)
})

test('a provided copy turns off a hand-placed helper file, but not one an installed mod owns', () => {
  const prev = installed(
    [mod('provider', { enabled: false, provides: [{ key: 'helper', version: '2', files: ['{mods}/ViceHook.dll'] }] })],
    [foreign('{mods}/ViceHook.dll'), foreign('{mods}/other.asi')],
  )
  const on = optimisticToggle(prev, 'provider', true, false)
  const vh = on.next.foreign.find((f) => f.path === '{mods}/ViceHook.dll')
  assert.equal(vh.enabled, false)
  assert.equal(vh.off_for, 'provider')
  assert.equal(on.next.foreign.find((f) => f.path === '{mods}/other.asi').enabled, true)
  const back = optimisticToggle(on.next, 'provider', false, false)
  assert.equal(back.next.foreign.find((f) => f.path === '{mods}/ViceHook.dll').enabled, true)
  assert.equal(back.next.foreign.find((f) => f.path === '{mods}/ViceHook.dll').off_for, undefined)
  const owned = installed(
    [mod('provider', { enabled: false, provides: [{ key: 'helper', version: '2', files: ['{mods}/ViceHook.dll'] }] }), mod('owner', { files: [{ path: '{mods}/ViceHook.dll', sha256: 'x', size: 1 }] })],
    [foreign('{mods}/ViceHook.dll')],
  )
  assert.equal(optimisticToggle(owned, 'provider', true, false).next.foreign[0].enabled, true)
})

test('fields other than the toggle are kept untouched', () => {
  const prev = installed([mod('a', { enabled: true, requires: ['b'], provides: [{ key: 'c', version: '1' }] }), mod('b', { enabled: false, off_for: 'x', off_with: 'y' })])
  const { next, change } = optimisticToggle(prev, 'a', false, true)
  assert.deepEqual(next.state.safe_mode, prev.state.safe_mode)
  assert.deepEqual(next.foreign, prev.foreign)
  assert.equal(byKey(next, 'a').requires[0], 'b')
  assert.equal(byKey(next, 'a').provides[0].key, 'c')
  // b is not a dependent of a; its fields stay as they were.
  assert.equal(byKey(next, 'b').enabled, false)
  assert.equal(byKey(next, 'b').off_for, 'x')
  assert.ok(change.mods.length > 0)
})

test('switching a mod off clears off_for, on it and on its cascaded dependents', () => {
  const prev = installed([
    mod('base', { off_for: 'other' }),
    mod('dep', { requires: ['base'], off_for: 'x' }),
  ])
  const { next, change } = optimisticToggle(prev, 'base', false, true)
  assert.equal(byKey(next, 'base').off_for, undefined)
  assert.equal(byKey(next, 'dep').off_for, undefined)
  assert.ok(change.mods.some((c) => c.key === 'base' && c.field === 'off_for' && c.before === 'other' && c.after === undefined))
  const rolled = rollbackToggle(next, change)
  assert.equal(byKey(rolled, 'base').off_for, 'other')
  assert.equal(byKey(rolled, 'dep').off_for, 'x')
  assert.equal(byKey(rolled, 'base').enabled, true)
})

test('rollback puts back only fields that still hold the optimistic value', () => {
  const prev = installed(
    [mod('provider', { enabled: false, provides: [{ key: 'helper', version: '2', files: ['{mods}/ViceHook.dll'] }] }), mod('helper')],
    [foreign('{mods}/ViceHook.dll')],
  )
  const { next, change } = optimisticToggle(prev, 'provider', true, false)
  // The toggle wrote enabled=false and off_for=provider on the helper and enabled=false on the file.
  // Another action must not be undone: flip the helper's off_for in the meantime.
  const cur = {
    ...next,
    state: {
      ...next.state,
      mods: { ...next.state.mods, helper: { ...next.state.mods.helper, off_for: 'someone-else' } },
    },
  }
  const rolled = rollbackToggle(cur, change)
  assert.equal(byKey(rolled, 'provider').enabled, false)
  // helper's enabled was restored, but off_for (now someone-else) was left alone.
  assert.equal(byKey(rolled, 'helper').enabled, true)
  assert.equal(byKey(rolled, 'helper').off_for, 'someone-else')
  assert.equal(rolled.foreign.find((f) => f.path === '{mods}/ViceHook.dll').enabled, true)
})

test('foreign toggle key scheme and toggle keys', () => {
  assert.equal(foreignToggleKey('{mods}/a.dll'), 'file:{mods}/a.dll')
  const prev = installed([mod('provider', { enabled: false, provides: [{ key: 'helper', version: '2', files: ['{mods}/ViceHook.dll'] }] }), mod('helper')], [foreign('{mods}/ViceHook.dll')])
  const { change } = optimisticToggle(prev, 'provider', true, false)
  const keys = toggleKeys(change)
  assert.ok(keys.includes('provider'))
  assert.ok(keys.includes('helper'))
  assert.ok(keys.includes('file:{mods}/ViceHook.dll'))
})

test('a hand-placed file toggle switches it and clears its off_for mark', () => {
  const prev = installed([], [foreign('{mods}/a.dll', { enabled: false, off_for: 'x' })])
  const on = optimisticForeign(prev, '{mods}/a.dll', true)
  assert.equal(on.next.foreign[0].enabled, true)
  assert.equal(on.next.foreign[0].off_for, undefined)
  const off = optimisticForeign(on.next, '{mods}/a.dll', false)
  assert.equal(off.next.foreign[0].enabled, false)
  const rb = rollbackToggle(off.next, off.change)
  assert.equal(rb.foreign[0].enabled, true)
})
