// Pure helpers for the comments system: topic keys, body/account validation and cursor math.
// Mirrors crates/core/src/comments.rs; keep the two in sync (shared test vectors live in
// app/tests/comments.test.mjs).
//
// Topic key convention, derived from CatalogMod.key semantics:
//   official -> v1/official/<entry-id>
//   registry -> v1/registry/<source>/<entry-id>
//   github   -> v1/github/<owner>/<repo>
// Each segment is percent-encoded per RFC 3986. Topics are version-independent and source-qualified.

export const TOPIC_VERSION = 'v1'
export const MAX_BODY_CHARS = 2000
export const MAX_REPORT_NOTE_CHARS = 1000
export const PAGE_DEFAULT = 30
export const PAGE_MAX = 100

export type ReportReason = 'spam' | 'abuse' | 'off_topic' | 'other'

export type ModTopicSource =
  | { kind: 'official'; entryId: string }
  | { kind: 'registry'; source: string; entryId: string }
  | { kind: 'github'; owner: string; repo: string }

const encoder = new TextEncoder()

/** Percent-encodes one topic segment: unreserved bytes stay, every other UTF-8 byte becomes %XX. */
export function encodeSegment(segment: string): string {
  let out = ''
  for (const b of encoder.encode(segment)) {
    const unreserved =
      (b >= 0x41 && b <= 0x5a) ||
      (b >= 0x61 && b <= 0x7a) ||
      (b >= 0x30 && b <= 0x39) ||
      b === 0x2d ||
      b === 0x2e ||
      b === 0x5f ||
      b === 0x7e
    out += unreserved ? String.fromCharCode(b) : '%' + b.toString(16).toUpperCase().padStart(2, '0')
  }
  return out
}

function topicSegment(segment: string, what: string): string {
  const trimmed = segment.trim()
  // Control characters (C0, DEL and C1) are rejected, matching the Rust helper.
  for (let i = 0; i < trimmed.length; i++) {
    const code = trimmed.charCodeAt(i)
    if (code < 0x20 || (code >= 0x7f && code <= 0x9f)) throw new Error(`${what} contains control characters`)
  }
  if (!trimmed || [...trimmed].length > 200) throw new Error(`${what} is missing or too long`)
  return encodeSegment(trimmed)
}

export function officialTopicKey(entryId: string): string {
  return `${TOPIC_VERSION}/official/${topicSegment(entryId, 'entry id')}`
}

export function registryTopicKey(source: string, entryId: string): string {
  const src = topicSegment(source, 'source id')
  const id = topicSegment(entryId, 'entry id')
  return `${TOPIC_VERSION}/registry/${src}/${id}`
}

export function githubTopicKey(owner: string, repo: string): string {
  const o = topicSegment(owner, 'GitHub owner')
  const r = topicSegment(repo, 'GitHub repo')
  return `${TOPIC_VERSION}/github/${o}/${r}`
}

export function topicKeyFor(source: ModTopicSource): string {
  switch (source.kind) {
    case 'official':
      return officialTopicKey(source.entryId)
    case 'registry':
      return registryTopicKey(source.source, source.entryId)
    case 'github':
      return githubTopicKey(source.owner, source.repo)
  }
}

function validTopicSegment(segment: string): boolean {
  return (
    segment.length > 0 &&
    segment.length <= 200 &&
    /^[A-Za-z0-9._~%-]+$/.test(segment)
  )
}

/** Validates a topic key produced by the helpers above; throws when it is not a v1 key. */
export function normalizeTopic(topic: string): string {
  const trimmed = topic.trim()
  if (!trimmed || trimmed.length > 512) throw new Error('invalid topic')
  const parts = trimmed.split('/')
  const official =
    parts.length === 3 &&
    parts[0] === TOPIC_VERSION &&
    parts[1] === 'official' &&
    validTopicSegment(parts[2])
  const qualified =
    parts.length === 4 &&
    parts[0] === TOPIC_VERSION &&
    (parts[1] === 'registry' || parts[1] === 'github') &&
    validTopicSegment(parts[2]) &&
    validTopicSegment(parts[3])
  if (!official && !qualified) throw new Error('invalid topic')
  return trimmed
}

/** Normalizes a plain-text comment body (1..2000 chars, trimmed, LF newlines). */
export function normalizeBody(raw: string): string {
  const trimmed = raw.replaceAll('\r\n', '\n').replaceAll('\r', '\n').trim()
  if (!trimmed) throw new Error('write something first')
  if ([...trimmed].length > MAX_BODY_CHARS) {
    throw new Error(`comments are limited to ${MAX_BODY_CHARS} characters`)
  }
  for (let i = 0; i < trimmed.length; i++) {
    const code = trimmed.charCodeAt(i)
    if ((code < 0x20 && code !== 0x0a && code !== 0x09) || (code >= 0x7f && code <= 0x9f)) {
      throw new Error('comments are plain text only')
    }
  }
  return trimmed
}

export function validateEmail(email: string): string {
  const trimmed = email.trim()
  const parts = trimmed.split('@')
  const ok =
    trimmed.length <= 254 &&
    !/\s/.test(trimmed) &&
    parts.length === 2 &&
    parts[0].length > 0 &&
    parts[1].includes('.') &&
    !parts[1].startsWith('.')
  if (!ok) throw new Error('enter a valid email address')
  return trimmed
}

export function validateUsername(username: string): string {
  const trimmed = username.trim()
  if (!/^[A-Za-z0-9_]{3,24}$/.test(trimmed)) {
    throw new Error('usernames are 3-24 letters, digits or underscores')
  }
  return trimmed
}

export function validatePassword(password: string): void {
  if ([...password].length < 8) throw new Error('passwords need at least 8 characters')
  if (encoder.encode(password).length > 72) throw new Error('passwords can be at most 72 bytes')
}

export function validateReport(
  reason: string,
  note?: string,
): { reason: ReportReason; note: string } {
  const r = reason.trim()
  if (r !== 'spam' && r !== 'abuse' && r !== 'off_topic' && r !== 'other') {
    throw new Error('pick a report reason')
  }
  const text = (note ?? '').trim().replaceAll('\r', '')
  if ([...text].length > MAX_REPORT_NOTE_CHARS) {
    throw new Error(`report notes are limited to ${MAX_REPORT_NOTE_CHARS} characters`)
  }
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i)
    if ((code < 0x20 && code !== 0x0a && code !== 0x09) || (code >= 0x7f && code <= 0x9f)) {
      throw new Error('report notes are plain text')
    }
  }
  return { reason: r, note: text }
}

export interface CursorLike {
  created_at: string
  id: string
}

/** The cursor for the next (older) page: the last comment on a full page. */
export function cursorForLast(comments: { created_at: string; id: string }[]): CursorLike | null {
  const last = comments[comments.length - 1]
  return last ? { created_at: last.created_at, id: last.id } : null
}
