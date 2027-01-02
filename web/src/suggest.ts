import type { Field } from './fields.ts'
import { isIp } from './load.ts'
import { isNumber } from './panels.ts'

/** What could be completed at the cursor: the name of a field, or a value of one. */
export type Wanted = { kind: 'field'; from: number; text: string } | { kind: 'value'; from: number; text: string; field: Field }

export function wantedAt(text: string, at: number, fields: Field[]): Wanted | null {
  const before = text.slice(0, at)
  // (within quotes there is nothing to complete, except the value they are around)
  const value = /(?:^|[\s(+\-!])([\p{L}\p{N}_.@-]+)\s?:(?:\s?|\s?\((?:[^()"]*\s)?)("?)([^\s"():<>=*[\]{}]*)$/u.exec(before)
  if (value && !/^(and|or|not)$/i.test(value[3]!)) {
    const field = fields.find(f => f.name === value[1])
    if (!field?.exact || field.type === 'date') return null
    return { kind: 'value', from: at - value[3]!.length - value[2]!.length, text: value[3]!, field }
  }
  if ((before.match(/"/g) ?? []).length % 2) return null
  const name = /(?:^|[\s(+\-!])([\p{L}\p{N}_.@][\p{L}\p{N}_.@-]*)$/u.exec(before)
  return name ? { kind: 'field', from: at - name[1]!.length, text: name[1]! } : null
}

/** Whether a name fits what was written: parts with a comma between them, * for anything, and without one any part of the name. */
export function fits(written: string): (name: string) => boolean {
  const all = written.toLowerCase().split(',').map(t => t.trim()).map(t => (t.includes('*') ? t : `*${t}*`).split(/\*+/))
  return name => {
    const low = name.toLowerCase()
    // (piece by piece from the left: a regular expression with many stars would try every way there is)
    return all.some(pieces => {
      const [first, last] = [pieces[0]!, pieces.at(-1)!]
      if (!low.startsWith(first) || low.length < first.length + last.length || !low.endsWith(last)) return false
      let at = first.length
      const end = low.length - last.length
      return pieces.slice(1, -1).every(p => { const found = low.indexOf(p, at); at = found + p.length; return found >= 0 && at <= end })
    })
  }
}

export function fieldsLike(fields: Field[], text: string): Field[] {
  const low = text.toLowerCase()
  const rank = (f: Field) => { const n = f.name.toLowerCase(); return n.startsWith(low) ? 0 : n.includes(`.${low}`) ? 1 : n.includes(low) ? 2 : 3 }
  return fields.map(f => [rank(f), f] as const).filter(([r]) => r < 3).sort((a, b) => a[0] - b[0]).slice(0, 8).map(x => x[1])
}

/** A value as the query language takes it. */
export const quoted = (v: string) => (/^[\p{L}\p{N}_.]+$/u.test(v) && !/^(and|or|not)$/i.test(v) ? v : `"${v.replace(/[\\"]/g, '\\$&')}"`)
/** The beginning of a value, as a query. */
const beginning = (field: string, text: string) => `${field}:${text.replace(/[^\p{L}\p{N}_]/gu, '\\$&')}*`

/** The addresses that begin with what was written, as a query. Of version 6 only a whole one can be asked for. */
function addresses(field: string, text: string): string {
  const between = (low: number[], high: number[]) => `(${field} >= "${low.join('.')}" and ${field} <= "${high.join('.')}")`
  const parts = text.split('.')
  const last = parts.pop()!
  const whole = parts.map(Number)
  if (parts.length > 3 || !parts.every(p => /^\d{1,3}$/.test(p)) || whole.some(n => n > 255) || !/^\d{0,3}$/.test(last)) return /\/\d+$/.test(text) || isIp(text) ? `${field}:"${text}"` : ''
  const ends = (low: number, high: number) => between([...whole, low, 0, 0, 0].slice(0, 4), [...whole, high, 255, 255, 255].slice(0, 4))
  if (!last) return whole.length ? ends(0, 255) : ''
  // (1 may be 1, 10 to 19, or 100 to 199)
  const n = Number(last)
  const ways = (last[0] === '0' ? [[n, n]] : [[n, n], [n * 10, n * 10 + 9], [n * 100, n * 100 + 99]]) as [number, number][]
  return ways.filter(([low]) => low < 256).map(([low, high]) => ends(low, Math.min(high, 255))).join(' or ')
}

/** Which values of a field someone may mean who has written this, as a query. Empty: that cannot be asked, and what comes is looked through here. */
export function looking(f: Field, text: string): string {
  const [t, at] = [text.trim(), f.exact ?? f.name]
  if (!t || f.type === 'boolean') return ''
  // (the digits of a number are not looked for by their beginning)
  return isNumber(f) ? `${at}:${quoted(t)}` : f.type === 'ip' ? addresses(at, t) : beginning(at, t)
}
