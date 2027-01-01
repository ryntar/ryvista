import { decodePanel, encodePanel, PANELS, type Panel } from './panels.ts'
import { decodeRange, encodeRange, type Range } from './time.ts'

export type Filter =
  | { op: 'is' | 'is_not'; field: string; value: string | number | boolean }
  | { op: 'exists' | 'missing'; field: string }

export type Page = 'search' | 'dashboard' | 'console' | 'overview'
const PAGES: Page[] = ['search', 'dashboard', 'console', 'overview']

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
  oldestFirst: boolean
  live: boolean
  /** Of the dashboard. */
  panels: Panel[]
}

export const START: View = {
  page: 'search', db: '', index: '', query: '', filters: [], range: { last: 24 * 3_600_000 }, timeField: '', columns: [], oldestFirst: false, live: false, panels: [],
}

/** It stands behind a #, and so never reaches a server or its log. */
export function encodeView(v: View): string {
  const p = new URLSearchParams()
  const set = (k: string, text: string) => text && p.set(k, text)
  set('page', v.page === 'search' ? '' : v.page)
  set('db', v.db)
  set('index', v.index)
  set('q', v.query)
  for (const f of v.filters) p.append('f', JSON.stringify('value' in f ? [f.op, f.field, f.value] : [f.op, f.field]))
  set('time', encodeRange(v.range))
  set('by', v.timeField)
  for (const c of v.columns) p.append('c', c)
  set('order', v.oldestFirst ? 'oldest' : '')
  set('live', v.live ? '1' : '')
  for (const x of v.panels) p.append('p', encodePanel(x))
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
    oldestFirst: p.get('order') === 'oldest',
    live: p.get('live') === '1',
    panels: p.getAll('p').map(decodePanel).filter(x => x !== null).slice(0, PANELS),
  }
}

function filter(text: string): Filter | null {
  try {
    const [op, field, value] = JSON.parse(text) as unknown[]
    if (typeof field !== 'string') return null
    if (op === 'exists' || op === 'missing') return { op, field }
    if ((op === 'is' || op === 'is_not') && ['string', 'number', 'boolean'].includes(typeof value)) {
      return { op, field, value: value as string }
    }
  } catch { /* a link that was cut off */ }
  return null
}

const key = (f: Filter) => JSON.stringify(f)

/** Adds a filter; its opposite goes, and the same one is not added twice. */
export function withFilter(filters: Filter[], f: Filter): Filter[] {
  const opposite = { is: 'is_not', is_not: 'is', exists: 'missing', missing: 'exists' }[f.op]
  return [...filters.filter(x => key(x) !== key(f) && key(x) !== key({ ...f, op: opposite } as Filter)), f]
}
