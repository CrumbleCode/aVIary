import test from 'node:test'
import assert from 'node:assert/strict'
import { issuesPage, parseLink } from '../src/links.ts'

test('a repository has an issues page', () => {
  assert.equal(issuesPage('https://github.com/Vausito/eatme'), 'https://github.com/Vausito/eatme/issues')
  assert.equal(issuesPage('https://github.com/a/b.git'), 'https://github.com/a/b/issues')
  assert.equal(issuesPage('https://git.gtahub.st/WorldSmith/WorldSmithTrainerVI/'), 'https://git.gtahub.st/WorldSmith/WorldSmithTrainerVI/issues')
})

test('other pages have none', () => {
  for (const url of ['https://fastermp.app', 'https://libertycity.net/files/gta-6/1.html', 'https://github.com/someone', 'https://github.com/a/b/tree/main', 'http://github.com/a/b', 'https://github.com.evil.com/a/b', ''])
    assert.equal(issuesPage(url), null)
})

test('a sign-in link carries one code and nothing else', () => {
  const code = 'a'.repeat(43)
  assert.deepEqual(parseLink(`aviary://login/${code}`), { kind: 'login', code })
  for (const bad of ['aviary://login/', 'aviary://login/short', `aviary://login/${code}/x`, `aviary://login/${code}?a=b`]) assert.equal(parseLink(bad), null)
})

test('the texts for the service exist in both languages', async () => {
  const { readFileSync } = await import('node:fs')
  const [en, nl] = ['en', 'nl'].map((l) => JSON.parse(readFileSync(new URL(`../src/i18n/${l}.json`, import.meta.url), 'utf8')).community)
  assert.deepEqual(Object.keys(en).sort(), Object.keys(nl).sort())
  assert.deepEqual(Object.keys(en.no).sort(), Object.keys(nl.no).sort())
  const service = readFileSync(new URL('../../community/src/index.ts', import.meta.url), 'utf8')
  const kinds = [...service.matchAll(/new Refused\(\d+, '(\w+)'\)/g)].map((m) => m[1])
  for (const k of [...kinds, 'empty', 'long', 'link', 'shouting']) if (!['bad_request', 'provider_off'].includes(k)) assert.ok(en.no[k], k)
})
