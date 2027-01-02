import type { Metric } from './api.ts'
import type { Field } from './fields.ts'

export type Op = 'count' | 'avg' | 'sum' | 'min' | 'max' | 'unique' | 'p50' | 'p95' | 'p99' | 'formula'
export type Kind = 'number' | 'line' | 'bars' | 'top' | 'pie' | 'heat' | 'table' | 'map' | 'text'
/** What is counted or measured, and in which field. Of a formula `field` is what is written. */
export type Measure = { op: Op; field: string }
/** The time a panel is compared with: as long right before it, a day or a week before. */
export type Before = '' | 'same' | 'day' | 'week'
export type Rows = 5 | 10 | 25 | 50

export type Panel = {
  kind: Kind
  /** Empty: a name made from the rest. */
  title: string
  op: Op
  /** What is measured. Nothing when documents are counted. */
  field: string
  /** A line or a part of a bar for each of its most frequent values. Of a map: the field with the places. */
  by: string
  /** Searched within what the whole dashboard looks at. */
  query: string
  /** Quarters of the page. */
  width: 1 | 2 | 4
  /** A second field: the columns of a heat map (none: the time), or a second one that a table counts by. */
  and: string
  /** Further numbers of a table. */
  more: Measure[]
  rows: Rows
  /** Empty: the index of the dashboard. */
  index: string
  before: Before
  /** What a text panel says. */
  text: string
}

export const EMPTY: Panel = { kind: 'number', title: '', op: 'count', field: '', by: '', query: '', width: 1, and: '', more: [], rows: 10, index: '', before: '', text: '' }

export const KINDS: [Kind, string][] = [['number', 'Number'], ['line', 'Lines over time'], ['bars', 'Bars over time'], ['top', 'Most frequent values'],
  ['pie', 'Parts of the whole'], ['heat', 'Heat map'], ['table', 'Table'], ['map', 'Map'], ['text', 'Text']]
export const OPS: [Op, string][] = [
  ['count', 'Number of documents'], ['avg', 'Average'], ['sum', 'Sum'], ['min', 'Smallest'], ['max', 'Largest'], ['unique', 'Different values'],
  ['p50', 'Median'], ['p95', '95th percentile'], ['p99', '99th percentile'], ['formula', 'A formula'],
]

export const PANELS = 24
/** The lines or parts of bars in one chart: as many as there are colours that can be told apart. */
export const SERIES = 5
/** The rows and, for a second field, the columns of a heat map. */
export const HEAT = 12
/** The values of the second field in a table, for each of the first. */
export const WITHIN = 5
/** Further numbers in a table. */
export const MORE = 5
export const BEFORE: [Before, string][] = [['', 'nothing'], ['same', 'the same time right before'], ['day', 'a day before'], ['week', 'a week before']]
export const ROWS: Rows[] = [5, 10, 25, 50]

/** Parts of a bar are put on each other: that is only right for numbers that can be added. */
export const stacks = (p: { op: Op }) => p.op === 'count' || p.op === 'sum'

// An address keeps * and - as they are, and would make each bracket and quote of JSON three characters long.
const hide = (s: string) => s.replaceAll('-', '--').replaceAll('*', '-s')
const unhide = (s: string) => s.replace(/-([-s])/g, (_, c) => (c === 's' ? '*' : '-'))

export function encodePanel(p: Panel): string {
  const more = p.more.map(m => `${m.op}:${m.field.replaceAll('%', '%25').replaceAll('|', '%7C')}`).join('|')
  return [p.kind, p.op, p.field, p.by, String(p.width), p.query, p.title, p.and, more, p.rows === EMPTY.rows ? '' : String(p.rows), p.index, p.before, p.text]
    .map(hide).join('*').replace(/\*+$/, '')
}

export function decodePanel(text: string): Panel | null {
  const [kind, op, field = '', by = '', size, query = '', title = '', and = '', more = '', rows = '', index = '', before = '', words = ''] = text.split('*').map(unhide)
  const width = Number(size)
  // (a link may have been cut off)
  if (!KINDS.some(([k]) => k === kind) || !OPS.some(([o]) => o === op) || (width !== 1 && width !== 2 && width !== 4)) return null
  return tidy({
    kind: kind as Kind, op: op as Op, field, by, width, query, title, and, index, text: words,
    more: more.split('|').map(measure).filter(m => m !== null).slice(0, MORE),
    rows: ROWS.find(r => r === Number(rows)) ?? EMPTY.rows, before: BEFORE.find(([b]) => b === before)?.[0] ?? '',
  })
}

function measure(text: string): Measure | null {
  const at = text.indexOf(':')
  const op = OPS.find(([o]) => o === text.slice(0, at))?.[0]
  return op && at > 0 ? { op, field: op === 'count' ? '' : text.slice(at + 1).replaceAll('%7C', '|').replaceAll('%25', '%') } : null
}

export const overTime = (p: Panel) => p.kind === 'line' || p.kind === 'bars'

/** The longest text of a panel. */
export const WORDS = 10_000

/** Leaves out what does not go together. */
export function tidy(p: Panel): Panel {
  if (p.kind === 'text') return { ...EMPTY, kind: 'text', title: p.title, width: p.width, text: p.text.slice(0, WORDS) }
  const op = p.kind === 'pie' && !stacks(p) ? 'count' : p.op
  const field = op === 'count' ? '' : p.field
  const by = p.kind === 'number' || (p.kind === 'bars' && !stacks(p)) ? '' : p.by
  const table = p.kind === 'table'
  return {
    ...p, op, field, by, text: '', query: p.query.trim(),
    and: (table || p.kind === 'heat') && p.and !== by ? p.and : '',
    more: table ? p.more.filter(m => m.op === 'count' || m.field) : [],
    rows: table || p.kind === 'top' ? p.rows : EMPTY.rows,
    before: p.kind === 'number' || (overTime(p) && !by) ? p.before : '',
  }
}

/** What is still missing, or nothing. `time`: whether the documents have one. */
export function missing(p: Panel, time = true): string {
  if (p.kind === 'text') {
    if (p.text.length > WORDS) return `The text is too long: ${p.text.length.toLocaleString('en')} of ${WORDS.toLocaleString('en')} letters`
    return p.text.trim() ? '' : 'Write the text'
  }
  if (p.op !== 'count' && !p.field) return p.op === 'formula' ? 'Write the formula' : 'Choose the field to measure'
  if (p.kind === 'map' && !p.by) return 'Choose the field with the places'
  if (['top', 'pie', 'heat', 'table'].includes(p.kind) && !p.by) return 'Choose the field whose values are shown'
  if (!time && (overTime(p) || (p.kind === 'heat' && !p.and))) return 'These documents have no time'
  return ''
}

export function nameOf(p: Panel): string {
  if (p.title) return p.title
  if (p.kind === 'text') return ''
  return `${measureName(p)}${p.by ? ` by ${p.by}` : ''}${p.and ? ` and ${p.and}` : ''}${p.query ? `: ${p.query}` : ''}${p.index ? ` (${p.index})` : ''}`
}

export const measureName = (m: Measure) => (m.op === 'count' ? 'Documents' : m.op === 'formula' ? m.field : `${opName(m.op)} of ${m.field}`)

/** (the config file takes every percentile, and the lists here have only the usual ones) */
export const opName = (op: string) => OPS.find(([o]) => o === op)?.[1] ?? (/^p[\d.]+$/.test(op) ? `${op.slice(1)}th percentile` : op)

/** The measure a request of `metricOf` was made from. */
export const opOf = (m: Metric): Measure => ({ op: (m.percent !== undefined ? `p${m.percent}` : m.op) as Op, field: m.field ?? '' })

export function metricOf(p: Measure): Metric {
  if (p.op === 'count') return { op: 'count' }
  const percent = Number(/^p([\d.]+)$/.exec(p.op)?.[1] ?? NaN)
  return !Number.isNaN(percent) ? { op: 'percentile', field: p.field, percent } : { op: p.op, field: p.field }
}

const NUMBERS = /^(long|integer|short|byte|double|float|half_float|scaled_float|unsigned_long)$/
export const isNumber = (f: Field) => NUMBERS.test(f.type)

/** Whether what comes out is a moment. */
export const isMoment = (fields: Field[], m: Measure) => (m.op === 'min' || m.op === 'max') && fields.find(f => f.name === m.field)?.type === 'date'

/** The fields an operation can work with. */
export function measurable(fields: Field[], op: Op): Field[] {
  if (op === 'formula') return []
  if (op === 'unique') return fields.filter(f => f.exact)
  if (op === 'min' || op === 'max') return fields.filter(f => isNumber(f) || f.type === 'date')
  return fields.filter(isNumber)
}

export const isPlace = (f: Field) => f.type === 'geo_point'

/** A dashboard to begin with, from the fields there are. */
export function suggest(fields: Field[], time: boolean): Panel[] {
  const find = (...names: RegExp[]) => names.map(n => fields.find(f => f.exact && n.test(f.name))?.exact).find(Boolean) ?? ''
  const level = find(/^(log\.)?(level|severity|loglevel)$/i, /(^|\.)(status|response|status_code)$/i)
  const source = find(/^service(\.name)?$/i, /^(host|agent|app|application)(\.name)?$/i, /^kubernetes\..*name$/i) || (fields.find(f => f.exact && !isNumber(f) && !/^date/.test(f.type))?.exact ?? '')
  const ms = fields.find(f => isNumber(f) && /(took|duration|latency|elapsed|time|_ms$|bytes|size)/i.test(f.name))?.name ?? ''
  const p = (x: Partial<Panel>): Panel => ({ ...EMPTY, ...x })
  const out = [p({})]
  if (source) out.push(p({ op: 'unique', field: source }))
  if (ms) out.push(p({ op: 'p50', field: ms }), p({ op: 'p95', field: ms }))
  if (time) out.push(p({ kind: 'bars', by: level, width: 4 }))
  if (source) out.push(p({ kind: 'top', by: source, width: 2 }))
  if (ms && time) out.push(p({ kind: 'line', op: 'p95', field: ms, by: source, width: 2 }))
  else if (level) out.push(p({ kind: 'pie', by: level, width: 2 }))
  const place = fields.find(isPlace)?.name
  if (place) out.push(p({ kind: 'map', by: place, width: 4 }))
  return out
}

/** Round steps for an axis from 0 or below to `most`. */
export function ticks(least: number, most: number): number[] {
  if (most <= least) most = least + 1
  const span = most - least
  const rough = span / 3
  const ten = 10 ** Math.floor(Math.log10(rough))
  const by = [1, 2, 5, 10].map(n => n * ten).find(n => n >= rough)!
  const out = []
  for (let i = Math.floor(least / by); i * by < most + by * 0.999; i++) out.push(Number((i * by).toPrecision(12)))
  return out
}

/** The parts of a bar that are there: which one, from, to, and whether it is the outermost. What is below zero goes down from there. */
export function pile(values: (number | null)[]): { at: number; from: number; to: number; last: boolean }[] {
  const side = (sign: 1 | -1) => {
    const out: { at: number; from: number; to: number; last: boolean }[] = []
    let sum = 0
    values.forEach((v, at) => { if (v !== null && v * sign > 0) out.push({ at, from: sum, to: (sum += v), last: false }) })
    if (out.length) out[out.length - 1]!.last = true
    return out
  }
  return [...side(1), ...side(-1)]
}

/** The ends of the scale of a heat map. Numbers begin at 0, and moments at the first one: between 1970 and now all of them would look alike. */
export const scaleOf = (all: number[], date: boolean): [number, number] => [Math.min(...(date ? [] : [0]), ...all), Math.max(...all)]

/** 1234 as 1,234 and 12345678 as 12.3M. */
export function short(n: number): string {
  const size = Math.abs(n)
  if (size > 0 && size < 1e-4) return String(Number(n.toPrecision(2)))
  if (size >= 1e6) return new Intl.NumberFormat('en', { notation: 'compact', maximumFractionDigits: 1 }).format(n)
  return new Intl.NumberFormat('en', { maximumFractionDigits: size >= 100 ? 0 : size >= 1 ? 2 : 4 }).format(n)
}

/** Which colour each name has. A name keeps its colour when others come, go or overtake it. */
export function colours(kept: Map<string, number>, names: string[]): Map<string, number> {
  for (const name of names) {
    if (kept.has(name)) continue
    const used = new Set(kept.values())
    let free = Array.from({ length: SERIES }, (_, i) => i).find(i => !used.has(i))
    if (free === undefined) {
      const gone = [...kept.keys()].find(k => !names.includes(k))
      if (gone === undefined) break
      free = kept.get(gone)!
      kept.delete(gone)
    }
    kept.set(name, free)
  }
  return kept
}

/** How much a number has changed: "12% more", "3.4 times as many". Nothing when there is nothing to compare with. */
export function changed(now: number | null, before: number | null): string {
  if (now === null || before === null) return ''
  if (now === before) return 'the same'
  if (before <= 0 || now < 0) return ''
  const ratio = now / before
  if (ratio >= 10) return `${short(ratio)} times as much`
  const percent = Math.abs(ratio - 1) * 100
  return `${percent < 1 ? 'under 1' : Math.round(percent)}% ${now > before ? 'more' : 'less'}`
}
