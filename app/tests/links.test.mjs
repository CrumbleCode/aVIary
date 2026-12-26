import test from 'node:test'
import assert from 'node:assert/strict'
import { issuesPage } from '../src/links.ts'

test('a repository has an issues page', () => {
  assert.equal(issuesPage('https://github.com/Vausito/eatme'), 'https://github.com/Vausito/eatme/issues')
  assert.equal(issuesPage('https://github.com/a/b.git'), 'https://github.com/a/b/issues')
  assert.equal(issuesPage('https://git.gtahub.st/WorldSmith/WorldSmithTrainerVI/'), 'https://git.gtahub.st/WorldSmith/WorldSmithTrainerVI/issues')
})

test('other pages have none', () => {
  for (const url of ['https://fastermp.app', 'https://libertycity.net/files/gta-6/1.html', 'https://github.com/someone', 'https://github.com/a/b/tree/main', 'http://github.com/a/b', 'https://github.com.evil.com/a/b', ''])
    assert.equal(issuesPage(url), null)
})
