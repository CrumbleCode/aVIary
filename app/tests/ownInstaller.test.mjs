import test from 'node:test'
import assert from 'node:assert/strict'
import { ownInstallersFor } from '../src/ownInstaller.ts'

const mods = (...list) => Object.fromEntries(list.map(([key, requires, installer]) => [key, { key, requires, installer }]))
const keys = (l) => l.map((m) => m.key)

test('removing a helper also runs the installers of the mods that need it', () => {
  const m = mods(['vise', []], ['outfits', ['vise'], {}], ['pack', ['outfits'], {}], ['radio', [], {}], ['cars', ['vise']])
  assert.deepEqual(keys(ownInstallersFor('vise', m)), ['pack', 'outfits'])
  assert.deepEqual(keys(ownInstallersFor('outfits', m)), ['pack', 'outfits'])
  assert.deepEqual(keys(ownInstallersFor('radio', m)), ['radio'])
  assert.deepEqual(keys(ownInstallersFor('cars', m)), [])
})

test('mods that need each other do not loop', () => {
  assert.deepEqual(keys(ownInstallersFor('a', mods(['a', ['b'], {}], ['b', ['a'], {}]))), ['b', 'a'])
})
