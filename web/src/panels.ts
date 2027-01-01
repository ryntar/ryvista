import type { Field } from './fields.ts'

export type Op = 'count' | 'avg' | 'sum' | 'min' | 'max' | 'unique' | 'p50' | 'p95' | 'p99'
export type Kind = 'number' | 'line' | 'bars' | 'top'

export type Panel = {
  kind: Kind
  /** Empty: a name made from the rest. */
  title: string
  op: Op
  /** What is measured. Nothing when documents are counted. */
  field: string
  /** A line or a part of a bar for each of its most frequent values. */
  by: string
  /** Searched within what the whole dashboard looks at. */
  query: string
  /** Quarters of the page. */
  width: 1 | 2 | 4
}

export const KINDS: [Kind, string][] = [['number', 'Number'], ['line', 'Lines over time'], ['bars', 'Bars over time'], ['top', 'Most frequent values']]
export const OPS: [Op, string][] = [
  ['count', 'Number of documents'], ['avg', 'Average'], ['sum', 'Sum'], ['min', 'Smallest'], ['max', 'Largest'], ['unique', 'Different values'],
  ['p50', 'Median'], ['p95', '95th percentile'], ['p99', '99th percentile'],
]

export const PANELS = 24
/** The lines or parts of bars in one chart: as many as there are colours that can be told apart. */
export const SERIES = 5
export const TOP = 10

/** Parts of a bar are put on each other: that is only right for numbers that can be added. */
export const stacks = (p: Panel) => p.op === 'count' || p.op === 'sum'

// An address keeps * and - as they are, and would make each bracket and quote of JSON three characters long.
const hide = (s: string) => s.replaceAll('-', '--').replaceAll('*', '-s')
const unhide = (s: string) => s.replace(/-([-s])/g, (_, c) => (c === 's' ? '*' : '-'))

export function encodePanel(p: Panel): string {
  return [p.kind, p.op, p.field, p.by, String(p.width), p.query, p.title].map(hide).join('*').replace(/\*+$/, '')
}

export function decodePanel(text: string): Panel | null {
  const [kind, op, field = '', by = '', size, query = '', title = ''] = text.split('*').map(unhide)
  const width = Number(size)
  // (a link may have been cut off)
  if (!KINDS.some(([k]) => k === kind) || !OPS.some(([o]) => o === op) || (width !== 1 && width !== 2 && width !== 4)) return null
  return tidy({ kind, op, field, by, width, query, title } as Panel)
}

/** Leaves out what does not go together. */
export function tidy(p: Panel): Panel {
  const field = p.op === 'count' ? '' : p.field
  const by = p.kind === 'number' || (p.kind === 'bars' && !stacks(p)) ? '' : p.by
  return { ...p, field, by }
}

/** What is still missing, or nothing. */
export function missing(p: Panel): string {
  if (p.op !== 'count' && !p.field) return 'Choose the field to measure'
  if (p.kind === 'top' && !p.by) return 'Choose the field whose values are shown'
  return ''
}

export function nameOf(p: Panel): string {
  if (p.title) return p.title
  const what = p.op === 'count' ? 'Documents' : `${OPS.find(([o]) => o === p.op)![1]} of ${p.field}`
  return `${what}${p.by ? ` by ${p.by}` : ''}${p.query ? `: ${p.query}` : ''}`
}

export function metricOf(p: Panel) {
  if (p.op === 'count') return { op: 'count' }
  const percent = { p50: 50, p95: 95, p99: 99 }[p.op as string]
  return percent ? { op: 'percentile', field: p.field, percent } : { op: p.op, field: p.field }
}

const NUMBERS = /^(long|integer|short|byte|double|float|half_float|scaled_float|unsigned_long)$/
export const isNumber = (f: Field) => NUMBERS.test(f.type)

/** The fields an operation can work with. */
export function measurable(fields: Field[], op: Op): Field[] {
  if (op === 'unique') return fields.filter(f => f.exact)
  if (op === 'min' || op === 'max') return fields.filter(f => isNumber(f) || f.type === 'date')
  return fields.filter(isNumber)
}

/** A dashboard to begin with, from the fields there are. */
export function suggest(fields: Field[], time: boolean): Panel[] {
  const find = (...names: RegExp[]) => names.map(n => fields.find(f => f.exact && n.test(f.name))?.exact).find(Boolean) ?? ''
  const level = find(/^(log\.)?(level|severity|loglevel)$/i, /(^|\.)(status|response|status_code)$/i)
  const source = find(/^service(\.name)?$/i, /^(host|agent|app|application)(\.name)?$/i, /^kubernetes\..*name$/i) || find(/.*/)
  const ms = fields.find(f => isNumber(f) && /(took|duration|latency|elapsed|time|_ms$|bytes|size)/i.test(f.name))?.name ?? ''
  const p = (x: Partial<Panel>): Panel => ({ kind: 'number', title: '', op: 'count', field: '', by: '', query: '', width: 1, ...x })
  const out = [p({})]
  if (source) out.push(p({ op: 'unique', field: source }))
  if (ms) out.push(p({ op: 'p50', field: ms }), p({ op: 'p95', field: ms }))
  if (time) out.push(p({ kind: 'bars', by: level, width: 4 }))
  if (source) out.push(p({ kind: 'top', by: source, width: 2 }))
  if (ms && time) out.push(p({ kind: 'line', op: 'p95', field: ms, by: source, width: 2 }))
  else if (level) out.push(p({ kind: 'top', by: level, width: 2 }))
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

/** 1234 as 1,234 and 12345678 as 12.3M. */
export function short(n: number): string {
  const size = Math.abs(n)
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
