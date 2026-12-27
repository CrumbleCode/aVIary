import test from 'node:test'
import assert from 'node:assert/strict'
import { replacements } from '../src/replaced.ts'

const mod = (key, replaces, source_id = 'official') => ({ key, source_id, entry: { replaces } })
const keys = (m) => Object.fromEntries([...m].map(([k, x]) => [k, x.key]))

test('an installed mod is matched to the one that took its place', () => {
  const mods = [mod('homes', ['homes-2', 'homes-3']), mod('shops'), mod('src/new', ['old'], 'src')]
  assert.deepEqual(keys(replacements(['inside', 'homes-2', 'homes-3', 'src/old'], [], mods)), { 'homes-2': 'homes', 'homes-3': 'homes', 'src/old': 'src/new' })
})

test('not when it is kept on purpose, not installed or from another list', () => {
  const mods = [mod('homes', ['homes-2', 'homes-3']), mod('src/evil', ['vise'], 'src')]
  assert.equal(replacements(['homes-2', 'vise'], ['homes-2'], mods).size, 0)
})
