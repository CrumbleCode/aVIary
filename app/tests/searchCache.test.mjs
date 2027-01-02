import assert from 'node:assert/strict'
import { test } from 'node:test'
import { search } from '../src/search.ts'

test('typing letter by letter finds the same as typing it at once', () => {
  const rows = ['Auto-Loot', 'VISE', 'Vice Wars', 'Café Radio', 'Real Garages VI']
  const find = (q) => [...search(rows, q, (r) => [r])]
  const fresh = Object.fromEntries(['autoloot', 'vise', 'cafe', 'garages'].map((q) => [q, find(q)]))
  for (const q of Object.keys(fresh)) {
    for (let i = 1; i <= q.length; i++) find(q.slice(0, i))
    assert.deepEqual(find(q), fresh[q])
  }
  assert.deepEqual(fresh.cafe, [['Café Radio', 1]].map(([r]) => [r, fresh.cafe[0][1]]))
  assert.equal(fresh.autoloot[0][0], 'Auto-Loot')
})
