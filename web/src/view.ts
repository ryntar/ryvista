import { COMPUTED, decodeComputed, encodeComputed, type Computed } from './computed.ts'
import { decodePanel, encodePanel, PANELS, type Panel } from './panels.ts'
import { decodeRange, encodeRange, type Range } from './time.ts'

/** An end of a range. A whole number with more digits than a program can count with stays a text. */
export type End = number | string | null

const LONG = /^-?\d{16,20}$/
/** What someone has written as an end. */
export function end(text: string): End {
  const t = text.trim().replace(/^\+/, '')
  if (t === '' || Number.isNaN(Number(t))) return null
  return LONG.test(t) && !Number.isSafeInteger(Number(t)) ? t : Number(t)
}
/** Whether the first one is larger than the second. */
export function larger(a: End, b: End): boolean {
  if (a === null || b === null) return false
  const whole = (x: End) => (typeof x === 'string' || Number.isInteger(x) ? BigInt(x!) : null)
  const [x, y] = [whole(a), whole(b)]
  return x !== null && y !== null ? x > y : Number(a) > Number(b)
}

export type Filter =
  | { op: 'is' | 'is_not'; field: string; value: string | number | boolean }
  | { op: 'one_of'; field: string; values: (string | number | boolean)[] }
  | { op: 'between'; field: string; from: End; to: End; /** `to` itself no longer belongs to it. */ below?: true }
  /** A part of a map. */
  | { op: 'within'; field: string; top: number; left: number; bottom: number; right: number }
  | { op: 'exists' | 'missing'; field: string }
  /** Messages of a kind, with * for what changes. `words`: the database keeps the words of the field, and not the whole. */
  | { op: 'like' | 'unlike'; field: string; pattern: string; words: boolean }

export type Page = 'search' | 'dashboard' | 'console' | 'overview' | 'esql' | 'alerts' | 'files' | 'manage'
const PAGES: Page[] = ['search', 'dashboard', 'console', 'overview', 'esql', 'alerts', 'files', 'manage']

/** All that is being looked at. It is kept in the address, so that a link shows the same to someone else. */
export type View = {
  page: Page
  db: string
  index: string
  query: string
  filters: Filter[]
  range: Range
  /** Empty: the one Ryvista finds. "-": none, the documents have no time. */
  timeField: string
  /** Empty: the usual ones. */
  columns: string[]
  /** By the values of this field. Empty: by time. */
  sort: string
  /** Or the smallest, when it is sorted by a field. */
  oldestFirst: boolean
  live: boolean
  /** Similar messages of this field together, instead of the documents. "-": the one Ryvista finds. */
  group: string
  /** The question of the page for ES|QL. */
  esql: string
  /** Of the dashboard. */
  panels: Panel[]
  /** The fields that can be chosen from above its panels. What is chosen is a filter as any other. */
  controls: string[]
  /** Fields that are worked out from the others. */
  computed: Computed[]
}

export const START: View = {
  page: 'search', db: '', index: '', query: '', filters: [], range: { last: 24 * 3_600_000 }, timeField: '', columns: [], sort: '', oldestFirst: false, live: false, group: '', esql: '', panels: [], controls: [], computed: [],
}

/** It stands behind a #, and so never reaches a server or its log. */
export function encodeView(v: View): string {
  const p = new URLSearchParams()
  const set = (k: string, text: string) => text && p.set(k, text)
  set('page', v.page === 'search' ? '' : v.page)
  set('db', v.db)
  set('index', v.index)
  set('q', v.query)
  for (const f of v.filters) p.append('f', JSON.stringify(parts(f)))
  set('time', encodeRange(v.range))
  set('by', v.timeField)
  for (const c of v.columns) p.append('c', c)
  set('sort', v.sort)
  set('order', v.oldestFirst ? 'oldest' : '')
  set('live', v.live ? '1' : '')
  set('group', v.group)
  set('ask', v.esql)
  for (const x of v.panels) p.append('p', encodePanel(x))
  for (const c of v.controls) p.append('o', c)
  for (const c of v.computed) p.append('x', encodeComputed(c))
  return `#${p}`
}

export function decodeView(hash: string): View {
  const p = new URLSearchParams(hash.replace(/^#/, ''))
  return {
    page: PAGES.find(x => x === p.get('page')) ?? 'search',
    db: p.get('db') ?? '',
    index: p.get('index') ?? '',
    query: p.get('q') ?? '',
    filters: p.getAll('f').map(filter).filter(f => f !== null),
    range: decodeRange(p.get('time') ?? '') ?? START.range,
    timeField: p.get('by') ?? '',
    columns: p.getAll('c').filter(Boolean),
    sort: p.get('sort') ?? '',
    oldestFirst: p.get('order') === 'oldest',
    live: p.get('live') === '1',
    group: p.get('group') ?? '',
    esql: p.get('ask') ?? '',
    panels: p.getAll('p').map(decodePanel).filter(x => x !== null).slice(0, PANELS),
    controls: [...new Set(p.getAll('o').filter(Boolean))].slice(0, CONTROLS),
    computed: p.getAll('x').map(decodeComputed).filter(x => x !== null).slice(0, COMPUTED),
  }
}

/** The most fields to choose from above a dashboard. */
export const CONTROLS = 8

const plain = (v: unknown): v is string | number | boolean => ['string', 'number', 'boolean'].includes(typeof v)

function filter(text: string): Filter | null {
  try {
    const [op, field, value, to, ...rest] = JSON.parse(text) as unknown[]
    if (typeof field !== 'string') return null
    if (op === 'exists' || op === 'missing') return { op, field }
    if ((op === 'is' || op === 'is_not') && plain(value)) return { op, field, value }
    if (op === 'one_of' && Array.isArray(value) && value.length && value.every(plain)) return { op, field, values: value }
    if ((op === 'like' || op === 'unlike') && typeof value === 'string' && typeof to === 'boolean') return { op, field, pattern: value, words: to }
    const edges = [value, to, ...rest]
    if (op === 'within' && edges.length === 4 && edges.every(x => typeof x === 'number')) return { op, field, top: edges[0]!, left: edges[1]!, bottom: edges[2]!, right: edges[3]! }
    const isEnd = (x: unknown): x is End => x === null || typeof x === 'number' || (typeof x === 'string' && LONG.test(x))
    if (op === 'between' && isEnd(value) && isEnd(to) && !(value === null && to === null)) return { op, field, from: value, to, ...(rest[0] === true && to !== null && { below: true as const }) }
  } catch { /* a link that was cut off */ }
  return null
}

function parts(f: Filter): unknown[] {
  const rest = 'pattern' in f ? [f.pattern, f.words] : 'value' in f ? [f.value] : 'values' in f ? [f.values] : 'from' in f ? [f.from, f.to, ...(f.below ? [true] : [])] : 'top' in f ? [f.top, f.left, f.bottom, f.right] : []
  return [f.op, f.field, ...rest]
}

const key = (f: Filter) => JSON.stringify(f)

/** Adds a filter; its opposite goes, and the same one is not added twice. */
export function withFilter(filters: Filter[], f: Filter): Filter[] {
  const opposite = { is: 'is_not', is_not: 'is', exists: 'missing', missing: 'exists', one_of: '', between: '', within: '', like: 'unlike', unlike: 'like' }[f.op]
  return [...filters.filter(x => key(x) !== key(f) && key(x) !== key({ ...f, op: opposite } as Filter)), f]
}

/** A filter in words: what comes before the name of the field, and after it. */
export function words(f: Filter): [string, string] {
  switch (f.op) {
    case 'is': return ['', `: ${f.value}`]
    case 'is_not': return ['not ', `: ${f.value}`]
    case 'one_of': return ['', `: ${f.values.join(' or ')}`]
    case 'between': return ['', f.to === null ? ` from ${f.from}` : f.from === null ? ` ${f.below ? 'below' : 'up to'} ${f.to}` : `: ${f.from} to ${f.below ? 'below ' : ''}${f.to}`]
    case 'within': return ['', ': a part of the map']
    // (a text is kept as its words: others may stand around them)
    case 'like': return ['', `${f.words ? ' with the words' : ' like'}: ${f.pattern}`]
    case 'unlike': return [f.words ? '' : 'not ', `${f.words ? ' without the words' : ' like'}: ${f.pattern}`]
    case 'exists': return ['with ', '']
    case 'missing': return ['without ', '']
  }
}
