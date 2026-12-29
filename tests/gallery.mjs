import test from 'node:test'
import assert from 'node:assert/strict'
import { inventory, search, notice, safe } from '../desktop/library.mjs'

const model = { id: 'a', name: 'Cedar', content_id: 'A', total_bytes: 8 }
const group = {
  at_risk: true,
  content_id: 'A',
  current_models: [{ model_id: 'a', status: 'recent', last_full: '2026-12-27T12:00:00Z' }],
}
test('full checks, same-volume copies and remembered drives never dismiss backup risk', () => {
  for (const extra of [{}, { same_volume_history: ['B'] }, { remembered_vaults: ['B'] }]) {
    const rows = inventory({ models: [model], groups: [{ ...group, ...extra }] })
    assert.equal(rows[0].last_full, group.current_models[0].last_full)
    assert.equal(notice(rows).action, 'backup')
  }
})
test('group copies, preserve identities, handle control text and search 500 models', () => {
  const models = Array.from({ length: 500 }, (_, i) => ({
    ...model,
    id: String(i),
    content_id: String(i),
  }))
  const rows = inventory({ models: [...models, { ...model, content_id: '0' }], groups: [] })
  assert.equal(rows.length, 500)
  assert.equal(search(rows, '99', 'name').length, 1)
  assert.equal(search(rows, '', 'name').length, 500)
  assert.equal(search(rows, 'nothing', 'size').length, 0)
  assert.equal(notice([]), undefined)
  assert.ok(!safe('a\u202eb').includes('\u202e'))
})
test('search selects the requested copy, even with a different primary', () => {
  const rows = inventory({ models: [model, { ...model, id: 'b', name: 'Other' }], groups: [group] })
  assert.equal(search(rows, 'b', 'needs')[0].id, 'b')
  assert.equal(search(rows, 'other', 'needs')[0].id, 'b')
  assert.equal(rows[0].id, 'a')
  assert.equal(notice([{ ...rows[0], status: 'changed' }]).action, 'inspect')
})
