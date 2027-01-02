import assert from 'node:assert/strict'
import test from 'node:test'
import { forget, save, saved, useFile } from './saved.ts'

test('what is changed quickly, one after the other, is all changed', async () => {
  const own = globalThis.fetch
  let kept: { name: string }[] = []
  let fail = false
  // (the first takes the longest)
  let wait = 30
  globalThis.fetch = (async (_: unknown, init: RequestInit) => {
    const all = JSON.parse(String(init.body))
    await new Promise(r => setTimeout(r, (wait -= 10)))
    if (fail) { fail = false; return new Response('{"error":"no"}', { status: 500 }) }
    kept = Array.isArray(all) ? all : Object.values(all).find(Array.isArray) as typeof kept
    return new Response('{}', { headers: { 'content-type': 'application/json' } })
  }) as typeof fetch
  try {
    await useFile(['a', 'b', 'c'].map(name => ({ name, view: '#' })))
    await Promise.all([forget('a'), forget('b')])
    assert.deepEqual([kept.map(s => s.name), saved().map(s => s.name)], [['c'], ['c']])
    // one that fails takes nothing with it
    wait = 30
    fail = true
    const [lost, good] = await Promise.allSettled([save({ name: 'x', view: '#' }), save({ name: 'd', view: '#' })])
    assert.deepEqual([lost.status, good.status, saved().map(s => s.name)], ['rejected', 'fulfilled', ['c', 'd']])
  } finally { globalThis.fetch = own }
})
