import test from 'node:test'
import assert from 'node:assert/strict'
import { filterServers, isFull } from '../src/servers.ts'

const server = (name, extra = {}) => ({ name, about: '', tags: [], players: 0, places: 64, ...extra })
const rows = [server('Vice Nights', { tags: ['racing', 'freeroam'], players: 40 }), server('Harbour RP', { about: 'Serious roleplay', tags: ['rp'] })]
const names = (list) => list.map((s) => s.name)

test('an empty query keeps every server in its order', () => {
  assert.deepEqual(names(filterServers(rows, ' ')), ['Vice Nights', 'Harbour RP'])
})

test('a server is found by its name, its tags and what it says', () => {
  assert.deepEqual(names(filterServers(rows, 'VICE')), ['Vice Nights'])
  assert.deepEqual(names(filterServers(rows, 'racing')), ['Vice Nights'])
  assert.deepEqual(names(filterServers(rows, 'serious')), ['Harbour RP'])
  assert.deepEqual(names(filterServers(rows, 'zzz')), [])
})

test('full means every place is taken, and only when the places are known', () => {
  assert.equal(isFull(server('a', { players: 64 })), true)
  assert.equal(isFull(server('a', { players: 63 })), false)
  assert.equal(isFull(server('a', { players: 5, places: 0 })), false)
})
