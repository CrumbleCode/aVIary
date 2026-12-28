import test from 'node:test'
import assert from 'node:assert/strict'
import { bySort } from '../src/sort.ts'

const mod = (name, created, updated) => ({ name, created, updated })
const names = (list, sort) => [...list].sort((a, b) => bySort(a, b, sort) ?? 0).map((m) => m.name)

const sample = [mod('Vise', '2026-01-01', '2026-02-01'), mod('anachronic', '2026-06-01', '2026-01-01'), mod('Boost', '2026-02-01', '2026-06-01')]

test('the name order is alphabetical, whatever the dates', () => {
  assert.deepEqual(names(sample, 'name'), ['anachronic', 'Boost', 'Vise'])
})

test('the new and updated orders are by date, as before', () => {
  assert.deepEqual(names(sample, 'new'), ['anachronic', 'Boost', 'Vise'])
  assert.deepEqual(names(sample, 'updated'), ['Boost', 'Vise', 'anachronic'])
})

test('the popular order is left to the caller', () => {
  assert.equal(bySort(sample[0], sample[1], 'popular'), null)
})
