import type { Field } from './fields.ts'
import { isNumber } from './panels.ts'

/** How a field is read where it is. */
type From = 'number' | 'unsigned' | 'word' | 'date' | 'text'
/** A field that is in no document: it is worked out from the others with a formula. */
export type Computed = { name: string; formula: string; from: [string, From][]; zone: string; type: string }

const from = (f: Field): From | null => {
  if (f.type === 'unsigned_long') return 'unsigned'
  if (isNumber(f)) return 'number'
  if (f.type === 'date') return 'date'
  if (/^(text|match_only_text)$/.test(f.type)) return 'text'
  return f.exact === f.name && /^(keyword|constant_keyword|wildcard|ip|boolean|version)$/.test(f.type) ? 'word' : null
}

/** What a formula may need: each field whose name is somewhere in it. */
export const used = (formula: string, fields: Field[]): [string, From][] => fields.flatMap(f => {
  const how = formula.includes(f.name) ? from(f) : null
  return how ? [[f.name, how] as [string, From]] : []
})

export const asField = (c: Computed): Field => ({ name: c.name, type: c.type, exact: c.name, nanos: false, made: true })

/** The fields of an index and those that are worked out from them. A real field is never replaced: a link could make an error look like something else. */
export const withComputed = (fields: Field[], computed: Computed[]): Field[] => {
  const more = computed.filter(c => !fields.some(f => f.name === c.name))
  return more.length ? [...fields, ...more.map(asField)].sort((a, b) => (a.name < b.name ? -1 : 1)) : fields
}

/** Those of them that `withComputed` took. The others must not be asked for either. */
export const taken = (fields: Field[], computed: Computed[]) => computed.filter(c => fields.some(f => f.made && f.name === c.name))

/** As the program takes them: what type comes out it finds itself. */
export const sent = (computed: Computed[]) => computed.map(({ name, formula, from, zone }) => ({ name, formula, from, zone }))

export const COMPUTED = 20

/** One in an address. */
export const encodeComputed = (c: Computed) => JSON.stringify([c.name, c.formula, c.type, c.zone, ...c.from.flat()])
export function decodeComputed(text: string): Computed | null {
  try {
    const all = JSON.parse(text) as unknown[]
    if (!Array.isArray(all) || !all.every(x => typeof x === 'string')) return null
    const [name, formula, type, zone = '', ...rest] = all as string[]
    if (!name || !formula || !/^(double|keyword|boolean)$/.test(type ?? '')) return null
    const from: [string, From][] = []
    for (let i = 0; i + 1 < rest.length; i += 2) if (/^(number|unsigned|word|date|text)$/.test(rest[i + 1]!)) from.push([rest[i]!, rest[i + 1] as From])
    return { name, formula, type: type!, zone, from }
  } catch { return null }
}
