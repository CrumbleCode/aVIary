import test from 'node:test'
import assert from 'node:assert/strict'

import {
  MAX_BODY_CHARS,
  MAX_REPORT_NOTE_CHARS,
  cursorForLast,
  encodeSegment,
  githubTopicKey,
  normalizeBody,
  normalizeTopic,
  officialTopicKey,
  registryTopicKey,
  topicKeyFor,
  validateEmail,
  validatePassword,
  validateReport,
  validateUsername,
} from '../src/comments.ts'

// Shared vectors with crates/core/src/comments.rs::tests.
test('encodeSegment keeps unreserved bytes and percent-encodes UTF-8', () => {
  assert.equal(encodeSegment('Kerosenes_Mod-1.2~'), 'Kerosenes_Mod-1.2~')
  assert.equal(encodeSegment('a/b c'), 'a%2Fb%20c')
  assert.equal(encodeSegment('café'), 'caf%C3%A9')
  assert.equal(encodeSegment('100%'), '100%25')
})

test('topic key helpers produce versioned source-qualified keys', () => {
  assert.equal(officialTopicKey('larpcity-night'), 'v1/official/larpcity-night')
  assert.equal(registryTopicKey('list-1234abcd', 'my mod/v2'), 'v1/registry/list-1234abcd/my%20mod%2Fv2')
  assert.equal(githubTopicKey('CrumbleCode', 'aVIary'), 'v1/github/CrumbleCode/aVIary')
  assert.equal(topicKeyFor({ kind: 'official', entryId: 'x' }), 'v1/official/x')
  assert.equal(
    topicKeyFor({ kind: 'registry', source: 's', entryId: 'm' }),
    'v1/registry/s/m',
  )
  assert.equal(topicKeyFor({ kind: 'github', owner: 'o', repo: 'r' }), 'v1/github/o/r')
})

test('topic helpers reject empty, oversized or control-character segments', () => {
  assert.throws(() => officialTopicKey('a\nb'))
  assert.throws(() => registryTopicKey('', 'm'))
  assert.throws(() => githubTopicKey('owner', 're\npo'))
  assert.throws(() => githubTopicKey('x'.repeat(201), 'repo'))
})

test('normalizeTopic validates topic shapes', () => {
  assert.equal(normalizeTopic(' v1/official/a '), 'v1/official/a')
  assert.throws(() => normalizeTopic('v1/official/'))
  assert.throws(() => normalizeTopic('v1/official/a/b'))
  assert.throws(() => normalizeTopic('v2/official/a'))
  assert.equal(normalizeTopic('v1/registry/source/mod'), 'v1/registry/source/mod')
  assert.equal(normalizeTopic('v1/github/owner/repo'), 'v1/github/owner/repo')
  assert.throws(() => normalizeTopic('v1/github/owner'))
  assert.throws(() => normalizeTopic('v1/registry/source/mod/extra'))
  assert.throws(() => normalizeTopic('v1/official/a b'))
  assert.throws(() => normalizeTopic(''))
})

test('normalizeBody trims, normalizes newlines and enforces limits', () => {
  assert.equal(normalizeBody('  hi\r\nthere  '), 'hi\nthere')
  assert.equal(normalizeBody('a\tb'), 'a\tb')
  assert.throws(() => normalizeBody('   '))
  assert.throws(() => normalizeBody('bad\u0007bell'))
  assert.equal(normalizeBody('x'.repeat(MAX_BODY_CHARS)), 'x'.repeat(MAX_BODY_CHARS))
  assert.throws(() => normalizeBody('x'.repeat(MAX_BODY_CHARS + 1)))
})

test('account field validation matches the Rust rules', () => {
  assert.equal(validateEmail(' a@b.co '), 'a@b.co')
  assert.throws(() => validateEmail('nope'))
  assert.throws(() => validateEmail('@b.co'))
  assert.throws(() => validateEmail('a@b'))
  assert.equal(validateUsername(' a_b1 '), 'a_b1')
  assert.throws(() => validateUsername('ab'))
  assert.throws(() => validateUsername('has space'))
  assert.throws(() => validateUsername('café'))
  assert.throws(() => validatePassword('short'))
  validatePassword('longenough')
  assert.throws(() => validatePassword('x'.repeat(73)))
})

test('validateReport checks reason and note', () => {
  assert.deepEqual(validateReport('spam', '  hi \r\n'), { reason: 'spam', note: 'hi' })
  assert.deepEqual(validateReport('other', undefined), { reason: 'other', note: '' })
  assert.throws(() => validateReport('rude', undefined))
  assert.throws(() => validateReport('spam', 'x'.repeat(MAX_REPORT_NOTE_CHARS + 1)))
})

test('cursorForLast returns the last comment or null', () => {
  assert.equal(cursorForLast([]), null)
  assert.deepEqual(cursorForLast([{ created_at: 'a', id: '1' }, { created_at: 'b', id: '2' }]), {
    created_at: 'b',
    id: '2',
  })
})
