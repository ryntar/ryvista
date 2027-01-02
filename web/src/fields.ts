import type { Sort } from './api.ts'
import { write } from './json.ts'

export type Field = {
  name: string
  type: string
  /** The field to ask for its most frequent values: itself, or the keyword beside a text. */
  exact: string | null
  nanos: boolean
  /** A whole number in some of the indices, and one with a fraction in others. */
  uneven?: true
  /** It is in no document, but worked out with a formula. */
  made?: true
}

export type Caps = { fields?: Record<string, Record<string, { type: string; aggregatable: boolean; metadata_field?: boolean }>> }

/** Types that are asked, measured and put in order alike, by the name of the one that stands for all. */
const FAMILIES: [string, Set<string>][] = [
  ['date', new Set(['date', 'date_nanos'])],
  ['long', new Set(['long', 'integer', 'short', 'byte'])],
  ['double', new Set(['long', 'integer', 'short', 'byte', 'unsigned_long', 'double', 'float', 'half_float', 'scaled_float'])],
  ['keyword', new Set(['keyword', 'constant_keyword', 'wildcard'])],
  ['text', new Set(['text', 'match_only_text'])],
]

/** Types whose values can be counted one by one. A place, a range or a histogram can be measured, but has no most frequent values. */
const COUNTED = /^(keyword|constant_keyword|wildcard|counted_keyword|flattened|boolean|ip|version|date|date_nanos|long|integer|short|byte|unsigned_long|double|float|half_float|scaled_float)$/

export function readFields(caps: Caps): Field[] {
  const all = caps.fields ?? {}
  // (every object has a `constructor`, and a field may be called so too)
  const at = (name: string) => (Object.hasOwn(all, name) ? all[name] : undefined)
  const out: Field[] = []
  for (const [name, types] of Object.entries(all)) {
    const kinds = Object.values(types).filter(t => t.type !== 'unmapped')
    if (!kinds.length || name.startsWith('_') || kinds.some(t => t.metadata_field || t.type === 'object' || t.type === 'nested')) continue
    const parent = name.includes('.') ? at(name.slice(0, name.lastIndexOf('.'))) : undefined
    // (message.keyword belongs to message)
    if (parent && !Object.values(parent).some(t => t.type === 'object' || t.type === 'nested')) continue
    const family = FAMILIES.find(([, all]) => kinds.every(t => all.has(t.type)))?.[0]
    const type = family === 'date' ? family : kinds.length === 1 ? kinds[0]!.type : family ?? 'mixed'
    const aggregatable = kinds.every(t => t.aggregatable) && COUNTED.test(type)
    const beside = Object.values(at(`${name}.keyword`) ?? {})
    const exact = aggregatable ? name : beside.length && beside.every(t => t.aggregatable) ? `${name}.keyword` : null
    out.push({ name, type, exact, nanos: kinds.some(t => t.type === 'date_nanos'), ...(kinds.length > 1 && type === 'double' && { uneven: true as const }) })
  }
  return out.sort((a, b) => (a.name < b.name ? -1 : 1))
}

/** What to sort by for a field: nothing when the database cannot. */
export function sortOf(fields: Field[], name: string): Sort | undefined {
  const f = fields.find(x => x.name === name)
  if (!f?.exact) return undefined
  return { field: f.exact, type: f.exact === f.name ? f.type : 'keyword', ...(f.nanos && { nanos: true }), ...(f.uneven && { uneven: true }) }
}

/** A value of a field, as the database counted it, for a filter: a boolean comes as 1 with "true" beside it, and a long number has to stay whole. */
export const valueOf = (field: Field | undefined, b: { key?: unknown; key_as_string?: string }): string | number | boolean =>
  (field?.type === 'boolean' ? b.key_as_string === 'true' : typeof b.key === 'bigint' ? String(b.key) : (b.key ?? '') as string | number)

const TIMES = ['@timestamp', 'timestamp', 'time', 'date', 'datetime', 'created_at', 'createdAt', 'created']

export function timeField(fields: Field[], wanted: string): Field | null {
  if (wanted === '-') return null
  const dates = fields.filter(f => f.type === 'date')
  for (const name of [wanted, ...TIMES]) {
    const found = dates.find(f => f.name === name)
    if (found) return found
  }
  return dates[0] ?? null
}

/** What a log is mostly read by, when nobody has chosen columns. */
export function usualColumns(fields: Field[]): string[] {
  const has = (names: string[]) => names.find(n => fields.some(f => f.name === n))
  const message = has(['message', 'msg', 'log.message', 'event.original'])
  if (!message) return []
  return [has(['level', 'log.level', 'severity', 'loglevel']), message].filter(x => x !== undefined)
}

export type Source = Record<string, unknown>

/** A document with the fields that were worked out for it. */
export const wholeOf = (h: { _source?: Source; fields?: Record<string, unknown[]> }): Source | undefined => (h.fields ? { ...h._source, ...h.fields } : h._source)

/** The values of a field in a document: through objects, lists of objects and names with a dot in them. */
export function valuesOf(source: unknown, name: string): unknown[] {
  if (Array.isArray(source)) return source.flatMap(s => valuesOf(s, name))
  if (source === null || typeof source !== 'object') return []
  const o = source as Source
  const out: unknown[] = Object.hasOwn(o, name) ? ([o[name]].flat(Infinity) as unknown[]).filter(v => v !== null && v !== undefined) : []
  for (let dot = name.indexOf('.'); dot > 0; dot = name.indexOf('.', dot + 1)) {
    const head = name.slice(0, dot)
    if (Object.hasOwn(o, head)) out.push(...valuesOf(o[head], name.slice(dot + 1)))
  }
  return out
}

/** A document as a list of fields with their values. `most`: so many fields, and values of a list, where the rest would not be shown. */
export function flatten(source: unknown, most = Infinity, prefix = '', out = new Map<string, unknown[]>()): Map<string, unknown[]> {
  if (Array.isArray(source)) for (const s of source.length > most ? source.slice(0, most) : source) flatten(s, most, prefix, out)
  else if (source !== null && typeof source === 'object') {
    for (const k in source) { if (out.size >= most) break; flatten((source as Source)[k], most, prefix ? `${prefix}.${k}` : k, out) }
  } else if (prefix) { const all = out.get(prefix); if (all) all.push(source); else out.set(prefix, [source]) }
  return out
}

export function show(v: unknown): string {
  return typeof v === 'string' ? v : write(v)
}
