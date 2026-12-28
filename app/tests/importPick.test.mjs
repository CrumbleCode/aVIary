import test from 'node:test'
import assert from 'node:assert/strict'
import { counts, listKeys, missingSources, setTicked, ticked } from '../src/importPick.ts'

const official = 'official'
const gh = { github: { repo: 'someone/cam' } }
const reg = { registry: { url: 'https://mods.example/index.json' } }
const item = (id, status, source = official, key = id) => ({ id, name: id, version: '1', key, status, source })

const items = [
  item('camera', 'installed'),
  item('open-all-interiors', 'install'),
  item('cam', 'needs_source', gh, null),
  item('gone', 'not_found', reg, null),
  item('radio', 'not_switchable', official),
]

test('everything is ticked until the player unticks it', () => {
  assert.equal(ticked(items, new Set()).length, 5)
  assert.deepEqual(
    ticked(items, new Set([1, 3])).map((i) => i.id),
    ['camera', 'cam', 'radio'],
  )
  // The set is not changed in place.
  const before = new Set([2])
  assert.deepEqual([...setTicked(before, 2, true)], [])
  assert.deepEqual([...setTicked(before, 1, false)].sort(), [1, 2])
  assert.deepEqual([...before], [2])
})

test('the counts follow what is ticked', () => {
  assert.deepEqual(counts(items), { install: 2, have: 1 })
  const onlyCamera = ticked(items, new Set([1, 2, 3, 4]))
  assert.deepEqual(counts(onlyCamera), { install: 0, have: 1 })
})

test('only the sources of ticked mods are added, each once', () => {
  const all = [official, gh, reg]
  // Only the ticked mod that needs a source brings its source along (the not-found one does not).
  assert.deepEqual(missingSources(items, all), [gh])
  // The mod from the GitHub repo is unticked: its source is not needed.
  assert.deepEqual(missingSources(ticked(items, new Set([2])), all), [])
  const regMod = [item('x', 'needs_source', reg, null)]
  assert.deepEqual(missingSources(regMod, all), [reg])
  // The same source twice is listed once.
  const twice = [item('a', 'needs_source', gh, null), item('b', 'needs_source', gh, null)]
  assert.deepEqual(missingSources(twice, [gh]), [gh])
})

test('the new list remembers the ticked mods that are here or will be installed', () => {
  assert.deepEqual(listKeys(items), ['camera', 'open-all-interiors'])
  assert.deepEqual(listKeys(ticked(items, new Set([1]))), ['camera'])
  // A mod that only needs a source has no key yet; the preview after adding it has one.
  assert.deepEqual(listKeys([item('cam', 'needs_source', gh, null)]), [])
})
