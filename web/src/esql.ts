import type { Answer } from './api.ts'
import { show } from './fields.ts'
import { SERIES } from './panels.ts'

const NUMBERS = /^(long|integer|double|unsigned_long|counter_\w+)$/
const MOST = 1000

export type Drawn =
  /** `lines`: how many there would be. `measure`: what they show, when each is a value of `field`. */
  | { kind: 'time'; times: number[]; step: number; series: { name: string; values: (number | null)[] }[]; lines: number; measure?: string; field?: string }
  | { kind: 'bars'; field: string; measure: string; bars: { name: string; n: number | null }[] }

const number = (v: unknown) => (typeof v === 'number' ? v : typeof v === 'bigint' ? Number(v) : null)

/** The picture that fits a table by itself: numbers over time, or for some names. Nothing where none does. */
export function drawn({ columns = [], values = [] }: Answer): Drawn | null {
  const of = (test: (type: string) => boolean) => columns.flatMap((c, i) => (test(c.type) ? [i] : []))
  const dates = of(t => t === 'date' || t === 'date_nanos')
  const numbers = of(t => NUMBERS.test(t))
  const names = of(t => t === 'keyword' || t === 'text' || t === 'ip' || t === 'boolean' || t === 'version')
  if (values.length < 2 || !numbers.length || dates.length + numbers.length + names.length !== columns.length) return null
  if (dates.length === 1 && names.length < 2) return overTime(columns, values, dates[0]!, numbers, names[0])
  if (!dates.length && names.length === 1 && values.length <= 50) {
    const n = numbers[0]!
    const bars = values.map(v => ({ name: show(v[names[0]!]), n: number(v[n]) }))
    if (new Set(bars.map(b => b.name)).size === bars.length && bars.every(b => b.n === null || b.n >= 0) && bars.some(b => b.n !== null)) return { kind: 'bars', field: columns[names[0]!]!.name, measure: columns[n]!.name, bars }
  }
  return null
}

function overTime(columns: { name: string }[], rows: unknown[][], date: number, numbers: number[], name: number | undefined): Drawn | null {
  const at = rows.map(r => Date.parse(String(r[date]).replace(/(\.\d{3})\d+/, '$1')))
  if (at.some(Number.isNaN)) return null
  const all = [...new Set(at)].sort((a, b) => a - b)
  const gaps = all.slice(1).map((t, i) => t - all[i]!)
  const step = Math.min(...gaps)
  // (months are not all as long, and single documents stand at any moment: neither is a row of equal bars)
  if (!gaps.length || gaps.some(g => g % step) || (all.at(-1)! - all[0]!) / step > MOST) return null
  const times: number[] = []
  for (let t = all[0]!; t <= all.at(-1)!; t += step) times.push(t)
  const lines = new Map<string, (number | null)[]>()
  const put = (line: string, t: number, v: unknown) => {
    const values = lines.get(line) ?? times.map(() => null)
    lines.set(line, values)
    const i = (t - times[0]!) / step
    if (values[i] !== null) return false
    values[i] = number(v)
    return true
  }
  const ok = rows.every((r, i) => (name === undefined ? numbers.every(n => put(columns[n]!.name, at[i]!, r[n])) : put(show(r[name]), at[i]!, r[numbers[0]!])))
  if (!ok) return null
  const sum = (v: (number | null)[]) => v.reduce<number>((s, x) => s + (x ?? 0), 0)
  const series = [...lines].map(([name, values]) => ({ name, values }))
  if (name !== undefined) series.sort((a, b) => sum(b.values) - sum(a.values))
  return { kind: 'time', times, step, series: series.slice(0, SERIES), lines: series.length, ...(name !== undefined && { measure: columns[numbers[0]!]!.name, field: columns[name]!.name }) }
}

/** Whether a question makes its rows itself, and so has no time to ask for. */
export const without = (query: string) => /^\s*(ROW|SHOW)\s/i.test(query)

/** The indices a question is about. Empty: none, or nobody can tell. */
export function indexOf(query: string): string {
  const plain = query.replace(/"""[^]*?"""|"(?:\\.|[^"\\])*"|\/\/.*|\/\*[^]*?\*\//g, t => (t[0] === '/' ? ' ' : t))
  const found = /^\s*(?:SET\s(?:"""[^]*?"""|"(?:\\.|[^"\\])*"|[^";])*;\s*)*(?:FROM|TS)\s+([^|]+)/i.exec(plain)
  // (a question inside of it may be about others)
  return found && !found[1]!.includes('(') ? found[1]!.replace(/\s+METADATA\s[^]*$/i, '').replace(/["\s]/g, '') : ''
}

/** Rows in the order of a column. What is missing stands last in both directions. */
export function ordered(values: unknown[][], by: number, up: boolean): unknown[][] {
  const empty = (v: unknown) => v === null || v === undefined
  return [...values].sort((x, y) => {
    const [a, b] = [x[by], y[by]]
    if (empty(a) || empty(b)) return Number(empty(a)) - Number(empty(b))
    const way = (typeof a === 'number' || typeof a === 'bigint') && (typeof b === 'number' || typeof b === 'bigint') ? (a < b ? -1 : a > b ? 1 : 0) : show(a) < show(b) ? -1 : show(a) > show(b) ? 1 : 0
    return up ? way : -way
  })
}
