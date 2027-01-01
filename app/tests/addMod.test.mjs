import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { addedMods, isRepoLink, placeKey, repoLink, submitLink } from '../src/addMod.ts'

test('a GitHub page is told apart from a mod list', () => {
  assert.ok(isRepoLink('https://github.com/a/b'))
  assert.ok(isRepoLink('github.com/a/b/releases/tag/v1'))
  assert.ok(!isRepoLink('https://github.com/a'))
  assert.ok(!isRepoLink('https://raw.githubusercontent.com/a/b/main/index.json'))
  assert.ok(!isRepoLink('https://github.com/a/b/raw/main/index.json'))
  assert.equal(repoLink(' github.com/a/b.git?tab=readme '), 'https://github.com/a/b')
  assert.equal(repoLink('https://github.com/a/b/releases/tag/v1'), 'https://github.com/a/b')
})

test('added mods are listed until they are installed, with what is wrong', () => {
  const mod = (source_id, id) => ({ key: `${source_id}/${id}`, source_id, entry: { id } })
  const catalog = {
    mods: [mod('gh-a-b', 'b'), mod('gh-c-d', 'd'), mod('local', 'x'), mod('local', 'y'), { key: 'vise', source_id: 'official', entry: { id: 'vise' } }],
    problems: [{ source_id: 'gh-e-f', kind: 'not_found' }],
  }
  const sources = ['gh-a-b', 'gh-c-d', 'gh-e-f'].map((id) => ({ id, kind: 'github' })).concat({ id: 'list-1', kind: 'registry' })
  const out = addedMods(catalog, sources, ['gh-a-b/b', 'local/x'])
  assert.deepEqual(out.map((a) => a.id), ['gh-c-d', 'gh-e-f', 'local/y'])
  assert.equal(out[1].problem, 'not_found')
  assert.equal(out[1].mod, undefined)
})

test('every folder has a name in English and Dutch, and both languages have the same texts', () => {
  const [en, nl] = ['en', 'nl'].map((l) => JSON.parse(readFileSync(new URL(`../src/i18n/${l}.json`, import.meta.url), 'utf8')).addmod)
  for (const dir of ['{exe}/plugins', '{exe}/scripts', '{mods}', '{exe}', '{exe}/packages'])
    for (const l of [en, nl]) assert.ok(l.place[placeKey(dir).split('.')[2]])
  assert.deepEqual(Object.keys(en).sort(), Object.keys(nl).sort())
})

test('the submission form opens with the mod filled in', () => {
  const url = new URL(submitLink('github.com/a/some-mod'))
  assert.equal(url.pathname, '/CrumbleCode/aVIary-registry/issues/new')
  assert.equal(url.searchParams.get('template'), 'submit-mod.yml')
  assert.equal(url.searchParams.get('repo'), 'https://github.com/a/some-mod')
  assert.equal(url.searchParams.get('title'), 'Submit: some-mod')
})
