import assert from 'node:assert/strict'
import test from 'node:test'
import { readFileSync } from 'node:fs'
import { gzipSync } from 'node:zlib'
import { dateOf, encodingOf, kept, namesOf, planned, ready as made, records, shapeOf, textOf, typeOf, typesOf, type Doc, type Shape, type Type } from './load.ts'

async function* cut(text: string, size: number) { for (let i = 0; i < text.length; i += size) yield text.slice(i, i + size) }
const ready = (doc: Doc, types: Map<string, Type | ''>) => { const r = made(doc, types); return 'doc' in r ? r.doc : r.bad }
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
  // (what is no object is told, each for itself)
  assert.deepEqual(await read('[1, "x, {y}", {"a":1}, null, [2, 3], {"a":"]"}]', { kind: 'array' }), [{ bad: '1' }, { bad: '"x, {y}"' }, { a: 1 }, { bad: 'null' }, { bad: '2' }, { bad: '3' }, { a: ']' }])
  assert.deepEqual(await read('[{"a":1}] rest', { kind: 'array' }), [{ a: 1 }, { bad: 'rest' }])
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
  // (29 February is not in every year)
  const leap = (await read('Feb 29 10:00:00 mac sshd[1]: in\n', { kind: 'text' }))[0]!
  assert.match(String(leap['@timestamp']), /^20(2[048]|3[26])-0(2-29|2-28|3-01)T/)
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
  const odd = ready(JSON.parse('{"__proto__":"5","constructor":"x"}'), new Map([['__proto__', 'long']]))
  assert.deepEqual(Object.entries(odd), [['__proto__', 5], ['constructor', 'x']])
  assert.deepEqual(typesOf([{ a: '1' }, { a: 'x', b: '2027-01-01' }]), [['a', 'keyword'], ['b', 'date']])
  assert.deepEqual(ready({ n: ' +5', d: '2027-01-01', left: 1, k: 'x' }, new Map([['n', 'long'], ['d', 'date'], ['left', '']])), { n: 5, d: '2027-01-01T00:00:00.000Z', k: 'x' })
  assert.deepEqual(ready({ n: '9007199254740993', m: 'none', f: '1.50', b: 'true', v: '1.50' }, new Map([['n', 'long'], ['m', 'long'], ['f', 'double'], ['b', 'boolean'], ['v', 'keyword']])), { n: 9007199254740993n, m: 'none', f: 1.5, b: true, v: '1.50' })
})

test('a fraction is never made whole', () => {
  const types = new Map<string, Type | ''>([['price', 'long']])
  assert.equal(ready({ price: '2.75' }, types), 'price: 2.75 is no whole number')
  assert.equal(ready({ price: [1, 2.5] }, types), 'price: 2.5 is no whole number')
  for (const good of ['3.0', '1e3', 'n/a', 5, 18446744073709551615n]) assert.equal(typeof ready({ price: good }, types), 'object', String(good))
  // (a field that nobody knew gets its type from its first value, here as in the database)
  assert.deepEqual(ready({ o: { n: 10, x: [0.5] } }, types), { o: { n: 10, x: [0.5] } })
  assert.equal(ready({ o: [{ n: 2.75, x: 1 }] }, types), 'o.n: 2.75 is no whole number')
  assert.deepEqual(ready({ o: { x: 7 } }, types), { o: { x: 7 } })
})

test('a file for an index that is there', () => {
  const field = (type: string) => ({ [type]: { type, aggregatable: true } })
  const own = kept({ fields: { started: field('date'), begin: field('date_nanos'), sec: field('date'), price: field('integer'), part: field('half_float'), code: field('keyword'), v: field('dense_vector'), o: field('object'), 'o.at': field('date') } },
    { i: { mappings: { sec: { mapping: { sec: { format: 'epoch_second' } } }, started: { mapping: { started: { format: 'strict_date_optional_time||epoch_millis' } } } } } })
  const docs = [{ started: 'n/a', begin: '1767225600', sec: '1767225600', price: '2', code: '7', amount: '12', rate: '10', gone: '1', v: [1, 0.5] }, { started: '2026-12-31T10:00:00', rate: '2.5' }]
  const { types, fields } = planned(new Map<string, Type | ''>([...typesOf(docs), ['gone', '']]), docs, own)
  assert.deepEqual(fields, [['amount', 'long'], ['rate', 'double']])
  assert.deepEqual(ready(docs[0]!, types), { started: 'n/a', begin: '2026-01-01T00:00:00.000Z', sec: '1767225600', price: 2, code: '7', amount: 12, rate: 10, v: [1, 0.5] })
  const at = new Date(2026, 11, 31, 10).toISOString()
  assert.deepEqual(ready({ started: '2026-12-31T10:00:00', o: { at: '2026-12-31T10:00:00' } }, types), { started: at, o: { at } })
  assert.equal(ready({ price: '2.75' }, types), 'price: 2.75 is no whole number')
})

test('numbers inside objects', () => {
  const docs = [{ o: { n: 10, w: 1 }, 'a.b': 1, x: 5, 'x.y': 1 }, { o: { n: 2.5, w: 2 }, 'a.b': 0.5, 'x.y': 0.5 }]
  const { types, fields } = planned(new Map(typesOf(docs)), docs)
  assert.deepEqual(fields, [['a.b', 'double'], ['x', 'long'], ['o.n', 'double']])
  assert.deepEqual([types.get('o.n'), types.get('x.y')], ['double', undefined])
})

test('long numbers stay whole', () => {
  const ids = ['7234567890123456789', '9223372036854775807']
  assert.equal(typeOf('trace', ids), 'long')
  assert.equal(typeOf('trace', ids.map(BigInt)), 'long')
  assert.deepEqual(ready({ a: ids[0], b: '-9223372036854775808', c: '9223372036854775808' }, new Map([['a', 'long'], ['b', 'long'], ['c', 'long']])), { a: 7234567890123456789n, b: -9223372036854775808n, c: '9223372036854775808' })
  for (const more of ['9223372036854775808', '12345678901234567890123', 12345678901234567890n]) assert.equal(typeOf('trace', [ids[0], more]), 'keyword', String(more))
  assert.equal(typeOf('size', ['12345678901234567890123', '1.5']), 'double')
  assert.equal(typeOf('size', [1e30, 1]), 'double')
})

test('what only looks like an address', () => {
  for (const no of ['10:11:12', 'aa:bb:cc:dd:ee:ff', '1:2', '::1::', '12345::', '1:2:3:4:5:6:7:8:9', '1.2.3']) assert.equal(typeOf('x', [no]), 'keyword', no)
  for (const yes of ['::', '::1', 'fe80::1', '2001:db8:0:0:0:0:2:1', '::ffff:1.2.3.4', '10.0.0.1']) assert.equal(typeOf('x', [yes]), 'ip', yes)
})

test('a quote nobody closed is told', async () => {
  const csv: Shape = { kind: 'csv', separator: ',', head: true }
  assert.deepEqual(await read('a,b\n1,"x\ny"\n2,"z\n3,q\n4,r\n', csv), [{ a: '1', b: 'x\ny' }, { bad: 'The quote in line 4 is never closed. Nothing from there on was read.' }])
  await assert.rejects(read(`a,b\n1,"x\n${'3,q\n'.repeat(300_000)}`, csv), /quote in line 2 is not closed/)
})

test('years before 100', () => {
  assert.equal(dateOf('0001-01-01T00:00:00Z'), '0001-01-01T00:00:00.000Z')
  assert.equal(dateOf('0099-12-31'), '0099-12-31T00:00:00.000Z')
  assert.equal(new Date(dateOf('0070-02-28 10:00')!).getFullYear(), 70)
  assert.equal(dateOf('2028-02-29'), '2028-02-29T00:00:00.000Z')
  assert.equal(dateOf('0099-02-29'), null)
})

test('letters of other times', async () => {
  const cyrillic = Uint8Array.from('\xCF\xF0\xE8\xE2\xE5\xF2, \xEC\xE8\xF0\n', c => c.charCodeAt(0))
  const all = async (parts: BlobPart[], name = 'a.log') => {
    const file = new Blob(parts)
    const encoding = await encodingOf(file, name)
    let text = ''
    for await (const p of textOf(file, name, undefined, encoding)) text += p
    return [encoding, text]
  }
  assert.deepEqual(await all([cyrillic]), ['windows-1251', 'Привет, мир\n'])
  assert.deepEqual(await all([gzipSync(cyrillic)], 'a.gz'), ['windows-1251', 'Привет, мир\n'])
  assert.deepEqual(await all([Uint8Array.from('caf\xE9 \xE0 No\xEBl\n', c => c.charCodeAt(0))]), ['windows-1252', 'café à Noël\n'])
  assert.deepEqual(await all([Uint8Array.from([0xFF, 0xFE, 0x3F, 0x04, 0x0A, 0])]), ['utf-16le', 'п\n'])
  assert.deepEqual(await all(['при', 'вет ✓'.repeat(200_000)]), ['utf-8', 'при' + 'вет ✓'.repeat(200_000)])
})

test('a packed file', async () => {
  let text = ''
  let bytes = 0
  for await (const p of textOf(new Blob([gzipSync('привет\n'.repeat(5000))]), 'a.log.gz', n => { bytes = n })) text += p
  assert.equal(text, 'привет\n'.repeat(5000))
  assert.ok(bytes > 0 && bytes < 5000)
})
