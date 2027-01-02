import { edges, fine, fit, project, tile, unproject } from './geo.ts'
import { world } from '../world.ts'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { test } from 'node:test'
import { cell } from './csv.ts'
import { flatten, readFields, sortOf, timeField, valueOf, usualColumns, show, valuesOf, type Field, wholeOf } from './fields.ts'
import { parse, write } from './json.ts'
import { Follower, lastWords, merge, timeOf, type Hit } from './live.ts'
import { rolls, simple } from './policy.ts'
import { nameFor } from './dbname.ts'
import { drawn, indexOf, ordered, without } from './esql.ts'
import { fileName } from './files.ts'
import { decodeComputed, encodeComputed, taken, used, withComputed } from './computed.ts'
import { changed, colours, decodePanel, EMPTY, encodePanel, measureName, metricOf, missing, opName, isMoment, opOf, pile, scaleOf, short, suggest, ticks, tidy, WORDS, type Panel } from './panels.ts'
import { requestAt, type Request } from './requests.ts'
import { dateOf } from './load.ts'
import { fieldsLike, fits, looking, quoted, wantedAt } from './suggest.ts'
import { before, beside, bounds, decodeRange, encodeRange, endOf, fill, names, step, stepName, timeTicks } from './time.ts'
import { decodeView, encodeView, end, larger, START, withFilter, words, type View } from './view.ts'

test('a link gives the same view', () => {
  const v: View = {
    ...START, db: 'my db/1', index: 'logs-*,a:b', query: 'level:error AND "a&b#c" +1', timeField: 'when', columns: ['host.name', 'a b'],
    filters: [{ op: 'is', field: 'n', value: 3 }, { op: 'is_not', field: 's', value: 'a"]&' }, { op: 'is', field: 'b', value: false }, { op: 'missing', field: 'x' }, { op: 'like', field: 'm', pattern: 'a * b', words: true }, { op: 'between', field: 'm', from: 1, to: 2, below: true }, { op: 'between', field: 'm', from: 1, to: 2 }],
    group: '-', computed: [{ name: 'x', formula: 'if(a = "b*-|", 1, 2)', type: 'double', zone: 'Asia/Bishkek', from: [['a', 'word']] }], range: { from: 1, to: 2000 }, oldestFirst: true, live: true,
  }
  assert.deepEqual(decodeView(encodeView(v)), v)
  assert.deepEqual(decodeView(encodeView(START)), START)
})

test('ends of a range keep all their digits', () => {
  const long = '9007199254740993'
  assert.deepEqual([end(long), end(`+${long}`), end('5'), end(' -2.5 '), end(''), end('x')], [long, long, 5, -2.5, null, null])
  const v: View = { ...START, filters: [{ op: 'between', field: 'n', from: long, to: end(long) }] }
  assert.deepEqual(decodeView(encodeView(v)), v)
  assert.deepEqual(decodeView('#f=["between","a","x",null]&f=["between","a",1,"2"]').filters, [])
  assert.ok(larger(long, 9007199254740992) && !larger(9007199254740992, long) && !larger(long, long) && larger(2.5, 2) && !larger(null, 1) && larger(long, 2.5))
})

test('databases behind one server have names of their own', () => {
  assert.equal(nameFor('http://localhost:9200/', '', []), 'localhost:9200')
  assert.equal(nameFor('http://localhost:9200', 'ssh://me@web', ['other']), 'web')
  assert.equal(nameFor('http://localhost:9201', 'me@web', ['web']), 'web localhost:9201')
})

test('a broken link does not break the page', () => {
  const v = decodeView('#index=a&f=[1,2&f=["is","a",{"x":1}]&f=["script","a"]&time=9-1')
  assert.deepEqual(v, { ...START, index: 'a' })
  // (without an end there is nothing to be below of)
  assert.deepEqual(decodeView('#f=["between","a",1,null,true]').filters, [{ op: 'between', field: 'a', from: 1, to: null }])
  assert.deepEqual(words({ op: 'between', field: 'a', from: 1, to: 2, below: true }), ['', ': 1 to below 2'])
})

test('a filter and its opposite do not stand together', () => {
  const is = { op: 'is', field: 'a', value: 1 } as const
  const not = { ...is, op: 'is_not' } as const
  assert.deepEqual(withFilter([is], is), [is])
  assert.deepEqual(withFilter([is], not), [not])
})

test('ranges', () => {
  for (const r of [{ last: 15 * 60_000 }, { last: 86_400_000 }, { last: 90_000 }, { from: -5, to: 7 }]) assert.deepEqual(decodeRange(encodeRange(r)), r)
  for (const bad of ['', '0h', 'x', '5-5', '1e3h']) assert.equal(decodeRange(bad), null)
  assert.deepEqual(bounds({ last: 10 }, 100), { from: 90, to: 100 })
})

test('bars are never too many and have round widths', () => {
  for (const span of [1, 50, 1000, 60_000, 3_600_000, 86_400_000, 3e10, 3e12, 1e15]) {
    const ms = step(0, span, 80)
    assert.ok(span / ms <= 80 && ms >= 1, `${span}: ${ms}`)
  }
  for (const [low, high] of [[5_000_000, 5_000_000], [1_798_750_123_456, 1_798_757_000_000], [0, 3e10]] as const) {
    const marks = timeTicks(low, high)
    assert.ok(marks.length >= 2 && marks.length <= 7 && marks[0]! <= low && marks.at(-1)! >= high, marks.join())
  }
  assert.equal(stepName(1_800_000), '30 minutes')
  assert.equal(stepName(3_600_000), 'hour')
})

const inZone = (zone: string, f: () => void) => { const old = process.env.TZ; process.env.TZ = zone; try { f() } finally { if (old === undefined) delete process.env.TZ; else process.env.TZ = old } }

test('empty bars are filled in on the grid of the database', () => {
  const bars = fill(new Map([[1030, 2], [1050, 1]]), 1012, 1065, 10)
  assert.deepEqual(bars.map(b => b.at), [1020, 1030, 1040, 1050, 1060].map(x => x - 10).concat(1060))
  assert.equal(bars.reduce((s, b) => s + b.n, 0), 3)
})

test('bars go on when the clocks are changed', () => {
  const at = (text: string) => Date.parse(text)
  const hour = 3_600_000
  inZone('Europe/Berlin', () => {
    // (what Elasticsearch gives for 6 hours over 25 October 2026, when the day has 25)
    const given = new Map([[at('2026-10-24T22:00Z'), 1], [at('2026-10-25T05:00Z'), 2], [at('2026-10-28T11:00Z'), 3]])
    const bars = fill(given, at('2026-10-24T00:00Z'), at('2026-10-29T00:00Z'), 6 * hour)
    assert.equal(bars.reduce((s, b) => s + b.n, 0), 6)
    assert.ok(bars.every(b => new Date(b.at).getHours() % 6 === 0), bars.map(b => new Date(b.at).toString()).join())
    const times = bars.map(b => b.at)
    const night = times.indexOf(at('2026-10-24T22:00Z'))
    assert.equal(endOf(times, night, 6 * hour) - times[night]!, 7 * hour)
    assert.equal(fill(new Map(), at('2026-03-27T23:00Z'), at('2026-03-30T22:00Z'), 24 * hour).length, 3)
    assert.equal(fill(new Map(), at('2026-10-24T22:00Z'), at('2026-10-25T23:00Z'), hour / 2).length, 50)
  })
  // whatever the database counts by, nothing of it is lost
  for (const zone of ['UTC', 'Australia/Lord_Howe', 'Asia/Kathmandu', 'Pacific/Apia']) inZone(zone, () => {
    for (const ms of [1000, 60_000, hour, 2 * hour, 24 * hour, 7 * 24 * hour]) {
      const from = at('2026-04-01T00:10Z')
      const given = new Map([0, 3, 7, 30].map(i => [from + i * ms + 1234 * i, 1]))
      const bars = fill(given, from, from + 40 * ms, ms)
      assert.equal(bars.reduce((s, b) => s + b.n, 0), 4, `${zone} ${ms}`)
      assert.ok(bars.length >= 36 && bars.length <= 45 && bars.every((b, i) => !i || b.at > bars[i - 1]!.at), `${zone} ${ms} ${bars.length}`)
    }
  })
})

test('bars are named at round hours, and over many days by the day', () => {
  const hour = 3_600_000
  const at = (text: string) => Date.parse(text)
  const named = (from: string, to: string, ms: number, every: number) => [...names(fill(new Map(), at(from), at(to), ms).map(b => b.at), ms, every).values()]
  inZone('UTC', () => {
    // (14 days by 6 hours with every fifth bar named gave "19 Dec, 06:00, 12:00, 18:00, 24 Dec")
    assert.deepEqual(named('2026-12-19T05:00Z', '2026-12-26T05:00Z', 6 * hour, 5), ['19 Dec', '21 Dec', '23 Dec', '25 Dec'])
    assert.deepEqual(named('2026-12-19T00:00Z', '2026-12-22T00:00Z', 6 * hour, 4), ['19 Dec', '20 Dec', '21 Dec'])
    assert.deepEqual(named('2027-01-01T04:10Z', '2027-01-02T04:10Z', hour / 2, 5), ['06:00', '09:00', '12:00', '15:00', '18:00', '21:00', '2 Jan', '03:00'])
    assert.deepEqual(named('2026-12-19T00:00Z', '2026-12-24T00:00Z', 24 * hour, 2), ['19 Dec', '21 Dec', '23 Dec'])
    assert.deepEqual(named('2026-12-19T12:00Z', '2026-12-19T18:00Z', 3 * hour, 9), ['12:00'])
    assert.deepEqual(named('2026-12-19T12:00:00Z', '2026-12-19T12:00:02Z', 100, 5), ['12:00:00', '12:00:00', '12:00:01', '12:00:01'])
    assert.deepEqual([...names([], hour, 3)], [])
  })
  // never closer than they have room, and every midnight is there or nothing but midnights; also when the clocks change
  for (const zone of ['UTC', 'Europe/Berlin', 'America/New_York', 'Asia/Kathmandu', 'Australia/Lord_Howe']) inZone(zone, () => {
    for (const from of ['2026-03-06T07:00Z', '2026-03-27T07:00Z', '2026-10-23T07:00Z', '2026-10-30T07:00Z']) for (const ms of [hour / 2, hour, 3 * hour, 6 * hour, 12 * hour]) for (const every of [1, 3, 5, 8]) {
      const times = fill(new Map(), at(from), at(from) + 60 * ms, ms).map(b => b.at)
      const out = [...names(times, ms, every)]
      const days = out.filter(([, name]) => name.includes(' ')).length
      const midnights = times.filter((t, i) => i && new Date(t).getDate() !== new Date(times[i - 1]!).getDate()).length
      const note = `${zone} ${from} ${ms / hour} ${every}: ${out.join(' ')}`
      assert.ok(out.length > 0 && (days === out.length || days >= midnights), note)
      assert.ok(out.every(([i], k) => !k || i - out[k - 1]![0] >= every - 2), note)
    }
  })
})

test('what is written into a panel stays as it is typed', () => {
  const p = { ...EMPTY, kind: 'top', query: ' level: error and n > 3 ' } as Panel
  assert.equal(tidy(p).query, 'level: error and n > 3')
  const here = new URL('.', import.meta.url)
  const inputs = readdirSync(here).filter(f => f.endsWith('.tsx')).map(f => readFileSync(new URL(f, here), 'utf8')).join()
  assert.ok(!/onInput=\{[^}]*\.trim\(\)/.test(inputs), 'an input that takes the space away while someone types')
})

const caps = { fields: {
  '@timestamp': { date: { type: 'date', aggregatable: true }, date_nanos: { type: 'date_nanos', aggregatable: true } },
  message: { text: { type: 'text', aggregatable: false } }, 'message.keyword': { keyword: { type: 'keyword', aggregatable: true } },
  host: { object: { type: 'object', aggregatable: false } }, 'host.name': { keyword: { type: 'keyword', aggregatable: true } },
  level: { keyword: { type: 'keyword', aggregatable: true } }, status: { long: { type: 'long', aggregatable: true }, keyword: { type: 'keyword', aggregatable: true } },
  _id: { _id: { type: '_id', aggregatable: false, metadata_field: true } },
} }

test('fields', () => {
  const f = readFields(caps)
  assert.deepEqual(f.map(x => [x.name, x.type, x.exact]), [
    ['@timestamp', 'date', '@timestamp'], ['host.name', 'keyword', 'host.name'], ['level', 'keyword', 'level'],
    ['message', 'text', 'message.keyword'], ['status', 'mixed', null],
  ])
  assert.equal(timeField(f, '')?.nanos, true)
  assert.equal(timeField(f, '-'), null)
  assert.deepEqual(usualColumns(f), ['level', 'message'])
})

test('values of a document', () => {
  const doc = { a: { 'b.c': 1, b: [{ c: 2 }, { c: [3, null] }] }, 'a.b.c': 4, t: null }
  assert.deepEqual(valuesOf(doc, 'a.b.c').sort(), [1, 2, 3, 4])
  assert.deepEqual(valuesOf(doc, 't'), [])
  // (every object has these, and no document does)
  for (const name of ['constructor', 'toString', 'a.constructor', 'hasOwnProperty.call']) assert.deepEqual(valuesOf(doc, name), [], name)
  assert.deepEqual(valuesOf({ constructor: 'Bau AG' }, 'constructor'), ['Bau AG'])
  assert.deepEqual(readFields({ fields: { 'constructor.name': { keyword: { type: 'keyword', aggregatable: true } } } }).map(f => [f.name, f.exact]), [['constructor.name', 'constructor.name']])
  assert.deepEqual([...flatten({ x: [1, 2], y: { z: 'q' } })], [['x', [1, 2]], ['y.z', ['q']]])
  const long = Array.from({ length: 300_000 }, (_, i) => i)
  const before = performance.now()
  assert.equal(flatten({ x: long }).get('x')!.length, long.length)
  assert.ok(performance.now() - before < 1000)
  assert.deepEqual([...flatten({ a: long, b: { c: 1, d: 2 }, e: 3 }, 2)], [['a', [0, 1]], ['b.c', [1]]])
})

const hit = (id: number, at: number): Hit => ({ _index: 'i', _id: String(id), sort: [new Date(at).toISOString()] })

/** What a look finds. */
async function seen(f: Follower, now: number, ask: (from: number, to: number) => Promise<Hit[]>): Promise<Hit[]> {
  let got: Hit[] = []
  await f.look(now, ask, async fresh => { got = fresh })
  return got
}

test('what failed on its way is found again', async () => {
  const now = Date.parse('2027-01-01T00:00:00Z')
  const all = Array.from({ length: 30 }, (_, i) => hit(i, now - i * 100))
  const ask = async (from: number, to: number) => all.filter(h => timeOf(h) >= from && timeOf(h) < to).slice(0, 20)
  const f = new Follower(now, 20)
  let n = 0
  await assert.rejects(seen(f, now, async (from, to) => { if (n++) throw new Error('away'); return ask(from, to) }))
  await assert.rejects(f.look(now, ask, async () => { throw new Error('no documents') }))
  assert.equal(f.count, 0)
  assert.equal((await seen(f, now + 2000, ask)).length, 30)
  assert.equal((await seen(f, now + 4000, ask)).length, 0)
  assert.equal(f.count, 30)
})

test('a list ends only where nothing comes', () => {
  const says = (below: boolean, following: boolean, full = false) => lastWords(100, { below, following, full })
  assert.equal(says(false, true), 'That is all')
  for (const other of [says(true, true), says(true, false), says(true, false, true)]) assert.doesNotMatch(other, /That is all/)
})

test('no bar is there twice when the clocks jump', () => {
  const [hour, at] = [3_600_000, (text: string) => Date.parse(text)]
  const rising = (all: { at: number }[]) => all.every((b, i) => !i || b.at > all[i - 1]!.at)
  inZone('Europe/Berlin', () => {
    const bars = fill(new Map(), at('2026-03-28T23:00Z'), at('2026-03-29T04:00Z'), hour)
    assert.ok(rising(bars) && bars.length === 5, bars.map(b => new Date(b.at).toISOString()).join())
  })
  for (const zone of ['America/New_York', 'Pacific/Apia', 'Australia/Lord_Howe']) inZone(zone, () => {
    for (const from of ['2026-03-07T00:00Z', '2011-12-28T00:00Z', '2026-10-02T00:00Z']) for (const ms of [hour, 24 * hour]) assert.ok(rising(fill(new Map(), at(from), at(from) + 72 * hour, ms)), zone)
  })
})

test('a day before is the same time of the day', () => {
  const [hour, at] = [3_600_000, (text: string) => Date.parse(text)]
  inZone('Europe/Berlin', () => {
    assert.equal(before(at('2026-03-29T07:00Z'), { days: 1 }), at('2026-03-28T08:00Z'))
    assert.equal(before(at('2026-04-02T07:00Z'), { days: 7 }), at('2026-03-26T08:00Z'))
    assert.equal(before(5000, { ms: 1000 }), 4000)
    // each hour of the day without a second hour beside the same one of the day before
    const times = fill(new Map(), at('2026-03-28T23:00Z'), at('2026-03-29T22:00Z'), hour).map(b => b.at)
    const old = Array.from({ length: 24 }, (_, i) => ({ key: at('2026-03-27T23:00Z') + i * hour }))
    const then = beside(times, old, hour, { days: 1 }).map(b => new Date(b!.key).getHours())
    assert.deepEqual(then, times.map(t => new Date(t).getHours()))
    assert.equal(then.length, 23)
  })
  assert.deepEqual(beside([10, 20, 30], [{ key: 5 }, { key: 25 }], 10, { ms: 5 }), [{ key: 5 }, undefined, { key: 25 }])
})

test('the indices of a question', () => {
  assert.equal(indexOf('FROM "logs-*" METADATA _id | LIMIT 1'), 'logs-*')
  assert.equal(indexOf('SET a=1; FROM logs | LIMIT 1'), 'logs')
  assert.equal(indexOf('/* x */ SET time_zone = "a;b"; set b = 2 ;\nFROM logs'), 'logs')
  // (nobody can tell, and the page says so)
  for (const q of ['FROM a, (FROM b | LIMIT 1)', 'SHOW INFO', 'ROW a = 1', 'SET a=1 FROM logs']) assert.equal(indexOf(q), '', q)
  assert.ok(without(' show info') && without('ROW a = 1') && !without('FROM a') && !without('SET a=1; FROM a'))
})

test('a time that is none is not made one', () => {
  for (const t of ['2027-01-01T10:00:99Z', '2027-01-01T10:00:61Z', '2027-01-01T10:00:00+99:99', '2027-01-01T10:00:00+05:75']) assert.equal(dateOf(t), null, t)
  assert.equal(dateOf('2027-01-01T10:00:00+05:45'), '2027-01-01T04:15:00.000Z')
})

test('values are looked for as their type allows', () => {
  const f = (type: string): Field => ({ name: 'a', type, exact: 'a', nanos: false })
  assert.equal(looking(f('keyword'), 'web-1'), 'a:web\\-1*')
  assert.deepEqual([looking(f('long'), '-7'), looking(f('boolean'), 't'), looking(f('ip'), ' ')], ['a:"-7"', '', ''])
  const ip = (text: string) => looking(f('ip'), text)
  const one = (low: string, high: string) => `(a >= "${low}" and a <= "${high}")`
  assert.equal(ip('10.0.'), one('10.0.0.0', '10.0.255.255'))
  assert.equal(ip('10.0.0.1'), [one('10.0.0.1', '10.0.0.1'), one('10.0.0.10', '10.0.0.19'), one('10.0.0.100', '10.0.0.199')].join(' or '))
  assert.equal(ip('25'), [one('25.0.0.0', '25.255.255.255'), one('250.0.0.0', '255.255.255.255')].join(' or '))
  assert.equal(ip('10.0.0.200'), one('10.0.0.200', '10.0.0.200'))
  assert.deepEqual([ip('10.0.0.0/16'), ip('fe80::1'), ip('fe80:'), ip('x.1'), ip('300.1')], ['a:"10.0.0.0/16"', 'a:"fe80::1"', '', '', ''])
})

test('the time before stands on the same bars', () => {
  const at = (h: number, m: number) => Date.UTC(2027, 0, 1, h, m)
  const [from, to, ms] = [at(10, 7), at(15, 20), 300_000]
  const bars = (from: number, to: number, offset: number) => {
    const out = new Map<number, number>()
    for (let t = from; t < to; t += 3000) { const key = Math.floor((t - offset) / ms) * ms + offset; out.set(key, (out.get(key) ?? 0) + 1) }
    return out
  }
  const ago = to - from
  const now = bars(from, to, 0)
  const then = new Map([...bars(from - ago, to - ago, -ago)].map(([k, n]) => [k + ago, n]))
  assert.deepEqual(then, now)
  assert.deepEqual(fill(new Map([...now.keys(), ...then.keys()].map(k => [k, 0])), from, to, ms).map(b => b.at), [...now.keys()])
})

/** A database that gets `rate` documents a second, each visible up to 8 seconds after its time; a look every 2 seconds. */
async function follow(rate: number, seconds: number) {
  const start = 1_700_000_000_000
  const all = Array.from({ length: rate * seconds }, (_, i) => {
    const at = start + Math.floor((i * 1000) / rate)
    return { id: i, at, seen: at + ((i * 7919) % 8000) }
  })
  const f = new Follower(start, 10_000)
  const told = new Map<string, number>()
  let behind = false
  for (let now = start; now <= start + seconds * 1000 + 10_000; now += 2000) {
    const fresh = await seen(f, now, async (from, to = Infinity) =>
      all.filter(d => d.seen <= now && d.at >= from && d.at < to).sort((a, b) => b.at - a.at).slice(0, 10_000).map(d => hit(d.id, d.at)))
    for (const n of fresh) told.set(n._id, (told.get(n._id) ?? 0) + 1)
    behind ||= f.behind
  }
  return { told, count: f.count, behind }
}

test('late documents are neither lost nor told twice', async () => {
  for (const [rate, seconds] of [[3, 60], [1000, 60], [3000, 15]] as const) {
    const { told, count, behind } = await follow(rate, seconds)
    assert.equal(Math.max(...told.values()), 1)
    assert.equal(count, told.size)
    assert.equal(told.size, rate * seconds, `${rate} a second`)
    assert.equal(behind, false)
  }
})

test('what was there before the live view is not new', async () => {
  const now = Date.parse('2027-01-01T00:00:00Z')
  const all = Array.from({ length: 50 }, (_, i) => ({ _index: 'i', _id: `${i}`, sort: [now - i * 100] }))
  const look = async (more: boolean) => {
    const f = new Follower(now, 1000, all.slice(5, 15), more)
    const first = await seen(f, now, async () => all)
    const late = { _index: 'i', _id: 'late', sort: [now - 20_000] }
    return [first.length, (await seen(f, now + 2000, async () => [...all, late])).length, f.count]
  }
  assert.deepEqual(await look(true), [5, 1, 6])
  assert.deepEqual(await look(false), [40, 1, 41])
})

test('the live view says when it cannot keep up', async () => {
  const { told, behind } = await follow(9000, 10)
  assert.equal(behind, true)
  assert.equal(Math.max(...told.values()), 1)
})

test('new rows find their place, to the nanosecond', () => {
  const at = (id: string, t: string): Hit => ({ _index: 'i', _id: id, sort: [t] })
  const rows = [at('c', '2027-01-01T00:00:00.250123Z'), at('a', '2027-01-01T00:00:00.100Z')]
  const out = merge(rows, [at('b', '2027-01-01T00:00:00.250Z'), at('a', '2027-01-01T00:00:00.100Z'), at('d', '2027-01-01T00:00:01Z')], 3)
  assert.deepEqual(out.map(h => h._id), ['d', 'c', 'b'])
})

test('panels stand in the address, and broken ones are left out', () => {
  const panels: Panel[] = [
    { ...EMPTY, kind: 'bars', title: 'Ошибки & "more"', op: 'count', field: '', by: 'level', query: 'a:"b c" -x* *-s', width: 4 },
    { ...EMPTY, kind: 'number', title: '', op: 'p95', field: 'took_ms', by: '', query: '', width: 1 },
    { ...EMPTY, kind: 'table', op: 'avg', field: 'took', by: 'host', and: 'level', more: [{ op: 'count', field: '' }, { op: 'p95', field: 'took_ms' }], rows: 25, index: 'a-*,b', width: 2 },
    { ...EMPTY, kind: 'heat', by: 'host', and: 'a*b', width: 4 }, { ...EMPTY, before: 'week' }, { ...EMPTY, kind: 'text', text: '# A *b*\n- c-d', width: 2 },
  ]
  const filters: View['filters'] = [{ op: 'one_of', field: 'h', values: ['a', 1, true] }, { op: 'between', field: 'n', from: null, to: 2.5 }, { op: 'between', field: 'n', from: 5, to: 5 }]
  const v: View = { ...START, db: 'x', page: 'dashboard', panels, filters, controls: ['h', 'n'], sort: 'took_ms' }
  assert.deepEqual(decodeView(encodeView(v)), v)
  for (const bad of ['', '*', 'cake*count***1', 'line*count***3', 'line*count', 'line*median***1']) assert.equal(decodePanel(bad), null)
  assert.equal(tidy({ ...panels[0]!, op: 'avg', field: 'ms' }).by, '')
  assert.equal(missing({ ...panels[0]!, kind: 'top', by: '' }), 'Choose the field whose values are shown')
})

test('the live view does not take the future for new', async () => {
  const now = 1_000_000_000
  const at = (id: string, t: number) => ({ _index: 'i', _id: id, sort: [t] })
  const all = [at('far', now + 3_600_000), at('here', now + 1000), ...Array.from({ length: 50 }, (_, i) => at(`f${i}`, now + 7_200_000 + i))]
  const f = new Follower(now, 20)
  const look = async (t: number) => (await seen(f, t, async (from, to) => all.filter(h => h.sort[0]! >= from && h.sort[0]! < to).sort((a, b) => b.sort[0]! - a.sort[0]!).slice(0, 20))).map(h => h._id)
  assert.deepEqual(await look(now + 2000), ['here'])
  assert.equal(f.behind, false)
  assert.deepEqual(await look(now + 4000), [])
})

test('only what the form for a policy shows can be changed with it', () => {
  const policy = (gone: Record<string, unknown>, hot: { min_age?: string; actions?: Record<string, unknown> } = { min_age: '0ms', actions: {} }, more: object = {}) => simple({ policy: { phases: { hot, delete: { min_age: '30d', actions: gone } }, ...more } })
  const as = { days: '30', age: '', gb: '' }
  assert.deepEqual(policy({ delete: {} }), as)
  assert.deepEqual(policy({ delete: { delete_searchable_snapshot: true } }), as)
  assert.deepEqual(policy({ delete: {} }, { actions: { rollover: { max_age: '7d' } } }), { ...as, age: '7' })
  for (const other of [policy({ delete: {}, wait_for_snapshot: { policy: 'nightly' } }), policy({ delete: { delete_searchable_snapshot: false } }), policy({}), policy({ delete: {} }, { min_age: '5d', actions: {} }), policy({ delete: {} }, undefined, { _meta: { by: 'me' } })]) assert.equal(other, null)
  const of = (actions?: Record<string, unknown>) => rolls({ policy: { phases: { hot: { ...(actions && { actions }) }, delete: { min_age: '30d', actions: { delete: {} } } } } })
  assert.deepEqual([of(), of({}), of({ rollover: { max_age: '7d' } })], [false, false, true])
})

test('steps of an axis', () => {
  assert.deepEqual(ticks(0, 2183), [0, 1000, 2000, 3000])
  assert.deepEqual(ticks(0, 0.3), [0, 0.1, 0.2, 0.3])
  assert.deepEqual(ticks(0, 0), [0, 0.5, 1])
  assert.ok(ticks(-5, 7)[0]! <= -5)
  assert.equal(short(1234.5), '1,235')
  assert.equal(short(12_345_678), '12.3M')
  assert.deepEqual([0, 0.5, 1 / 30_000, -2.34567e-9].map(short), ['0', '0.5', '0.000033', '-2.3e-9'])
})

test('long whole numbers keep their digits', () => {
  const text = '{"id":1234567890123456789,"n":5,"x":1.5,"s":"1234567890123456789"}'
  const v = parse(text) as Record<string, unknown>
  assert.equal(v.id, 1234567890123456789n)
  assert.equal(write(v), text)
  assert.equal(show(v.id), '1234567890123456789')
})

test('cells of a table file', () => {
  assert.equal(cell(['a,b "c"']), '"a,b ""c"""')
  assert.equal(cell(['=1+1']), "'=1+1")
  assert.equal(cell(['@SUM(1)']), "'@SUM(1)")
  assert.equal(cell(['@timestamp']), '@timestamp')
  assert.equal(cell([-5]), '-5')
  assert.equal(cell(['x', 2]), '"x, 2"')
  assert.equal(cell([]), '')
})

test('the request the cursor is in', () => {
  const text = '# first\nGET a/_count\n\npost b/_search\n{\n  // a remark\n  "size": 1\n}\n'
  const at = (line: number) => requestAt(text, line) as Request
  assert.deepEqual([at(0).path, at(1).path, at(2).path, at(3).path, at(6).path], ['a/_count', 'a/_count', 'a/_count', 'b/_search', 'b/_search'])
  assert.deepEqual([at(5).method, at(5).body, at(5).first, at(5).last], ['POST', { size: 1 }, 3, 7])
  assert.equal(typeof requestAt('GET a\n{', 0), 'string')
  assert.equal(typeof requestAt('', 0), 'string')
})

test('what can be completed', () => {
  const f = (name: string, type = 'keyword', exact: string | null = name): Field => ({ name, type, exact, nanos: false })
  const fields = [f('level'), f('host.name'), f('message', 'text', null), f('@timestamp', 'date')]
  const at = (text: string) => { const w = wantedAt(text, text.length, fields); return w && [w.kind, w.text, w.from] }
  assert.deepEqual(at('lev'), ['field', 'lev', 0])
  assert.deepEqual(at('a AND (ho'), ['field', 'ho', 7])
  assert.deepEqual(at('level:'), ['value', '', 6])
  assert.deepEqual(at('a level:"er'), ['value', 'er', 8])
  assert.deepEqual(at('a and level: er'), ['value', 'er', 13])
  assert.deepEqual(at('level: (warn or er'), ['value', 'er', 16])
  assert.deepEqual(at('status >= 500 and le'), ['field', 'le', 18])
  for (const t of ['', 'a ', 'message:x', '@timestamp:2', '"some wor', 'unknown:x', 'level:>5']) assert.equal(at(t), null, t)
  assert.equal(quoted('error'), 'error')
  assert.equal(quoted('a b"c'), '"a b\\"c"')
  for (const word of ['AND', 'or', 'and', 'Not']) assert.equal(quoted(word), `"${word}"`)
  assert.equal(quoted('node-1'), '"node-1"')
  assert.deepEqual(fieldsLike(fields, 'na').map(x => x.name), ['host.name'])
  const other = [f('уровень'), f('größe', 'long')]
  assert.deepEqual(wantedAt('уро', 3, other), { kind: 'field', text: 'уро', from: 0 })
  assert.equal(wantedAt('a уровень:вы', 12, other)?.kind, 'value')
})

test('names that fit what was written', () => {
  const all = ['logs-2027.01', 'logs-app', 'Metrics', 'a.b']
  const of = (t: string) => all.filter(fits(t))
  assert.deepEqual([of(''), of('logs-*'), of('*app'), of('log'), of('a.b'), of('a*b,met*'), of('*s-*0*'), of('logs-app*app')], [all, all.slice(0, 2), ['logs-app'], all.slice(0, 2), ['a.b'], ['Metrics', 'a.b'], ['logs-2027.01'], []])
  const before = performance.now()
  assert.equal(fits(`${'*a'.repeat(40)}*b`)('a'.repeat(5000)), false)
  assert.ok(performance.now() - before < 100)
})

test('a text of brackets does not hold up the page', () => {
  const p = decodePanel(encodePanel({ ...EMPTY, kind: 'text', text: '['.repeat(1_000_000) }))!
  assert.equal(p.text.length, WORDS)
  const link = String.raw`\[([^[\]]+)\]\(`
  assert.ok(readFileSync(new URL('./text.tsx', import.meta.url), 'utf8').includes(link))
  const before = performance.now()
  assert.equal(new RegExp(link).test(p.text), false)
  assert.ok(performance.now() - before < 200)
})

test('the name of a file is never too long', () => {
  assert.equal(fileName(Array.from({ length: 60 }, (_, i) => `logs-${i}`).join(','), 'csv').length <= 104, true)
  assert.deepEqual([fileName('logs-*,b', 'csv'), fileName('*', 'csv')], ['logs-_b.csv', 'documents.csv'])
})

test('each of these has one place in the page', () => {
  const only = (what: RegExp, ...files: string[]) => assert.deepEqual(readdirSync(new URL('.', import.meta.url)).filter(f => /\.tsx?$/.test(f) && !f.endsWith('.test.ts') && what.test(readFileSync(new URL(f, import.meta.url), 'utf8'))).sort(), files, String(what))
  // (in a drawing only the small letters count: with the others no key ever comes there)
  only(/tabIndex/)
  only(/navigator\.clipboard/, 'copy.ts')
  only(/\bfetch\(/, 'api.ts', 'map.tsx')
  only(/class="link danger"/, 'computedform.tsx', 'panelform.tsx', 'sure.tsx')
})

test('a value keeps its colour', () => {
  const kept = new Map<string, number>()
  const of = (...names: string[]) => { const c = colours(kept, names); return names.map(n => c.get(n)) }
  assert.deepEqual(of('info', 'warn', 'error'), [0, 1, 2])
  assert.deepEqual(of('error', 'info'), [2, 0])
  assert.deepEqual(of('warn', 'a', 'b'), [1, 3, 4])
  assert.deepEqual(of('c', 'warn'), [0, 1])
})

test('a table of ES|QL is drawn where that makes sense', () => {
  const c = (...types: string[]) => types.map((type, i) => ({ name: `c${i}`, type }))
  const day = (n: number, h: number, name = 'a') => [n, `2027-01-01T0${h}:00:00.000Z`, name]
  const lines = drawn({ columns: c('long', 'date', 'keyword'), values: [day(1, 3), day(2, 1), day(9, 1, 'b')] })
  assert.ok(lines?.kind === 'time')
  assert.deepEqual([lines.times.length, lines.step, lines.series], [2, 7_200_000, [{ name: 'b', values: [9, null] }, { name: 'a', values: [2, 1] }]])
  assert.deepEqual([lines.lines, lines.measure, lines.field], [2, 'c0', 'c2'])
  const many = drawn({ columns: c('long', 'date', 'keyword'), values: Array.from({ length: 40 }, (_, i) => day(i, 1 + (i % 2), `n${i >> 1}`)) })
  assert.ok(many?.kind === 'time')
  assert.deepEqual([many.series.length, many.lines], [5, 20])
  // the same moment twice is no line
  assert.equal(drawn({ columns: c('long', 'date'), values: [day(1, 1).slice(0, 2), day(2, 1).slice(0, 2), day(2, 2).slice(0, 2)] }), null)
  assert.equal(drawn({ columns: c('keyword', 'double'), values: [['a', 1.5], ['b', 2]] })?.kind, 'bars')
  assert.equal(drawn({ columns: c('keyword', 'double'), values: [['a', 1.5], ['a', 2]] }), null)
  assert.equal(drawn({ columns: c('geo_point', 'double'), values: [['a', 1.5], ['b', 2]] }), null)
  assert.deepEqual(['from logs-*, b metadata _id | limit 1', '// x\nFROM "a b"\n| LIMIT 1', 'ROW a = 1'].map(indexOf), ['logs-*,b', 'ab', ''])
  assert.deepEqual(['/* FROM x */ FROM a // b\n , c | LIMIT 1', 'FROM "a//b" METADATA\n _id\n| LIMIT 1', '/* a\n */ // FROM y\nfrom z'].map(indexOf), ['a,c', 'a//b', 'z'])
  assert.deepEqual(ordered([[2], [null], [10], [1]], 0, false).map(r => r[0]), [10, 2, 1, null])
})

test('a change is said in words', () => {
  assert.deepEqual([changed(112, 100), changed(50, 100), changed(100, 100), changed(3000, 100), changed(1001, 1000)], ['12% more', '50% less', 'the same', '30 times as much', 'under 1% more'])
  assert.deepEqual([changed(5, 0), changed(null, 5), changed(5, null), changed(0, 4)], ['', '', '', '100% less'])
})

test('a map: there and back, what fits, and how fine', () => {
  const [x, y] = project(74.59, 42.87)
  const [lon, lat] = unproject(x, y)
  assert.ok(Math.abs(lon - 74.59) < 1e-9 && Math.abs(lat - 42.87) < 1e-9)
  // all that is to be seen is within the edges, and the map never leaves the world
  for (const e of [{ top: 55, left: -126, bottom: -36, right: 154 }, { top: 43, left: 74, bottom: 42, right: 75 }, { top: 10, left: 179, bottom: 10, right: 179 }, { top: 89, left: -180, bottom: -89, right: 180 }]) {
    for (const tall of [0.3, 0.6, 1.5]) {
      const look = fit(e, tall)
      const seen = edges(look, tall)
      assert.ok(look.x - look.span / 2 > -1e-9 && look.x + look.span / 2 < 1 + 1e-9 && look.y - (look.span * tall) / 2 > -1e-9 && look.y + (look.span * tall) / 2 < 1 + 1e-9)
      if (e.top < 85 && look.span < Math.min(1, 1 / tall)) assert.ok(seen.left <= e.left && seen.right >= e.right && seen.top >= e.top && seen.bottom <= e.bottom, JSON.stringify([e, tall, seen]))
    }
  }
  assert.equal(fine(1, 800), 4)
  assert.equal(fine(1e-9, 800), 29)
  const near = tile('5/17/10', 0.5)
  assert.ok(Math.abs(near.x - 17.5 / 32) < 1e-9 && near.span < 0.1)
})

test('the outlines of the world have no line across it', () => {
  const w = JSON.parse(world()) as { grid: number; land: string; borders: string }
  for (const path of [w.land, w.borders]) {
    for (const part of path.split('M').slice(1)) {
      const [x, y, ...steps] = part.replace('z', '').match(/-?\d+/g)!.map(Number) as [number, number, ...number[]]
      let [px, py] = [x, y]
      for (let i = 0; i < steps.length; i += 2) {
        assert.ok(Math.abs(steps[i]!) < w.grid / 4, `a step of ${steps[i]}`)
        px += steps[i]!; py += steps[i + 1]!
        assert.ok(px >= 0 && px <= w.grid && py >= 0 && py <= w.grid)
      }
    }
  }
  assert.ok(w.land.length > 100_000 && w.borders.length > 10_000)
})

test('a part of a map in an address', () => {
  const filters = [{ op: 'within' as const, field: 'place', top: 55.1, left: -12, bottom: 40, right: 20.5 }]
  assert.deepEqual(decodeView(encodeView({ ...START, filters })).filters, filters)
  assert.deepEqual(decodeView('#f=["within","place",1,2,3]').filters, [])
})

test('fields worked out from others', () => {
  const f = (name: string, type: string, exact: string | null = name): Field => ({ name, type, exact, nanos: false })
  const fields = [f('took_ms', 'float'), f('host', 'keyword'), f('message', 'text', 'message.keyword'), f('at', 'date'), f('spot', 'geo_point')]
  assert.deepEqual(used('took_ms / 2 + length(message) + spot', fields), [['took_ms', 'number'], ['message', 'text']])
  const c = { name: 'speed', formula: 'took_ms / 2', type: 'double', zone: 'UTC', from: [['took_ms', 'number'] as ['took_ms', 'number']] }
  assert.deepEqual(withComputed(fields, [c]).map(x => x.name), ['at', 'host', 'message', 'speed', 'spot', 'took_ms'])
  // (a link never puts a formula in the place of a real field)
  const fake = { ...c, name: 'host' }
  assert.equal(withComputed(fields, [fake]).find(x => x.name === 'host')?.type, 'keyword')
  assert.deepEqual(taken(withComputed(fields, [c, fake]), [c, fake]), [c])
  assert.deepEqual([isMoment(fields, { op: 'max', field: 'at' }), isMoment(fields, { op: 'unique', field: 'at' }), isMoment(fields, { op: 'max', field: 'took_ms' })], [true, false, false])
  assert.deepEqual(decodeComputed(encodeComputed(c)), c)
  for (const bad of ['', '{}', '["a"]', '["a","b","script"]', '[1,2,3]']) assert.equal(decodeComputed(bad), null)
  assert.deepEqual(wholeOf({ _source: { a: 1 }, fields: { speed: [2] } }), { a: 1, speed: [2] })
})

test('a formula as a measure', () => {
  const text = 'count(a: "x|y" or b: 50%7C) / count() * 100'
  const p: Panel = { ...EMPTY, kind: 'table', by: 'host', op: 'formula', field: text, more: [{ op: 'formula', field: text }, { op: 'avg', field: 'ms' }] }
  assert.deepEqual(decodePanel(encodePanel(p)), p)
  assert.equal(missing({ ...EMPTY, op: 'formula' }), 'Write the formula')
  // parts of a formula cannot be put on each other
  assert.equal(tidy({ ...p, kind: 'bars', more: [] }).by, '')
})

test('one field with different types of one family', () => {
  const of = (...types: string[]) => readFields({ fields: { a: Object.fromEntries(types.map(type => [type, { type, aggregatable: !/text/.test(type) }])) } })[0]!
  assert.deepEqual([['long', 'float'], ['long', 'integer'], ['unsigned_long', 'long'], ['keyword', 'constant_keyword', 'wildcard'], ['text', 'match_only_text'], ['date', 'date_nanos'], ['long', 'keyword'], ['date', 'long'], ['wildcard']].map(t => { const f = of(...t); return [f.type, f.exact] }),
    [['double', 'a'], ['long', 'a'], ['double', 'a'], ['keyword', 'a'], ['text', null], ['date', 'a'], ['mixed', null], ['mixed', null], ['wildcard', 'a']])
  assert.deepEqual(sortOf([of('long', 'float')], 'a'), { field: 'a', type: 'double', uneven: true })
  assert.deepEqual(sortOf([of('double')], 'a'), { field: 'a', type: 'double' })
})

test('a value for a filter is never more than JSON can say', () => {
  const field = (type: string): Field => ({ name: 'a', type, exact: 'a', nanos: false })
  assert.deepEqual([valueOf(field('long'), { key: 2n ** 60n }), valueOf(field('boolean'), { key: 1, key_as_string: 'true' }), valueOf(field('long'), { key: 5 }), valueOf(undefined, {})], ['1152921504606846976', true, 5, ''])
})

test('every percentile has a name', () => {
  assert.deepEqual([50, 90, 99.9].map(percent => measureName(opOf({ op: 'percentile', field: 'ms', percent }))), ['Median of ms', '90th percentile of ms', '99.9th percentile of ms'])
  assert.deepEqual([metricOf({ op: 'p90' as 'p95', field: 'ms' }), metricOf({ op: 'avg', field: 'ms' })], [{ op: 'percentile', field: 'ms', percent: 90 }, { op: 'avg', field: 'ms' }])
  assert.equal(opName('unheard'), 'unheard')
})

test('a place or a range has no most frequent values', () => {
  const caps = { fields: Object.fromEntries(['location:geo_point', 'area:geo_shape', 'hours:date_range', 'sizes:histogram', 'name:keyword', 'on:boolean', 'n:unsigned_long'].map(x => x.split(':')).map(([name, type]) => [name, { [type!]: { type: type!, aggregatable: true } }])) }
  const fields = readFields(caps)
  assert.deepEqual(fields.filter(f => f.exact).map(f => f.name), ['n', 'name', 'on'])
  const panels = suggest(fields, false)
  assert.ok(panels.some(p => p.kind === 'map' && p.by === 'location'))
  assert.ok(panels.every(p => p.kind === 'map' || !['location', 'area', 'hours', 'sizes'].includes(p.by || p.field)), JSON.stringify(panels))
  assert.ok(panels.some(p => p.kind === 'top' && p.by === 'name'))
})

test('a panel says what does not fit it', () => {
  assert.equal(missing({ ...EMPTY, kind: 'text', text: 'a'.repeat(12_345) }), 'The text is too long: 12,345 of 10,000 letters')
  assert.equal(missing({ ...EMPTY, kind: 'text', text: 'a'.repeat(WORDS) }), '')
  for (const kind of ['line', 'bars'] as const) assert.deepEqual([missing({ ...EMPTY, kind }, false), missing({ ...EMPTY, kind }, true)], ['These documents have no time', ''])
  const heat: Panel = { ...EMPTY, kind: 'heat', by: 'a' }
  assert.deepEqual([missing(heat, false), missing({ ...heat, and: 'b' }, false), missing(EMPTY, false)], ['These documents have no time', '', ''])
})

test('parts below zero go down from zero', () => {
  const parts = (...v: (number | null)[]) => pile(v).map(p => [p.at, p.from, p.to, p.last])
  assert.deepEqual(parts(3, -2), [[0, 0, 3, true], [1, 0, -2, true]])
  assert.deepEqual(parts(-1, 4, null, 0, -2, 1), [[1, 0, 4, false], [5, 4, 5, true], [0, 0, -1, false], [4, -1, -3, true]])
  assert.deepEqual(parts(null, 0), [])
})

test('the scale of a heat map', () => {
  assert.deepEqual([scaleOf([5, 9], false), scaleOf([-5, 9], false), scaleOf([1.7e12, 1.8e12], true)], [[0, 9], [-5, 9], [1.7e12, 1.8e12]])
})

test('no number is not zero in the bars of ES|QL', () => {
  const columns = [{ name: 'host', type: 'keyword' }, { name: 'ms', type: 'double' }]
  const got = drawn({ columns, values: [['a', 2], ['b', null], ['c', 0]] })
  assert.deepEqual(got?.kind === 'bars' && got.bars.map(b => b.n), [2, null, 0])
  assert.equal(drawn({ columns, values: [['a', null], ['b', null]] }), null)
})

test('a formula of a large whole number stays in the address', () => {
  const made = { name: 'big', formula: 'n * 2', type: 'double', zone: '', from: [['n', 'unsigned'], ['d', 'date']] } as Parameters<typeof encodeComputed>[0]
  assert.deepEqual(decodeComputed(encodeComputed(made)), made)
})
