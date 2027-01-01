import assert from 'node:assert/strict'
import test from 'node:test'
import { messageField, patterns, plain, spark } from './patterns.ts'

const of = (...texts: string[]) => patterns(texts.map(text => ({ text, at: null }))).map(p => [p.count, p.text])

test('what changes in a word', () => {
  for (const [a, b] of [['worker-3', 'worker-*'], ['10.0.0.1:80', '*'], ['id=77', 'id=*'], ['2027-01-01T10:00:00.123Z', '*'], ['10:00:01,500', '*'], ['a8f-11-b2', '*'], ['failed', 'failed'], ['/cart?id=1&x=2', '/cart?id=*&x=*'], ['91%', '*%']]) assert.equal(plain(a!), b)
})

test('similar messages come together', () => {
  assert.deepEqual(of('request 1 took 5 ms', 'request 2 took 7 ms', 'started'), [[2, 'request * took * ms'], [1, 'started']])
  // names: from four different ones on
  const user = (n: string) => `user ${n} signed in`
  assert.deepEqual(of(user('ann'), user('ben'), user('cat'), user('dan'), user('ann')), [[5, 'user * signed in']])
  assert.deepEqual(of('door open', 'door shut', 'door stuck').length, 3)
  // never all into one
  assert.equal(of('a', 'b', 'c', 'd', 'e').length, 5)
  assert.deepEqual(of('2027-01-01 10:00:00 ERROR x\n at a', '2027-01-01 10:00:01 ERROR x\n at b'), [[2, '* ERROR x']])
  assert.deepEqual(of(`${'a '.repeat(50)}1`, `${'a '.repeat(50)}b`).length, 1)
})

test('many different ones do not take long', () => {
  const start = performance.now()
  const word = (n: number) => String.fromCharCode(97 + (n % 26), 97 + ((n * 7) % 26), 97 + ((n >> 3) % 26))
  const all = patterns(Array.from({ length: 10_000 }, (_, i) => ({ text: Array.from({ length: 40 }, (_, k) => word(i * 31 + k * k)).join(' '), at: i })))
  assert.ok(all.reduce((n, p) => n + p.count, 0) === 10_000)
  assert.ok(performance.now() - start < 5000)
})

test('fields and small charts', () => {
  const f = (name: string, type: string) => ({ name, type })
  assert.equal(messageField([f('level', 'keyword'), f('message', 'text')]), 'message')
  assert.equal(messageField([f('level', 'keyword'), f('note', 'text')]), 'note')
  assert.equal(messageField([f('n', 'long')]), '')
  assert.deepEqual(spark([0, 1, 9, 10], 0, 10, 2), [2, 1])
})
