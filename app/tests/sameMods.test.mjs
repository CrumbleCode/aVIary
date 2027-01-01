import test from 'node:test'
import assert from 'node:assert/strict'
import { changed, signature } from '../src/sameMods.ts'

const mod = (version, enabled = true) => ({ version, enabled })

test('the signature follows versions and switches, not the order or mods that are off', () => {
  const a = signature({ vise: mod('1'), camera: mod('2') })
  assert.equal(a, signature({ camera: mod('2'), vise: mod('1'), old: mod('3', false) }))
  assert.notEqual(a, signature({ vise: mod('1'), camera: mod('3') }))
  assert.notEqual(a, signature({ vise: mod('1'), camera: mod('2', false) }))
})

test('only a change in the same game counts, not choosing another one', () => {
  assert.equal(changed(null, { id: 'a', sig: 'x' }), false)
  assert.equal(changed({ id: 'a', sig: 'x' }, { id: 'a', sig: 'x' }), false)
  assert.equal(changed({ id: 'a', sig: 'x' }, { id: 'b', sig: 'y' }), false)
  assert.equal(changed({ id: 'a', sig: 'x' }, { id: 'a', sig: 'y' }), true)
})
