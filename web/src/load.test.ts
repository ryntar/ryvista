import assert from 'node:assert/strict'
import test from 'node:test'
import { readFileSync } from 'node:fs'
import { gzipSync } from 'node:zlib'
import { dateOf, namesOf, ready, records, shapeOf, textOf, typeOf, typesOf, type Doc, type Shape } from './load.ts'

async function* cut(text: string, size: number) { for (let i = 0; i < text.length; i += size) yield text.slice(i, i + size) }
/** The same whatever the pieces are the file comes in. */
async function read(text: string, shape: Shape = shapeOf(text)) {
  let all: unknown[] | undefined
  for (const size of [1, 2, 7, 1000]) {
    const got = []
    for await (const r of records(cut(text, size), shape)) got.push('doc' in r ? r.doc : r)
    if (all) assert.deepEqual(got, all, `in pieces of ${size}`)
    all = got
  }
  return all as Doc[]
}

test('tables', async () => {
  const text = '\uFEFFname;said;n\r\nann;"a;b ""c""\nd";1\r\nben;;2\r\n\r\n"";x;\r\n'
  assert.deepEqual(shapeOf(text), { kind: 'csv', separator: ';', head: true })
  assert.deepEqual(await read(text), [{ name: 'ann', said: 'a;b "c"\nd', n: '1' }, { name: 'ben', n: '2' }, { said: 'x' }])
  assert.deepEqual(shapeOf('1,2,3\n4,5,6\n'), { kind: 'csv', separator: ',', head: false })
  assert.deepEqual(await read('1,2\n3,4'), [{ column_1: '1', column_2: '2' }, { column_1: '3', column_2: '4' }])
  assert.deepEqual(await read('a,b\n1,2,3\n4,5\n', { kind: 'csv', separator: ',', head: true }), [{ bad: '1,2,3' }, { a: '4', b: '5' }])
  assert.deepEqual(namesOf(['a.b', 'a b', '', '_id']), ['a_b', 'a_b_2', 'column_3', 'id'])
})

test('JSON, in lines and as a list', async () => {
  const docs = [{ a: '}{"[', b: { c: [1, { d: '\\' }] } }, { a: 2n ** 60n }]
  const text = '{"a":"}{\\"[","b":{"c":[1,{"d":"\\\\"}]}}'
  const long = '{"a":1152921504606846976}'
  assert.equal(shapeOf(`${text}\n${long}\n`).kind, 'lines')
  assert.deepEqual(await read(`${text}\n\n${long}`), docs)
  assert.equal(shapeOf(`[ ${text},\n${long} ]`).kind, 'array')
  assert.deepEqual(await read(`[ ${text},\n${long} ]`), docs)
  assert.deepEqual(await read('{\n "a": 1\n}\n{\n "a": 2\n}'), [{ a: 1 }, { a: 2 }])
  assert.deepEqual(await read('{"a":1}\nnonsense\n{"a":2}'), [{ a: 1 }, { bad: 'nonsense' }, { a: 2 }])
  assert.equal('bad' in (await read('[{"a":1},{"a":')).at(-1)!, true)
})

test('lines of logs, as the program reads them', async () => {
  const cases = JSON.parse(readFileSync(new URL('./lines.json', import.meta.url), 'utf8')) as { text: string; docs: Doc[] }[]
  for (const c of cases) assert.deepEqual(await read(c.text, { kind: 'text' }), c.docs)
})

test('logs', async () => {
  const text = '2027-01-01T10:00:00.123456Z ERROR it broke\njava.lang.Oops: x\n\tat a.b(C.java:1)\n\n2027-01-01 10:00:01,5 +0600 [warning] slow\n'
  assert.equal(shapeOf(text).kind, 'text')
  assert.deepEqual(await read(text), [
    { '@timestamp': '2027-01-01T10:00:00.123456Z', level: 'error', message: '2027-01-01T10:00:00.123456Z ERROR it broke\njava.lang.Oops: x\n\tat a.b(C.java:1)' },
    { '@timestamp': '2027-01-01T04:00:01.500Z', level: 'warn', message: '2027-01-01 10:00:01,5 +0600 [warning] slow' }])
  const access = '1.2.3.4 - - [01/Jan/2027:12:00:00 +0600] "GET /a?b=1 HTTP/1.1" 200 512 "-" "curl/8"\n'
  assert.equal(shapeOf(access.repeat(3)).kind, 'text')
  assert.deepEqual((await read(access))[0], { '@timestamp': '2027-01-01T06:00:00.000Z', message: access.trim(), client_ip: '1.2.3.4', status: '200', method: 'GET', path: '/a?b=1', bytes: '512', user_agent: 'curl/8' })
  assert.deepEqual(await read('one\ntwo\n', { kind: 'text' }), [{ message: 'one' }, { message: 'two' }])
})

test('times', () => {
  assert.equal(dateOf('2027-01-01'), '2027-01-01T00:00:00.000Z')
  assert.equal(dateOf('2027-01-01T01:02:03.123456789+02:00'), '2026-12-31T23:02:03.123456789Z')
  assert.equal(dateOf('1798750000'), new Date(1798750000000).toISOString())
  assert.equal(dateOf('2027-01-01 10:00'), new Date(2027, 0, 1, 10).toISOString())
  for (const bad of ['2027-02-30', '2027-13-01', 'yesterday', '12', '1.2.3.4', '2027-01-01T25:00:00Z']) assert.equal(dateOf(bad), null, bad)
})

test('types', () => {
  const is = (name: string, ...values: unknown[]) => typeOf(name, values)
  assert.deepEqual([is('n', '1', '-2'), is('n', '1', '2.5'), is('n', 1, 2.5), is('zip', '01234', '99999'), is('b', 'true', 'false'), is('ip', '1.2.3.4', '::1'), is('v', '1.2.3.400')],
    ['long', 'double', 'double', 'keyword', 'boolean', 'ip', 'keyword'])
  assert.deepEqual([is('created_at', '1798750000'), is('phone', '1798750000'), is('day', '2027-01-01'), is('message', 'a'), is('x', 'a'.repeat(300)), is('x', null, ''), is('p', { lat: 1, lon: 2 }), is('o', { a: 1 })],
    ['date', 'long', 'date', 'text', 'text', null, 'geo_point', null])
  assert.deepEqual(typesOf([{ a: '1' }, { a: 'x', b: '2027-01-01' }]), [['a', 'keyword'], ['b', 'date']])
  assert.deepEqual(ready({ n: ' +5', d: '2027-01-01', left: 1, k: 'x' }, new Map([['n', 'long'], ['d', 'date'], ['left', '']])), { n: 5, d: '2027-01-01T00:00:00.000Z', k: 'x' })
  assert.deepEqual(ready({ n: '9007199254740993', m: 'none', f: '1.50', b: 'true', v: '1.50' }, new Map([['n', 'long'], ['m', 'long'], ['f', 'double'], ['b', 'boolean'], ['v', 'keyword']])), { n: 9007199254740993n, m: 'none', f: 1.5, b: true, v: '1.50' })
})

test('a packed file', async () => {
  let text = ''
  let bytes = 0
  for await (const p of textOf(new Blob([gzipSync('привет\n'.repeat(5000))]), 'a.log.gz', n => { bytes = n })) text += p
  assert.equal(text, 'привет\n'.repeat(5000))
  assert.ok(bytes > 0 && bytes < 5000)
})
