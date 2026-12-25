import test from 'node:test'
import assert from 'node:assert/strict'

import {
  canEditComment,
  canReportComment,
  commentErrorKey,
  draftState,
  parseGithubSlug,
  topicForMod,
  topicSourceForMod,
} from '../src/comments.ts'

test('parseGithubSlug reads urls, details and owner/repo names', () => {
  assert.deepEqual(parseGithubSlug('github.com/CrumbleCode/aVIary'), {
    owner: 'CrumbleCode',
    repo: 'aVIary',
  })
  assert.deepEqual(parseGithubSlug('https://github.com/Owner/Repo.git'), {
    owner: 'Owner',
    repo: 'Repo',
  })
  assert.deepEqual(parseGithubSlug('Owner/Repo/'), { owner: 'Owner', repo: 'Repo' })
  assert.equal(parseGithubSlug('Owner'), null)
  assert.equal(parseGithubSlug('a/b/c'), null)
  assert.equal(parseGithubSlug('bad owner/repo'), null)
  assert.equal(parseGithubSlug('../repo'), null)
})

test('topicSourceForMod derives source-qualified identities for every mod source', () => {
  const official = { source_id: 'official', source_name: 'aVIary', entry: { id: 'larpcity-night' } }
  assert.deepEqual(topicSourceForMod(official), { kind: 'official', entryId: 'larpcity-night' })
  // A sources list cannot change the official identity.
  assert.deepEqual(
    topicSourceForMod(official, [{ id: 'official', kind: 'github', detail: 'github.com/a/b' }]),
    { kind: 'official', entryId: 'larpcity-night' },
  )

  const registry = { source_id: 'list-1234abcd', source_name: 'My list', entry: { id: 'my mod' } }
  assert.deepEqual(topicSourceForMod(registry), {
    kind: 'registry',
    source: 'list-1234abcd',
    entryId: 'my mod',
  })
  assert.deepEqual(
    topicSourceForMod(registry, [
      { id: 'list-1234abcd', kind: 'registry', detail: 'https://example.test/list.json' },
    ]),
    { kind: 'registry', source: 'list-1234abcd', entryId: 'my mod' },
  )
  assert.deepEqual(
    topicSourceForMod(registry, [
      { id: 'list-1234abcd', kind: 'registry_signed', detail: 'https://example.test/list.json' },
    ]),
    { kind: 'registry', source: 'list-1234abcd', entryId: 'my mod' },
  )

  const github = {
    source_id: 'gh-crumblecode-aviary',
    source_name: 'CrumbleCode/aVIary',
    entry: { id: 'gh-crumblecode-aviary' },
  }
  assert.deepEqual(topicSourceForMod(github), {
    kind: 'github',
    owner: 'CrumbleCode',
    repo: 'aVIary',
  })
  assert.deepEqual(
    topicSourceForMod(
      { ...github, source_name: 'Renamed' },
      [{ id: github.source_id, kind: 'github', detail: 'github.com/Owner/Repo' }],
    ),
    { kind: 'github', owner: 'Owner', repo: 'Repo' },
  )
})

test('topicForMod produces encoded topic keys and null for bad identities', () => {
  assert.equal(
    topicForMod({ source_id: 'official', source_name: 'aVIary', entry: { id: 'larpcity-night' } }),
    'v1/official/larpcity-night',
  )
  assert.equal(
    topicForMod({ source_id: 'list-9', source_name: 'List', entry: { id: 'my mod/v2' } }),
    'v1/registry/list-9/my%20mod%2Fv2',
  )
  assert.equal(
    topicForMod({ source_id: 'gh-x-y', source_name: 'Owner/Repo', entry: { id: 'gh-x-y' } }),
    'v1/github/Owner/Repo',
  )
  assert.equal(
    topicForMod({ source_id: 'official', source_name: 'aVIary', entry: { id: '' } }),
    null,
  )
})

test('draftState counts unicode code points and flags empty/over', () => {
  assert.deepEqual(draftState(''), { length: 0, remaining: 2000, empty: true, over: false })
  assert.deepEqual(draftState('  hi  '), { length: 6, remaining: 1994, empty: false, over: false })
  const emoji = draftState('😀')
  assert.deepEqual(emoji, { length: 1, remaining: 1999, empty: false, over: false })
  const full = draftState('x'.repeat(2000))
  assert.equal(full.over, false)
  const tooLong = draftState('x'.repeat(2001))
  assert.equal(tooLong.over, true)
  assert.equal(tooLong.remaining, -1)
})

test('comment ownership helpers gate edit/delete and report controls', () => {
  const viewer = { signed_in: true, profile: { user_id: 'u1' } }
  assert.equal(canEditComment(viewer, { author_id: 'u1' }), true)
  assert.equal(canEditComment(viewer, { author_id: 'u2' }), false)
  assert.equal(canEditComment({ signed_in: false, profile: null }, { author_id: 'u1' }), false)
  assert.equal(canEditComment({ signed_in: true, profile: null }, { author_id: 'u1' }), false)
  assert.equal(canReportComment(viewer), true)
  assert.equal(canReportComment({ signed_in: true, profile: null }), false)
  assert.equal(canReportComment({ signed_in: false, profile: null }), false)
})

test('commentErrorKey maps known kinds and falls back to other', () => {
  assert.equal(commentErrorKey('comments_not_configured'), 'comments.errors.comments_not_configured')
  assert.equal(commentErrorKey('mfa_required'), 'comments.errors.mfa_required')
  assert.equal(commentErrorKey('rate_limited'), 'comments.errors.rate_limited')
  assert.equal(commentErrorKey('some_new_kind'), 'comments.errors.other')
})
