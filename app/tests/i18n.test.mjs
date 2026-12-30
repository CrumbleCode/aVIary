import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'

const dir = new URL('../src/i18n/', import.meta.url)

function leaves(value, prefix = '', out = {}) {
  for (const [key, v] of Object.entries(value)) {
    const path = prefix ? `${prefix}.${key}` : key
    if (v && typeof v === 'object') leaves(v, path, out)
    else out[path] = v
  }
  return out
}

const placeholders = (text) => (typeof text === 'string' ? [...text.matchAll(/\{\{[^}]+\}\}/g)].map((m) => m[0]).sort() : [])

const en = leaves(JSON.parse(readFileSync(new URL('en.json', dir), 'utf8')))

test('every language file uses English keys and placeholders', () => {
  const files = readdirSync(dir).filter((f) => f.endsWith('.json') && f !== 'en.json')
  assert.ok(files.length > 1, 'expected translation files')
  for (const file of files) {
    const strings = leaves(JSON.parse(readFileSync(new URL(file, dir), 'utf8')))
    for (const key of Object.keys(strings)) assert.ok(key in en, `${file}: unknown key ${key}`)
    for (const [key, text] of Object.entries(strings)) {
      if (!(key in en)) continue
      assert.ok(typeof text === 'string' && text.trim() !== '', `${file}: empty ${key}`)
      assert.deepEqual(placeholders(text), placeholders(en[key]), `${file}: placeholders in ${key}`)
    }
  }
})
