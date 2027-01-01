import type { Sort } from './api.ts'
import { write } from './json.ts'

export type Field = {
  name: string
  type: string
  /** The field to ask for its most frequent values: itself, or the keyword beside a text. */
  exact: string | null
  nanos: boolean
}

type Caps = { fields?: Record<string, Record<string, { type: string; aggregatable: boolean; metadata_field?: boolean }>> }

const DATES = new Set(['date', 'date_nanos'])

export function readFields(caps: Caps): Field[] {
  const all = caps.fields ?? {}
  const out: Field[] = []
  for (const [name, types] of Object.entries(all)) {
    const kinds = Object.values(types).filter(t => t.type !== 'unmapped')
    if (!kinds.length || name.startsWith('_') || kinds.some(t => t.metadata_field || t.type === 'object' || t.type === 'nested')) continue
    const parent = name.includes('.') ? all[name.slice(0, name.lastIndexOf('.'))] : undefined
    // (message.keyword belongs to message)
    if (parent && !Object.values(parent).some(t => t.type === 'object' || t.type === 'nested')) continue
    const dates = kinds.every(t => DATES.has(t.type))
    const type = dates ? 'date' : kinds.length > 1 ? 'mixed' : kinds[0]!.type
    const aggregatable = kinds.every(t => t.aggregatable) && (dates || kinds.length === 1)
    const beside = Object.values(all[`${name}.keyword`] ?? {})
    const exact = aggregatable ? name : beside.length && beside.every(t => t.aggregatable) ? `${name}.keyword` : null
    out.push({ name, type, exact, nanos: kinds.some(t => t.type === 'date_nanos') })
  }
  return out.sort((a, b) => (a.name < b.name ? -1 : 1))
}

/** What to sort by for a field: nothing when the database cannot. */
export function sortOf(fields: Field[], name: string): Sort | undefined {
  const f = fields.find(x => x.name === name)
  if (!f?.exact) return undefined
  return { field: f.exact, type: f.exact === f.name ? f.type : 'keyword', ...(f.nanos && { nanos: true }) }
}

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

/** The values of a field in a document: through objects, lists of objects and names with a dot in them. */
/** A document with the fields that were worked out for it. */
export const wholeOf = (h: { _source?: Source; fields?: Record<string, unknown[]> }): Source | undefined => (h.fields ? { ...h._source, ...h.fields } : h._source)

export function valuesOf(source: unknown, name: string): unknown[] {
  if (Array.isArray(source)) return source.flatMap(s => valuesOf(s, name))
  if (source === null || typeof source !== 'object') return []
  const o = source as Source
  const out: unknown[] = name in o ? ([o[name]].flat(Infinity) as unknown[]).filter(v => v !== null && v !== undefined) : []
  for (let dot = name.indexOf('.'); dot > 0; dot = name.indexOf('.', dot + 1)) {
    const head = name.slice(0, dot)
    if (head in o) out.push(...valuesOf(o[head], name.slice(dot + 1)))
  }
  return out
}

/** A document as a list of fields with their values. */
export function flatten(source: unknown, prefix = '', out = new Map<string, unknown[]>()): Map<string, unknown[]> {
  if (Array.isArray(source)) for (const s of source) flatten(s, prefix, out)
  else if (source !== null && typeof source === 'object') {
    for (const [k, v] of Object.entries(source as Source)) flatten(v, prefix ? `${prefix}.${k}` : k, out)
  } else if (prefix) out.set(prefix, [...(out.get(prefix) ?? []), source])
  return out
}

export function show(v: unknown): string {
  return typeof v === 'string' ? v : write(v)
}
