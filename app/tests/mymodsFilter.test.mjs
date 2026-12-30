import test from 'node:test'
import assert from 'node:assert/strict'
import { normalizeQuery, filterInstalled, filterAdded, filterForeign } from '../src/mymodsFilter.ts'

const mod = (key, name, extra = {}) => ({ key, name, source: 'official', version: '1.0.0', kind: 'mod', ...extra })
const installed = [
  mod('vise', 'VISE', { kind: 'framework', version: '2.1.0' }),
  mod('boost', 'Boost', { source: 'github:me/boost', off_for: 'vise' }),
  mod('radio', 'Radio Mix', { host: { key: 'vise', helper: 'vicehook' } }),
]
// The words the screen adds for a row: catalog author and summary, a source's name, other mods' display names.
const shown = (m) => (m.key === 'radio' ? ['Mia', 'More songs on the radio', 'Community list', 'Victory Engine'] : [])
const keys = (rows) => rows.map((r) => r.key ?? r.id ?? r.path)

test('the query is trimmed and lower-cased', () => {
  assert.equal(normalizeQuery('  ViSe \n'), 'vise')
  assert.equal(normalizeQuery('   '), '')
})

test('an empty or blank query keeps every row, in the same order', () => {
  assert.deepEqual(keys(filterInstalled(installed, '', shown)), ['vise', 'boost', 'radio'])
  assert.deepEqual(keys(filterInstalled(installed, '   ', shown)), ['vise', 'boost', 'radio'])
})

test('a raw query is cleaned up inside the filters', () => {
  assert.deepEqual(keys(filterInstalled(installed, '  BOOST ', shown)), ['boost'])
  assert.deepEqual(keys(filterAdded([{ id: 'Neon' }], ' NEON ')), ['Neon'])
  assert.deepEqual(keys(filterForeign([{ path: 'A.ASI', name: 'a' }], ' a.asi')), ['A.ASI'])
})

test('installed mods match name, key, version, kind, source and host, whatever the case', () => {
  const f = (q) => keys(filterInstalled(installed, q, shown))
  assert.deepEqual(f('2.1'), ['vise'])
  assert.deepEqual(f('framework'), ['vise'])
  assert.deepEqual(f('github:me'), ['boost'])
  assert.deepEqual(f('vicehook'), ['radio'])
  assert.deepEqual(f('vise'), ['vise', 'boost', 'radio'])
})

test('installed mods also match the extra words the row shows', () => {
  const f = (q) => keys(filterInstalled(installed, q, shown))
  assert.deepEqual(f('mia'), ['radio'])
  assert.deepEqual(f('songs'), ['radio'])
  assert.deepEqual(f('community'), ['radio'])
  assert.deepEqual(f('victory engine'), ['radio'])
})

test('added mods match id, name, author, source and the extra words', () => {
  const added = [
    { id: 'local-a', mod: { entry: { name: 'Neon Cars', author: 'Zed' } } },
    { id: 'https://github.com/x/y', source: { id: 'gh1', name: 'Taxi', detail: 'github.com/x/y' } },
  ]
  const shownAdded = (a) => (a.id === 'local-a' ? ['3.4.5', 'My list', 'From a file'] : [])
  const f = (q) => keys(filterAdded(added, q, shownAdded))
  assert.deepEqual(f('neon'), ['local-a'])
  assert.deepEqual(f('ZED'), ['local-a'])
  assert.deepEqual(f('3.4'), ['local-a'])
  assert.deepEqual(f('my list'), ['local-a'])
  assert.deepEqual(f('from a file'), ['local-a'])
  assert.deepEqual(f('taxi'), ['https://github.com/x/y'])
  assert.deepEqual(f('github.com/x'), ['https://github.com/x/y'])
})

test('placed files match path, name and the mod that replaces them', () => {
  const foreign = [
    { path: '{mods}/cool.asi', name: 'cool.asi' },
    { path: '{exe}/ViceHook.dll', name: 'ViceHook.dll', off_for: 'VISE' },
  ]
  const f = (q) => keys(filterForeign(foreign, q))
  assert.deepEqual(f('.ASI'), ['{mods}/cool.asi'])
  assert.deepEqual(f('{exe}'), ['{exe}/ViceHook.dll'])
  assert.deepEqual(f('vise'), ['{exe}/ViceHook.dll'])
})

test('missing, null and empty fields never match and never throw', () => {
  const sparse = [mod('a', 'A', { version: '', source: '' }), mod('b', 'B', { off_for: undefined, host: undefined })]
  const holes = () => [undefined, null, '']
  assert.deepEqual(keys(filterInstalled(sparse, 'b', holes)), ['b'])
  assert.deepEqual(keys(filterInstalled(sparse, 'zzz', holes)), [])
  assert.deepEqual(keys(filterAdded([{ id: 'x' }, { id: 'y', mod: { entry: { name: 'Y' } }, source: undefined }], 'y', () => [null, undefined])), ['y'])
  assert.deepEqual(keys(filterForeign([{ path: 'p', name: '', off_for: undefined }], 'p')), ['p'])
})

test('nothing matches a word no row has', () => {
  assert.deepEqual(filterInstalled(installed, 'zzz', shown), [])
  assert.deepEqual(filterAdded([{ id: 'a' }], 'zzz'), [])
  assert.deepEqual(filterForeign([{ path: 'p', name: 'n' }], 'zzz'), [])
})
