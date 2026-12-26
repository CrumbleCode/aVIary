// What a comment may look like. Fixed rules, applied before anything is stored.

export const MIN_CHARS = 2
export const MAX_CHARS = 1000

export type Refusal = 'empty' | 'long' | 'link' | 'shouting'

/** Takes out what is invisible or could turn text around, and keeps at most one empty line. */
export function clean(raw: string): string {
  return raw
    .normalize('NFC')
    .replace(/\r\n?/g, '\n')
    .replace(/[\u0000-\u0009\u000b-\u001f\u007f-\u009f\u00ad\u061c\u200b\u200e\u200f\u2028-\u202e\u2060-\u2069\ufeff]/g, ' ')
    .replace(/[\u0300-\u036f\u0489]{3,}/g, '')
    .replace(/[ ]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .replace(/ {3,}/g, '  ')
    .trim()
}

// Real site endings only, so "vise.log", "BikeStash.ini" and "0.9.5" are not taken for a link.
const LINK =
  /(?:[a-z][a-z0-9+.-]{1,20}:\/\/|\bwww\.|\b(?:[a-z0-9-]+\.)+(?:com|net|org|gg|io|app|ru|xyz|top|site|online|shop|store|info|biz|link|click|live|me|cc|tv|to|ly|be|nl|de|fr|eu|uk|cn|su|pw|tk|dev|gift|fun|pro|club|vip|lol)\b(?!\.))/i

/** A cleaned comment, or why it is refused. */
export function refuse(text: string): Refusal | null {
  const n = [...text].length
  if (n < MIN_CHARS || !/[\p{L}\p{N}]/u.test(text)) return 'empty'
  if (n > MAX_CHARS) return 'long'
  if (LINK.test(text)) return 'link'
  const letters = text.match(/\p{L}/gu) ?? []
  const upper = text.match(/\p{Lu}/gu) ?? []
  if ((letters.length > 30 && upper.length > letters.length * 0.8) || /(.)\1{14,}/su.test(text)) return 'shouting'
  return null
}

/** The name to show. */
export function displayName(raw: unknown): string {
  const s = clean(String(raw ?? '')).replace(/\s+/g, ' ')
  return [...s].slice(0, 32).join('') || 'Player'
}

export const isModId = (s: unknown): s is string => typeof s === 'string' && /^[a-z0-9][a-z0-9._-]{0,63}$/.test(s)
export const isBuildId = isModId
export const isVersion = (s: unknown): s is string => typeof s === 'string' && /^[\w.+ -]{1,40}$/.test(s)
