import test from 'node:test'
import assert from 'node:assert/strict'
import { takeovers } from '../src/takeover.ts'

const mod = (key, install, available = true) => ({ key, entry: { versions: [{ install, available }] } })
const keys = (m) => Object.fromEntries([...m].map(([p, x]) => [p, x.key]))

test('a file placed by hand is matched to the mod that puts it there', () => {
  const mods = [
    mod('bikestash', [{ from: 'BikeStash.asi', to: '{mods}/' }]),
    mod('pets', [{ from: 'x/vise.mod.json', to: '{exe}/packages/pets/' }]),
    mod('renamed', [{ from: 'build/a.asi', to: '{exe}/plugins/speedo.asi' }]),
  ]
  assert.deepEqual(
    keys(takeovers(['{mods}/bikestash.ASI', '{exe}/packages/pets/vise.mod.json', '{exe}/plugins/speedo.asi', '{mods}/mine.asi'], mods)),
    { '{mods}/bikestash.ASI': 'bikestash', '{exe}/packages/pets/vise.mod.json': 'pets', '{exe}/plugins/speedo.asi': 'renamed' },
  )
})

test('no guess for shared files, patterns and mods that are gone', () => {
  const mods = [
    mod('a', [{ from: 'ViceHook.dll', to: '{mods}/' }]),
    mod('b', [{ from: 'lib/ViceHook.dll', to: '{mods}/' }]),
    mod('c', [{ from: 'mods/*.asi', to: '{mods}/' }]),
    mod('gone', [{ from: 'old.asi', to: '{mods}/' }], false),
  ]
  assert.equal(takeovers(['{mods}/ViceHook.dll', '{mods}/any.asi', '{mods}/old.asi'], mods).size, 0)
})

test('versions of the same mod count once', () => {
  const m = mod('a', [{ from: 'a.asi', to: '{mods}/' }])
  m.entry.versions.push({ install: [{ from: 'v2/a.asi', to: '{mods}/' }] })
  assert.equal(takeovers(['{mods}/a.asi'], [m]).get('{mods}/a.asi')?.key, 'a')
})
