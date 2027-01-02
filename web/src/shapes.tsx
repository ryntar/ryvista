import type { Cell, Part } from './api.ts'
import { numberOf } from './api.ts'
import { measureName, scaleOf, short, type Measure, type Panel } from './panels.ts'
import { moment, names } from './time.ts'

export type Key = string | number
export const textOf = (b: { key?: Key | bigint; key_as_string?: string }) => String(b.key_as_string ?? b.key ?? '')
const named = (text: string) => text || '(empty)'

/** Parts of the whole: for numbers that can be added, and with what is not among the parts as a grey rest. */
export function Pie(p: { parts: { name: string; n: number; colour: number; onPick: () => void }[]; whole: number; text: (n: number) => string }) {
  const parts = p.parts.filter(x => x.n > 0)
  const sum = parts.reduce((s, x) => s + x.n, 0)
  // (a ring has no place for what is below zero: it stands in the list, without a share)
  const below = p.parts.filter(x => x.n < 0)
  if (!sum && !below.length) return <p class="soft small">Nothing found</p>
  // (a document with several values is in several parts, and then there may be less in the whole than in the parts)
  const whole = below.length ? sum : Math.max(p.whole, sum)
  const rest = below.length ? 0 : whole - sum
  const all = [...parts.map(x => ({ n: x.n, kind: `s${x.colour}`, name: named(x.name) })), ...(rest > whole / 1e6 ? [{ n: rest, kind: 'rest', name: 'Everything else' }] : [])]
  const share = (n: number) => { const of = (n / whole) * 100; return of >= 1 ? `${Math.round(of)}%` : '<1%' }
  let from = 0
  return (
    <div class="pie">
      {sum > 0 && <svg viewBox="-50 -50 100 100" role="img" aria-label={all.map(x => `${x.name} ${share(x.n)}`).join(', ')}>
        {all.map(x => {
          const [a, b] = [from / whole, (from += x.n) / whole]
          return <path key={x.name} class={x.kind} d={ring(a, b)} fill-rule="evenodd"><title>{`${x.name}: ${p.text(x.n)} (${share(x.n)})`}</title></path>
        })}
      </svg>}
      <ul>
        {parts.map(x => <li key={x.name}><button class="quiet" title={`Only ${named(x.name)}`} onClick={x.onPick}><span class={`swatch b${x.colour}`} /><span class="name">{named(x.name)}</span><span class="soft">{share(x.n)}</span><b>{p.text(x.n)}</b></button></li>)}
        {rest > whole / 1e6 && <li><span class="line-of"><span class="swatch rest" /><span class="name soft">Everything else</span><span class="soft">{share(rest)}</span><b>{p.text(rest)}</b></span></li>}
        {below.map(x => <li key={x.name}><button class="quiet" title={`Only ${named(x.name)}`} onClick={x.onPick}><span class="swatch rest" /><span class="name">{named(x.name)}</span><b>{p.text(x.n)}</b></button></li>)}
        {below.length > 0 && <li class="soft small">The ring has only the parts above zero</li>}
      </ul>
    </div>
  )
}

/** A part of a ring, from and to as shares of it, clockwise from the top. */
function ring(a: number, b: number): string {
  const [R, r] = [48, 29]
  if (b - a > 0.9999) return `M0 ${-R}A${R} ${R} 0 1 1 0 ${R}A${R} ${R} 0 1 1 0 ${-R}zM0 ${-r}A${r} ${r} 0 1 0 0 ${r}A${r} ${r} 0 1 0 0 ${-r}z`
  const at = (share: number, radius: number) => `${(Math.sin(share * 2 * Math.PI) * radius).toFixed(3)} ${(-Math.cos(share * 2 * Math.PI) * radius).toFixed(3)}`
  const long = b - a > 0.5 ? 1 : 0
  return `M${at(a, R)}A${R} ${R} 0 ${long} 1 ${at(b, R)}L${at(b, r)}A${r} ${r} 0 ${long} 0 ${at(a, r)}z`
}

/** How strong a cell is, from 0 to 1. */
const strength = (n: number, low: number, high: number) => (high > low ? (n - low) / (high - low) : 1)

export function Heat(p: {
  name: string; rows: { name: string; onPick: () => void; cells: (number | null)[] }[]
  /** One without a name has nothing written below it. */
  columns: { name: string | null; title: string; onPick: () => void }[]
  /** Every cell with its number: there is room for that only with few columns. */
  numbers: boolean; text: (n: number | null) => string
  /** They can be added: then 0 is the same as nothing there. Of an average it is a number as any other. */
  adds: boolean
  /** The values are moments. */
  date: boolean
}) {
  const all = p.rows.flatMap(r => r.cells).filter(n => n !== null)
  if (!all.length) return <p class="soft small">Nothing found</p>
  const [low, high] = scaleOf(all, p.date)
  const below = p.columns.flatMap((c, i) => (c.name === null ? [] : [{ ...c, i, name: c.name }]))
  const first = below[0]?.i ?? p.columns.length
  return (
    <div class="heat-box">
      <table class={`heat ${p.numbers ? '' : 'thin'}`}>
        <tbody>{p.rows.map(r => (
          <tr key={r.name}>
            <th scope="row"><button class="quiet" title={`Only ${named(r.name)}`} onClick={r.onPick}>{named(r.name)}</button></th>
            {r.cells.map((n, i) => {
              const s = n === null ? 0 : strength(n, low, high)
              return <td key={i} title={`${named(r.name)}, ${p.columns[i]!.title}: ${p.text(n)}`}>{n !== null && (n !== 0 || !p.adds) && <span class={`cell ${s > 0.55 ? 'strong' : ''}`} style={{ '--much': `${Math.round(8 + s * 92)}%` }}>{p.numbers && p.text(n)}</span>}</td>
            })}
          </tr>))}
        </tbody>
        <tfoot><tr><th />{first > 0 && <td class="none" colSpan={first} />}{below.map((c, k) => (
          <th key={c.i} scope="col" colSpan={(below[k + 1]?.i ?? p.columns.length) - c.i}><button class="quiet" title={c.title} onClick={c.onPick}>{named(c.name)}</button></th>))}</tr></tfoot>
      </table>
      <p class="scale soft small"><span>{p.text(low)}</span><span class="ramp" /><span>{p.text(high)}</span><span>{p.name}</span></p>
    </div>
  )
}

export function Rows(p: { panel: Panel; parts: Part[]; text: (n: number | null, m: Measure) => string; onPick: (b: Cell) => void; onSecond: (b: Cell) => void }) {
  const { panel } = p
  const measures: Measure[] = [panel, ...panel.more]
  const numbers = (b: Cell) => measures.map((m, i) => <td key={i} class="num">{p.text(numberOf(b, m.op === 'count', i), m)}</td>)
  const name = (b: Cell, pick: (b: Cell) => void) => <button class="link" title={`Only ${named(textOf(b))}`} onClick={() => pick(b)}>{named(textOf(b))}</button>
  if (!p.parts.length) return <p class="soft small">Nothing found</p>
  return (
    <div class="rows-box"><table class="list">
      <thead><tr><th>{panel.by}</th>{panel.and && <th>{panel.and}</th>}{measures.map((m, i) => <th key={i} class="num">{measureName(m)}</th>)}</tr></thead>
      <tbody>{p.parts.map(b => {
        const within = b.and?.buckets ?? []
        if (!panel.and || !within.length) return <tr key={textOf(b)}><td>{name(b, p.onPick)}</td>{panel.and && <td class="soft">none</td>}{numbers(b)}</tr>
        return within.map((w, i) => <tr key={`${textOf(b)} ${textOf(w)}`}>{i === 0 && <td rowSpan={within.length}>{name(b, p.onPick)}</td>}<td>{name(w, p.onSecond)}</td>{numbers(w)}</tr>)
      })}</tbody>
    </table></div>
  )
}

export const timeColumns = (times: number[], step: number, onPick: (t: number, i: number) => void) => {
  const every = Math.ceil(times.length / (innerWidth > 860 ? 8 : 4))
  const name = names(times, step, every)
  // (near the end there is no room for one)
  return times.map((t, i) => ({ name: times.length - i < every && name.size > 1 ? null : name.get(i) ?? null, title: moment(t, step), onPick: () => onPick(t, i) }))
}
export const plainNumber = (n: number | null) => (n === null ? '–' : short(n))
