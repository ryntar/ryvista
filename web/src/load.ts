import type { Caps } from './fields.ts'
import { parse } from './json.ts'

export type Shape = { kind: 'csv'; separator: string; head: boolean } | { kind: 'lines' } | { kind: 'array' } | { kind: 'text' }
export type Doc = Record<string, unknown>
/** As the program calls the types of the database. */
export type Type = 'keyword' | 'text' | 'long' | 'double' | 'boolean' | 'date' | 'ip' | 'geo_point'
export const TYPES: [Type, string][] = [['keyword', 'word, as it is'], ['text', 'text, found by its words'], ['long', 'whole number'], ['double', 'number'], ['boolean', 'true or false'], ['date', 'time'], ['ip', 'IP address'], ['geo_point', 'place on the map']]

// ---- what kind of file it is

/** Looks at the beginning of a file. */
export function shapeOf(start: string): Shape {
  const text = start.replace(/^\uFEFF/, '').trimStart()
  const lines = text.split(/\r?\n/).filter(l => l.trim()).slice(0, 20)
  const object = (l: string) => { try { const v = JSON.parse(l) as unknown; return typeof v === 'object' && v !== null && !Array.isArray(v) } catch { return false } }
  if (text.startsWith('[') && /^\[\s*(\{|\]|$)/.test(text)) return { kind: 'array' }
  if (text.startsWith('{')) return lines.length > 0 && object(lines[0]!) ? { kind: 'lines' } : { kind: 'array' }
  let best: { separator: string; n: number } | null = null
  for (const separator of [',', ';', '\t', '|']) {
    const rows = [...new Csv(separator).take(`${lines.join('\n')}\n`)]
    // (the last of the 20 may have been cut off, and a table may have a broken row)
    const n = rows[0]?.length ?? 0
    const whole = rows.slice(0, Math.max(2, rows.length - 1))
    if (n > 1 && rows.length > 1 && whole.filter(r => r.length === n).length >= whole.length * 0.9 && n > (best?.n ?? 1)) best = { separator, n }
  }
  // (a log line with one comma in each is no table)
  return !best || ACCESS.test(lines[0]!) || (stampOf(lines[0]!) && best.n < 3) ? { kind: 'text' } : csv(best.separator, lines)
}

function csv(separator: string, lines: string[]): Shape {
  const [first = [], ...rest] = [...new Csv(separator).take(`${lines.join('\n')}\n`)]
  // names are all there, all different, and none of them is a number or a time
  const names = first.every(c => c.trim() && !isNumber(c) && dateOf(c) === null) && new Set(first).size === first.length && rest.length > 0
  return { kind: 'csv', separator, head: names }
}

// ---- reading it, piece by piece

/** The longest value of a table. A quote that nobody closed would take the rest of the file. */
const CELL = 1 << 20

/** Rows of a table with quotes, over the ends of the pieces it comes in. */
export class Csv {
  private row: string[] = []
  private cell = ''
  private state: 'plain' | 'quoted' | 'after' = 'plain'
  private line = 1
  private from = 0
  private readonly separator: string
  constructor(separator: string) { this.separator = separator }

  * take(text: string): Generator<string[]> {
    for (let i = 0; i < text.length; i++) {
      const c = text[i]!
      if (this.state === 'quoted') {
        if (c === '"') { this.state = 'after'; continue }
        const end = text.indexOf('"', i)
        const part = text.slice(i, end < 0 ? undefined : end)
        for (let n = part.indexOf('\n'); n >= 0; n = part.indexOf('\n', n + 1)) this.line++
        this.cell += part
        if (this.cell.length > CELL) throw new Error(`The quote in line ${this.from} is not closed within a million letters. Nothing from there on was read.`)
        i = (end < 0 ? text.length : end) - 1
      } else if (c === '"' && (this.state === 'after' || this.cell === '')) {
        if (this.state === 'after') this.cell += '"'; else this.from = this.line
        this.state = 'quoted'
      } else if (c === this.separator) { this.row.push(this.cell); this.cell = ''; this.state = 'plain' }
      else if (c === '\n') { yield* this.end(); this.line++ }
      else { this.cell += c; this.state = 'plain' }
    }
  }

  /** The line of a quote that is not closed so far. */
  get open() { return this.state === 'quoted' ? this.from : 0 }

  * end(): Generator<string[]> {
    const last = this.state === 'after' || !this.cell.endsWith('\r') ? this.cell : this.cell.slice(0, -1)
    const row = [...this.row, last]
    this.row = []; this.cell = ''; this.state = 'plain'
    if (row.length > 1 || row[0]) yield row
  }
}

/** The objects of a JSON array, or objects one after another, without having all of it in memory. */
class Objects {
  private text = ''
  private depth = 0
  private quoted = false
  private escaped = false
  private at = 0
  /** What stands between the objects, and is none. */
  private stray = '';

  /** Objects, and what is there beside them. */
  * take(text: string): Generator<string> {
    this.text += text
    let begin = this.depth > 0 ? 0 : -1
    for (; this.at < this.text.length; this.at++) {
      const c = this.text[this.at]!
      if (this.quoted) {
        if (this.escaped) this.escaped = false
        else if (c === '\\') this.escaped = true
        else if (c === '"') this.quoted = false
        if (!this.depth && this.stray.length < 120) this.stray += c
      } else if (c === '{') { if (this.depth++ === 0) { yield* this.left(); begin = this.at } }
      else if (!this.depth) {
        if (/[,[\]]/.test(c)) yield* this.left()
        else if (!/\s/.test(c) && this.stray.length < 120) this.stray += c
        this.quoted = c === '"'
      } else if (c === '"') this.quoted = true
      else if (c === '}' && this.depth > 0 && --this.depth === 0) { yield this.text.slice(begin, this.at + 1); begin = -1 }
    }
    this.text = begin < 0 ? '' : this.text.slice(begin)
    this.at = this.text.length
  }

  * left(): Generator<string> { if (this.stray) yield this.stray; this.stray = '' }

  get open() { return this.depth > 0 }
}

/** A record, or what could not be read as one. */
export type Read = { doc: Doc } | { bad: string }

/** The records of a file. `pieces` is its text in parts of any length. */
export async function* records(pieces: AsyncIterable<string>, shape: Shape): AsyncGenerator<Read> {
  let first = true
  const begin = (text: string) => { if (first && text) { first = false; return text.replace(/^\uFEFF/, '') } return text }
  const object = (text: string): Read => {
    try {
      const v = parse(text)
      if (typeof v === 'object' && v !== null && !Array.isArray(v)) return { doc: v as Doc }
    } catch { /* told below */ }
    return { bad: text.slice(0, 120) }
  }
  if (shape.kind === 'csv') {
    const rows = new Csv(shape.separator)
    let names: string[] | null = null
    const read = function* (all: Iterable<string[]>): Generator<Read> {
      for (const row of all) {
        if (!names) {
          names = shape.head ? namesOf(row) : row.map((_, i) => `column_${i + 1}`)
          if (shape.head) continue
        }
        if (row.length > names.length) { yield { bad: row.join(shape.separator).slice(0, 120) }; continue }
        yield { doc: Object.fromEntries(row.map((c, i) => [names![i]!, c] as const).filter(([, c]) => c !== '')) }
      }
    }
    for await (const p of pieces) yield* read(rows.take(begin(p)))
    if (rows.open) yield { bad: `The quote in line ${rows.open} is never closed. Nothing from there on was read.` }
    else yield* read(rows.end())
    return
  }
  if (shape.kind === 'array') {
    const all = new Objects()
    for await (const p of pieces) for (const text of all.take(begin(p))) yield object(text)
    for (const text of all.left()) yield object(text)
    if (all.open) yield { bad: 'The file ends in the middle of a document' }
    return
  }
  const logs = shape.kind === 'text' ? new Logs() : null
  let rest = ''
  const line = function* (l: string): Generator<Read> {
    if (logs) yield* logs.take(l.replace(/\r$/, '').replace(COLOURS, ''))
    else if (l.trim()) yield object(l)
  }
  for await (const p of pieces) {
    const lines = (rest + begin(p)).split('\n')
    rest = lines.pop()!
    for (const l of lines) yield* line(l)
  }
  if (rest) yield* line(rest)
  if (logs) yield* logs.end()
}

/** Names of columns as the database takes them: a point would make objects, and each name is there once. */
export function namesOf(row: string[]): string[] {
  const used = new Set<string>()
  return row.map((c, i) => {
    const plain = c.trim().replace(/[\s.]+/g, '_').replace(/^_+/, '') || `column_${i + 1}`
    let name = plain
    for (let n = 2; used.has(name); n++) name = `${plain}_${n}`
    used.add(name)
    return name
  })
}

// ---- lines of logs (src/lines.rs does the same for files that are followed)

/** What a terminal makes colours of. */
const COLOURS = /\x1b\[[\d;]*[A-Za-z]?/g

const ACCESS = /^(\S+) \S+ (\S+) \[([^\]]+)\] "(?:([A-Z]+) (\S+)(?: (HTTP\/[\d.]+))?|[^"]*)" (\d{3}) (\d+|-)(?: "([^"]*)" "([^"]*)")?/
const LEVEL = /\b(TRACE|DEBUG|INFO|NOTICE|WARN|WARNING|ERROR|ERR|CRITICAL|FATAL|PANIC)\b|(?:\blevel="?|\[)(trace|debug|info|notice|warn|warning|error|err|critical|fatal|panic)\b/

/** Log lines as documents. A line that begins with a space, or has no time where others do, belongs to the one before: so a stack trace stays whole. */
class Logs {
  private last: Doc | null = null
  private timed = false;

  * take(line: string): Generator<Read> {
    const access = ACCESS.exec(line)
    const at = access ? dateOf(access[3]!) : null
    if (access && at) {
      yield* this.end()
      const [, ip, user, , method, path, , status, size, from, agent] = access
      const doc: Doc = { '@timestamp': at, message: line, ...(isIp(ip!) ? { client_ip: ip } : { client: ip }), status, ...(method && { method, path }), ...(size !== '-' && { bytes: size }), ...(user !== '-' && { user }), ...(from && from !== '-' && { referrer: from }), ...(agent && agent !== '-' && { user_agent: agent }) }
      yield { doc }
      return
    }
    const stamp = stampOf(line)
    if (this.last && (/^\s/.test(line) || line === '' || (!stamp && this.timed))) {
      const message = `${this.last.message as string}\n${line}`
      // (a file without an end to it must not become one document)
      if (message.length < 100_000) { this.last.message = message; return }
    }
    yield* this.end()
    if (!line.trim()) return
    if (stamp) this.timed = true
    const level = LEVEL.exec(line.slice(0, 200))
    this.last = { ...(stamp && { '@timestamp': stamp }), ...(level && { level: same(level[1] ?? level[2]!) }), message: line }
  }

  * end(): Generator<Read> {
    if (!this.last) return
    const doc = { ...this.last, message: (this.last.message as string).trimEnd() }
    this.last = null
    yield { doc }
  }
}

const same = (level: string) => { const l = level.toLowerCase(); return { warning: 'warn', err: 'error', critical: 'fatal', panic: 'fatal' }[l] ?? l }

// ---- types and times

const isNumber = (s: string) => /^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$/.test(s.trim())
const MONTHS = ['jan', 'feb', 'mar', 'apr', 'may', 'jun', 'jul', 'aug', 'sep', 'oct', 'nov', 'dec']

/** The time at the beginning of a log line. */
function stampOf(line: string): string | null {
  const m = /^(?:(?:time|ts|timestamp)=)?[[("]?(\d{4}[-/]\d\d[-/]\d\d[T ]\d\d:\d\d(?::\d\d(?:[.,]\d{1,9})?)?(?: ?(?:Z|UTC|GMT)(?![A-Za-z\d])| ?[+-]\d\d:?\d\d|[+-]\d\d(?!\d))?|[A-Z][a-z]{2} [ \d]\d \d\d:\d\d:\d\d|\d{10}(?:\.\d+|\d{3})?(?=\s))/.exec(line)
  return m && dateOf(m[1]!)
}

const local = (y: number, mo: number, d: number, h: number, mi: number, s: number, ms: number, rest: string) => {
  // (a year below 100 would be taken for one of the 20th century)
  const at = new Date(2000, 0, 1, h, mi, s, ms)
  at.setFullYear(y, mo - 1, d)
  return at.getMonth() === mo - 1 && at.getDate() === d && h < 24 && mi < 60 && s < 61 ? at.toISOString().replace('Z', `${rest}Z`) : null
}

/** A time as the database takes it, or nothing. Without a zone it is a time of this computer. */
export function dateOf(text: string): string | null {
  const t = text.trim()
  let m = /^(\d{4})[-/](\d\d?)[-/](\d\d?)(?:[T ](\d\d?):(\d\d)(?::(\d\d)(?:[.,](\d{1,9}))?)?(?: ?(Z|UTC|GMT|[+-]\d\d(?::?\d\d)?))?)?$/.exec(t)
  const zoned = (y: number, mo: number, d: number, h: number, mi: number, s: number, part: string, zone: string | undefined) => {
    const ms = Number(part.padEnd(3, '0').slice(0, 3))
    const rest = part.slice(3)
    if (!zone) return local(y, mo, d, h, mi, s, ms, rest)
    const at = new Date(Date.UTC(2000, 0, 1))
    at.setUTCFullYear(y, mo - 1, d)
    at.setUTCHours(h, mi, s, ms)
    if (at.getUTCMonth() !== mo - 1 || at.getUTCDate() !== d || h > 23 || mi > 59 || s > 60) return null
    const off = /^([+-])(\d\d):?(\d\d)?$/.exec(zone)
    // (no clock is further from UTC)
    if (off && (Number(off[2]) > 18 || Number(off[3] ?? 0) > 59)) return null
    const shift = off ? (off[1] === '-' ? -1 : 1) * (Number(off[2]) * 60 + Number(off[3] ?? 0)) * 60_000 : 0
    return new Date(at.getTime() - shift).toISOString().replace('Z', `${rest}Z`)
  }
  // (a day alone is that day everywhere)
  if (m) return zoned(+m[1]!, +m[2]!, +m[3]!, +(m[4] ?? 0), +(m[5] ?? 0), +(m[6] ?? 0), m[7] ?? '', m[4] ? m[8] : 'Z')
  m = /^(\d\d)\/([A-Z][a-z]{2})\/(\d{4}):(\d\d):(\d\d):(\d\d) ([+-]\d{4})$/.exec(t)
  if (m) { const mo = MONTHS.indexOf(m[2]!.toLowerCase()); return mo < 0 ? null : zoned(+m[3]!, mo + 1, +m[1]!, +m[4]!, +m[5]!, +m[6]!, '', m[7]) }
  m = /^([A-Z][a-z]{2}) ([ \d]\d) (\d\d):(\d\d):(\d\d)$/.exec(t)
  if (m) {
    const mo = MONTHS.indexOf(m[1]!.toLowerCase())
    if (mo < 0) return null
    // (these have no year: it is the last one in which this is not in the future, and for 29 February that may be long ago)
    const now = new Date()
    for (let back = 0; back <= 8; back++) {
      const at = local(now.getFullYear() - back, mo + 1, +m[2]!, +m[3]!, +m[4]!, +m[5]!, 0, '')
      if (at && Date.parse(at) <= now.getTime() + 86_400_000) return at
    }
    return null
  }
  m = /^(\d{10})(?:\.(\d{1,6}))?$/.exec(t)
  if (m) return new Date(Number(m[1]) * 1000 + Number((m[2] ?? '').padEnd(3, '0').slice(0, 3))).toISOString()
  return /^\d{13}$/.test(t) ? new Date(Number(t)).toISOString() : null
}

/** (`10:11:12` and the number of a network card look nearly like an address) */
export function isIp(s: string): boolean {
  if (/^(\d{1,3}\.){3}\d{1,3}$/.test(s)) return s.split('.').every(p => Number(p) < 256)
  if (!/^[\da-f.]*:[\da-f:.]*$/i.test(s)) return false
  try { return !!new URL(`http://[${s}]`) } catch { return false }
}

/** A whole number the database can keep, to its last digit; or nothing. */
function whole(text: string): number | bigint | null {
  const t = text.trim()
  if (!/^[+-]?\d{1,19}$/.test(t)) return null
  const n = BigInt(t.replace(/^\+/, ''))
  if (BigInt.asIntN(64, n) !== n) return null
  return Number.isSafeInteger(Number(n)) ? Number(n) : n
}
const TIMELY = /(^|[_@.])(time|date|timestamp|ts|at|when|created|updated)([_.]|$)|time$|date$/i

/** What the values of a field are, looked at all together. */
export function typeOf(name: string, values: unknown[]): Type | null {
  const all = values.flat(3).filter(v => v !== null && v !== undefined && v !== '')
  if (!all.length) return null
  const texts = all.map(String)
  const every = (f: (s: string) => boolean) => texts.every(f)
  if (all.every(v => typeof v === 'object')) return all.every(v => { const o = v as Doc; return Object.keys(o).length === 2 && typeof o.lat === 'number' && typeof o.lon === 'number' }) ? 'geo_point' : null
  if (all.some(v => typeof v === 'object')) return null
  if (every(s => /^(true|false)$/.test(s))) return 'boolean'
  // (ten digits may be a time or a number of something: the name decides)
  const digits = every(isNumber)
  if (every(s => dateOf(s) !== null) && (!digits || TIMELY.test(name))) return 'date'
  // (numbers that begin with 0 are numbers of houses, phones and the like)
  if (digits && !texts.some(s => /^[+-]?0\d/.test(s))) {
    if (every(s => whole(s) !== null)) return 'long'
    // (the name of something in more digits than a number can have: a double would lose the last ones)
    return all.every(v => typeof v !== 'number' && /^\s*[+-]?\d+\s*$/.test(String(v))) ? 'keyword' : 'double'
  }
  if (every(isIp)) return 'ip'
  const long = texts.reduce((n, s) => n + s.length, 0) / texts.length
  return long > 60 || /^(message|msg|text|body|description|comment|title|content)$/i.test(name) || texts.some(s => s.length > 250) ? 'text' : 'keyword'
}

/** The fields at the top of the documents. What is inside objects the database finds out itself. */
export function typesOf(docs: Doc[]): [string, Type][] {
  const all = new Map<string, unknown[]>()
  for (const d of docs) for (const [k, v] of Object.entries(d)) { const a = all.get(k); if (a) a.push(v); else all.set(k, [v]) }
  return [...all].map(([name, values]) => [name, typeOf(name, values)] as const).filter((x): x is [string, Type] => x[1] !== null)
}

/** How the times of an index are written, where that was said. */
export type Formats = Record<string, { mappings?: Record<string, { mapping?: Record<string, { format?: string }> }> }>

const WHOLE = new Set(['long', 'integer', 'short', 'byte', 'unsigned_long'])
const BROKEN = new Set(['double', 'float', 'half_float', 'scaled_float'])

/** What values of the fields of an index have to be. What it keeps as words, or in a way of its own, is sent as it is written: a `keyword` here. */
export function kept(caps: Caps, formats: Formats = {}): Map<string, Type> {
  const own = new Set<string>()
  for (const i of Object.values(formats)) for (const [name, f] of Object.entries(i.mappings ?? {})) {
    if (Object.values(f.mapping ?? {}).some(m => m.format && !/date_(optional_)?time/.test(m.format))) own.add(name)
  }
  const out = new Map<string, Type>()
  for (const [name, types] of Object.entries(caps.fields ?? {})) {
    const kinds = Object.values(types).map(t => t.type).filter(t => t !== 'unmapped')
    if (!kinds.length || kinds.every(t => t === 'object' || t === 'nested')) continue
    const every = (f: (t: string) => boolean) => kinds.every(f)
    out.set(name, every(t => WHOLE.has(t)) ? 'long' : every(t => WHOLE.has(t) || BROKEN.has(t)) ? 'double' : every(t => /^date(_nanos)?$/.test(t)) && !own.has(name) ? 'date' : every(t => t === 'boolean') ? 'boolean' : 'keyword')
  }
  return out
}

/** The values inside objects, by their paths. */
function* within(v: unknown, path: string): Generator<[string, unknown]> {
  if (Array.isArray(v)) for (const x of v) yield* within(x, path)
  else if (typeof v === 'object' && v !== null) for (const [k, x] of Object.entries(v)) yield* within(x, `${path}.${k}`)
  else yield [path, v]
}

/**
 * The types documents are made ready for, and the fields that have to be made before the first one comes: the database
 * would take the type of a field from its first value, and for 10 that is a whole number, whatever comes after it.
 * `guessed`: of the fields at the top, `''` for those that are left out. `own`: what the index has already.
 */
export function planned(guessed: Map<string, Type | ''>, docs: Doc[], own = new Map<string, Type>()): { types: Map<string, Type | ''>; fields: [string, Type][] } {
  const inside = new Map<string, unknown[]>()
  for (const d of docs) for (const [k, v] of Object.entries(d)) {
    if (typeof v !== 'object' || v === null || guessed.has(k)) continue
    for (const [path, x] of within(v, k)) if (path !== k) { const a = inside.get(path); if (a) a.push(x); else inside.set(path, [x]) }
  }
  const types = new Map(guessed)
  for (const [path, values] of inside) { const t = typeOf(path, values); if (t === 'double' || t === 'date') types.set(path, t) }
  for (const [name, t] of own) if (types.get(name) !== '') types.set(name, t)
  const fields: [string, Type][] = []
  for (const [name, t] of [...types]) {
    if (t === '' || own.has(name)) continue
    const parts = name.split('.')
    if (parts.length === 1) { fields.push([name, t]); continue }
    // (with a point in its name it is a part of an object, and that cannot be a value as well)
    if (t !== 'double') continue
    if (parts.some((_, i) => i && types.has(parts.slice(0, i).join('.')))) types.delete(name)
    else fields.push([name, t])
  }
  return { types, fields }
}

/** Whether something would be lost of a number that is kept as a whole one. */
function broken(x: unknown): boolean {
  const t = String(x).trim()
  return typeof x !== 'bigint' && isNumber(t) && (/^[+-]?\d*\.?\d*$/.test(t) ? /\.\d*[1-9]/.test(t) : !Number.isInteger(Number(t)))
}

/**
 * A document as it is sent: times in the form the database reads, and the words of a table as the numbers they are. Or why
 * it cannot be sent: the database would take 2.75 for a whole number, and count with 2 without a word.
 * A number in a field nobody knew makes it known: the database takes its type from the first one too.
 */
export function ready(doc: Doc, types: Map<string, Type | ''>): { doc: Doc } | { bad: string; field: string } {
  let bad: { bad: string; field: string } | undefined
  const one = (x: unknown, path: string): unknown => {
    if (Array.isArray(x)) return x.map(v => one(v, path))
    let type = types.get(path)
    if (!type && typeof x === 'object' && x !== null) return of(x as Doc, `${path}.`)
    if (type === undefined && (typeof x === 'number' || typeof x === 'bigint')) types.set(path, type = broken(x) ? 'double' : 'long')
    if (type === 'long' && (typeof x === 'number' || typeof x === 'string') && broken(x)) bad ??= { bad: `${path}: ${x} is no whole number`, field: path }
    if (typeof x === 'string' && type === 'long') return whole(x) ?? x
    if (typeof x === 'string' && type === 'double' && isNumber(x)) return Number(x)
    if (typeof x === 'string' && type === 'boolean' && /^(true|false)$/.test(x)) return x === 'true'
    if (type === 'date' && (typeof x === 'string' || typeof x === 'number')) return dateOf(String(x)) ?? x
    return x
  }
  const of = (o: Doc, path: string): Doc => Object.fromEntries(Object.entries(o).filter(([k]) => path || types.get(k) !== '').map(([k, v]) => [k, one(v, path + k)]))
  const out = of(doc, '')
  return bad ?? { doc: out }
}

/** How the letters of a file may be written. */
export const ENCODINGS: [string, string][] = [['utf-8', 'UTF-8'], ['utf-16le', 'UTF-16'], ['utf-16be', 'UTF-16, big end first'], ['windows-1251', 'Windows Cyrillic'], ['koi8-r', 'KOI8-R'], ['ibm866', 'DOS Cyrillic'], ['windows-1252', 'Windows Western'], ['windows-1250', 'Windows Central European'], ['windows-1254', 'Windows Turkish'], ['gb18030', 'Chinese, simplified'], ['big5', 'Chinese, traditional'], ['shift_jis', 'Japanese'], ['euc-kr', 'Korean']]
/** What stands for a letter that could not be read. */
export const UNREAD = '\uFFFD'

/** Finds out from the beginning how the letters are written. What is no UTF-8 is a guess, for someone to look at. */
export async function encodingOf(file: Blob, name: string): Promise<string> {
  const utf8 = new TextDecoder('utf-8', { fatal: true })
  let read = 0
  let is = 'utf-8'
  const high: number[] = []
  for await (const p of pieces(bytesOf(file, name, () => {}))) {
    if (!read && p[0] === 0xFF && p[1] === 0xFE) return 'utf-16le'
    if (!read && p[0] === 0xFE && p[1] === 0xFF) return 'utf-16be'
    try { if (is) utf8.decode(p, { stream: true }) } catch { is = '' }
    for (let i = 0; i < p.length; i++) if (p[i]! > 127) high.push(read + i)
    read += p.length
    if (read >= 512 << 10) break
  }
  if (is) return is
  // (of the languages in Latin letters few have two of their own beside each other. In the others nearly all are)
  const beside = high.filter((at, i) => high[i - 1] === at - 1).length
  return beside > high.length / 2 ? 'windows-1251' : 'windows-1252'
}

/** The bytes of a file, unpacked. `onBytes`: how many of the file itself were read. */
function bytesOf(file: Blob, name: string, onBytes: (n: number) => void): ReadableStream<Uint8Array<ArrayBuffer>> {
  let read = 0
  const counted = new TransformStream<Uint8Array<ArrayBuffer>, Uint8Array<ArrayBuffer>>({ transform(piece, out) { read += piece.length; onBytes(read); out.enqueue(piece) } })
  const bytes = file.stream().pipeThrough(counted)
  return /\.gz$/i.test(name) ? bytes.pipeThrough(new DecompressionStream('gzip')) : bytes
}

/** The text of a file, also of one that was packed with gzip. */
export const textOf = (file: Blob, name: string, onBytes: (n: number) => void = () => {}, encoding = 'utf-8') => pieces(bytesOf(file, name, onBytes).pipeThrough(new TextDecoderStream(encoding)))

async function* pieces<T>(stream: ReadableStream<T>): AsyncGenerator<T> {
  const reader = stream.getReader()
  try {
    for (;;) {
      const { done, value } = await reader.read()
      if (done) return
      yield value
    }
  } finally { void reader.cancel().catch(() => {}) }
}
