import test from 'node:test'
import assert from 'node:assert/strict'
import { search, searchScore } from '../src/search.ts'

const mods = [
  { name: 'Auto Loot', summary: 'Picks up cash and items by itself' },
  { name: 'Traffic Plow', summary: 'Drive cars out of the way' },
  { name: 'Real Garages VI', summary: 'Park your cars' },
  { name: 'Pokémon Radio', summary: 'More songs' },
  { name: 'VISE', summary: 'Script loader' },
]
const find = (q) => [...search(mods, q, (m) => [m.name], (m) => [m.summary]).keys()].map((m) => m.name)

test('an empty query keeps everything', () => assert.equal(find('  ').length, mods.length))

test('spaces and signs do not matter in a name', () => {
  for (const q of ['autoloot', 'auto loot', 'Auto-Loot', 'AUTO_LOOT', 'autol']) assert.deepEqual(find(q), ['Auto Loot'], q)
})

test('words may come in any order and from different fields', () => {
  assert.deepEqual(find('garages real'), ['Real Garages VI'])
  assert.deepEqual(find('loot cash'), ['Auto Loot'])
})

test('accents do not matter', () => assert.deepEqual(find('pokemon'), ['Pokémon Radio']))

test('one typing mistake per word of the name', () => {
  assert.deepEqual(find('trafic'), ['Traffic Plow'])
  assert.deepEqual(find('garagse'), ['Real Garages VI'])
  assert.deepEqual(find('autolot'), ['Auto Loot'])
})

test('short or strange words do not fit everything', () => {
  assert.deepEqual(find('vize'), ['VISE'])
  assert.deepEqual(find('xyz'), [])
  assert.deepEqual(find('!!'), [])
  assert.deepEqual(find('bike'), [])
})

test('a closer fit scores higher', () => {
  assert.ok(searchScore('auto loot', ['Auto Loot']) > searchScore('autoloot', ['Auto Loot']))
  assert.ok(searchScore('autoloot', ['Auto Loot']) > searchScore('autolot', ['Auto Loot']))
})

test('a typing mistake only counts when nothing fits better', () => {
  const rows = ['VISE', 'Vice Patch', 'Vice Wars']
  const f = (q) => [...search(rows, q, (r) => [r]).keys()]
  assert.deepEqual(f('vise'), ['VISE'])
  assert.deepEqual(f('vice'), ['Vice Patch', 'Vice Wars'])
})
