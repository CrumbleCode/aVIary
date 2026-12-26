import test from 'node:test'
import assert from 'node:assert/strict'
import { buildGuides, guideText } from '../src/guides.ts'

const mod = (key, name, extra = {}) => ({
  key,
  id: key,
  name,
  source: 'test',
  version: '1.0.0',
  enabled: true,
  kind: 'mod',
  files: [],
  requires: [],
  installed_at: '2026-01-01T00:00:00Z',
  how_to_use: {},
  ...extra,
})

test('includes both enabled and disabled installed mods', () => {
  const installed = {
    state: {
      mods: {
        a: mod('a', 'Alpha', { enabled: true }),
        b: mod('b', 'Beta', { enabled: false }),
      },
      safe_mode: null,
    },
    foreign: [{ path: 'manual.esp', sha256: 'x', size: 1 }],
  }
  const guides = buildGuides(installed, 'en')
  assert.equal(guides.length, 2)
  assert.deepEqual(
    guides.map((g) => [g.key, g.enabled]),
    [
      ['a', true],
      ['b', false],
    ],
  )
})

test('excludes manually placed foreign files', () => {
  const installed = {
    state: { mods: { a: mod('a', 'Alpha') }, safe_mode: null },
    foreign: [{ path: 'C:\\game\\mods\\someone-else.esp', sha256: 'deadbeef', size: 2048 }],
  }
  const guides = buildGuides(installed, 'en')
  assert.equal(guides.length, 1)
  assert.equal(guides[0].key, 'a')
  assert.ok(!guides.some((g) => g.name.includes('someone-else')))
})

test('sorts by name, then by key', () => {
  const installed = {
    state: {
      mods: {
        z: mod('z', 'zeta'),
        a: mod('a', 'Alpha'),
        b: mod('b', 'beta'),
        dup2: mod('dup2', 'Same'),
        dup1: mod('dup1', 'Same'),
      },
      safe_mode: null,
    },
  }
  const guides = buildGuides(installed, 'en')
  assert.deepEqual(
    guides.map((g) => g.key),
    ['a', 'b', 'dup1', 'dup2', 'z'],
  )
})

test('empty installed state yields an empty list', () => {
  const installed = { state: { mods: {}, safe_mode: null }, foreign: [] }
  assert.deepEqual(buildGuides(installed, 'en'), [])
  assert.deepEqual(buildGuides(installed, 'nl'), [])
})

test('missing or empty translations produce an empty text fallback', () => {
  assert.equal(guideText(undefined, 'en'), '')
  assert.equal(guideText({}, 'en'), '')
  assert.equal(guideText({ en: '', nl: '' }, 'en'), '')
  assert.equal(guideText({ en: '   ', nl: '\n' }, 'nl'), '')

  const installed = {
    state: {
      mods: {
        none: mod('none', 'No Guidance', { how_to_use: {} }),
        blank: mod('blank', 'Blank Guidance', { how_to_use: { en: '  ', nl: '' } }),
        mixed: mod('mixed', 'Mixed Guidance', { how_to_use: { en: 'Read me', nl: 'Lees mij' } }),
      },
      safe_mode: null,
    },
  }
  const guides = buildGuides(installed, 'nl')
  const byKey = Object.fromEntries(guides.map((g) => [g.key, g]))
  assert.equal(byKey.none.text, '')
  assert.equal(byKey.blank.text, '')
  assert.equal(byKey.mixed.text, 'Lees mij')
})

test('falls back to English then any supplied language, and uses installed version', () => {
  assert.equal(guideText({ en: 'English text' }, 'nl'), 'English text')
  assert.equal(guideText({ de: 'Deutsch' }, 'nl'), 'Deutsch')

  const installed = {
    state: {
      mods: {
        a: mod('a', 'Alpha', {
          version: '0.4.2',
          how_to_use: { en: 'Press F1 in game.' },
        }),
      },
      safe_mode: null,
    },
  }
  const [guide] = buildGuides(installed, 'nl')
  assert.equal(guide.version, '0.4.2')
  assert.equal(guide.text, 'Press F1 in game.')
})

test('mods that are on come first', () => {
  const installed = { state: { mods: { a: mod('a', 'Alpha', { enabled: false }), b: mod('b', 'Beta') }, safe_mode: null } }
  assert.deepEqual(
    buildGuides(installed, 'en').map((g) => g.key),
    ['b', 'a'],
  )
})

test('takes the keys from the mod list, and works without one', () => {
  const installed = { state: { mods: { 'official/a': mod('official/a', 'Alpha'), 'local/b': mod('local/b', 'Beta') }, safe_mode: null } }
  const catalog = [{ key: 'official/a', entry: { claims: { files: [], hotkeys: ['F8', 'Ctrl+F9'] } } }]
  assert.deepEqual(
    buildGuides(installed, 'en', catalog).map((g) => g.hotkeys),
    [['F8', 'Ctrl+F9'], []],
  )
  assert.deepEqual(buildGuides(installed, 'en')[0].hotkeys, [])
})
