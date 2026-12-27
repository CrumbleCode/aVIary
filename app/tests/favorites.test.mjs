import test from 'node:test'
import assert from 'node:assert/strict'
import { answered, clicked, favoritesOf, mergeCounts, newestFirst } from '../src/favorites.ts'

test('your own favourite always counts, and only once', () => {
  assert.equal(favoritesOf('a', undefined, true), 1)
  assert.equal(favoritesOf('a', undefined, false), 0)
  assert.equal(favoritesOf('a', { counts: { a: 7 }, at: 1 }, true), 7)
})

test('a click shows at once and the answer takes its place', () => {
  const list = { counts: { a: 7 }, at: 100 }
  const on = clicked(list, 'a', true)
  assert.equal(favoritesOf('a', on, true), 8)
  assert.equal(favoritesOf('a', clicked(on, 'a', false), false), 7)
  assert.equal(favoritesOf('b', clicked(undefined, 'b', true), true), 1)
  assert.equal(favoritesOf('b', clicked(clicked(undefined, 'b', true), 'b', false), false), 0)
  const told = answered(on, { a: { count: 9, at: 200 } })
  assert.equal(favoritesOf('a', told, true), 9)
  // An older list does not undo the click, a newer one replaces it.
  assert.equal(favoritesOf('a', mergeCounts(told, { counts: { a: 7 }, at: 150 }), true), 9)
  assert.equal(favoritesOf('a', mergeCounts(told, { counts: { a: 12 }, at: 300 }), true), 12)
  assert.equal(favoritesOf('a', mergeCounts(on, list), true), 8)
})

test('the newest favourite comes first', () => {
  assert.deepEqual(newestFirst({ a: { at: 1 }, b: { at: 3 }, c: { at: 3 } }), ['b', 'c', 'a'])
})
