import type { Field } from './fields.ts'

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
export const quoted = (v: string) => (/^[\p{L}\p{N}_.]+$/u.test(v) && !/^(AND|OR|NOT)$/.test(v) ? v : `"${v.replace(/[\\"]/g, '\\$&')}"`)
/** The beginning of a value, as a query. */
export const beginning = (field: string, text: string) => `${field}:${text.replace(/[^\p{L}\p{N}_]/gu, '\\$&')}*`
