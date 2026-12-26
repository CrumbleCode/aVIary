import test from 'node:test'
import assert from 'node:assert/strict'
import { ago, initials, otherBuilds, score, tint } from '../src/community.ts'

test('a few votes are counted, many become a percentage', () => {
  assert.deepEqual(score({ yes: 0, no: 0 }), { kind: 'none' })
  assert.deepEqual(score({ yes: 3, no: 1 }), { kind: 'few', yes: 3, all: 4 })
  assert.deepEqual(score({ yes: 30, no: 10 }), { kind: 'percent', percent: 75, all: 40 })
  assert.equal(score({ yes: 999, no: 1 }).percent, 99)
  assert.equal(score({ yes: 1, no: 999 }).percent, 1)
  assert.equal(score({ yes: 50, no: 0 }).percent, 100)
})

test('other builds, most votes first', () => {
  const v = { vodka: { yes: 9, no: 0 }, tequila: { yes: 1, no: 0 }, jaxe: { yes: 2, no: 1 }, darner: { yes: 0, no: 0 } }
  assert.deepEqual(otherBuilds(v, 'vodka').map(([b]) => b), ['jaxe', 'tequila'])
})

test('when a comment was written', () => {
  const now = Date.parse('2026-12-26T12:00:00Z')
  assert.equal(ago(now - 5 * 60_000, now, 'en'), '5 minutes ago')
  assert.equal(ago(now - 2 * 3_600_000, now, 'nl'), '2 uur geleden')
  assert.equal(ago(now - 25 * 3_600_000, now, 'nl'), 'gisteren')
  assert.equal(ago(now + 60_000, now, 'en'), 'now')
  assert.match(ago(now - 90 * 86_400_000, now, 'en'), /2026/)
})

test('a round picture from a name', () => {
  assert.equal(initials('CrumbleCode'), 'C')
  assert.equal(initials('Neon Kat'), 'NK')
  assert.equal(initials('xX_troll'), 'XT')
  assert.equal(initials('🔥'), '🔥')
  assert.equal(tint('Neon Kat'), tint('Neon Kat'))
})
