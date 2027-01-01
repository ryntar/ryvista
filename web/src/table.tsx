import { memo } from 'preact/compat'
import { useEffect, useRef, useState } from 'preact/hooks'
import { copy } from './copy.ts'
import { flatten, show, sortOf, valuesOf, type Field, wholeOf } from './fields.ts'
import { write } from './json.ts'
import { nameOf, timeOf, type Hit } from './live.ts'
import { moment } from './time.ts'
import type { Filter } from './view.ts'

type Actions = {
  onFilter: (f: Filter) => void; onColumn: (name: string) => void; onPick: (hit: Hit) => void
  /** The documents right before and after one, whatever was searched for. */
  onAround: (hit: Hit, signal: AbortSignal) => Promise<Hit[]>
}
type Props = Actions & {
  hits: Hit[]
  fields: Field[]
  columns: string[]
  time: Field | null
  oldestFirst: boolean
  more: boolean
  loading: boolean
  onMore: () => void
  /** The name of a field, or nothing for the time. */
  onSort: (name: string) => void
  sort: string
  picked: Hit[]
  /** The one column there is stays: without any the usual ones would come back. */
  locked: boolean
  /** Said under the last row when there is no more. */
  end: string
}

export function Table(p: Props) {
  const end = useRef<HTMLDivElement>(null)
  const more = useRef(p.onMore)
  more.current = p.onMore
  useEffect(() => {
    if (!p.more || p.loading) return
    const look = new IntersectionObserver(([e]) => e!.isIntersecting && more.current(), { rootMargin: '600px' })
    look.observe(end.current!)
    return () => look.disconnect()
  }, [p.more, p.loading, p.hits.length])
  const picked = new Set(p.picked.map(nameOf))
  const span = p.columns.length + (p.time ? 2 : 1) + (p.columns.length ? 0 : 1)
  return (
    <>
      <table class="docs">
        <thead>
          <tr>
            <th class="open" />
            {p.time && <th class="when"><button onClick={() => p.onSort('')} title={p.sort ? 'Sort by time' : 'Change the order'}>{p.time.name}{!p.sort && <Arrow up={p.oldestFirst} words={['oldest first', 'newest first']} />}</button></th>}
            {p.columns.map(c => <th key={c} class={LEVEL.test(c) ? 'narrow' : ''}>{sortOf(p.fields, c)
              ? <button onClick={() => p.onSort(c)} title={p.sort === c ? 'Change the order' : `Sort by ${c}`}>{c}{p.sort === c && <Arrow up={p.oldestFirst} words={['smallest first', 'largest first']} />}</button> : c}{p.fields.find(f => f.name === c)?.made && <span title="Worked out with a formula"> ƒ</span>}<button class="quiet x" disabled={p.locked} aria-label={`Remove the column ${c}`} title={p.locked ? 'The last column stays. Add another one first' : 'Remove this column'} onClick={() => p.onColumn(c)}>×</button></th>)}
            {!p.columns.length && <th>Document</th>}
          </tr>
        </thead>
        <tbody>
          {p.hits.map(h => <Row key={`${h._index}/${h._id}`} hit={h} columns={p.columns} time={p.time} span={span} fields={p.fields} onFilter={p.onFilter} onColumn={p.onColumn} onAround={p.onAround} onPick={p.onPick} picked={picked.has(nameOf(h))} />)}
        </tbody>
      </table>
      <div ref={end} class="end">{p.more && p.loading ? 'Loading more…' : !p.more && p.hits.length > 20 ? p.end : ''}</div>
    </>
  )
}

const Arrow = ({ up, words }: { up: boolean; words: [string, string] }) => <><span aria-hidden="true"> {up ? '↑' : '↓'}</span><span class="hidden">, {words[up ? 0 : 1]}</span></>

type RowProps = Actions & { picked: boolean; hit: Hit; columns: string[]; time: Field | null; span: number; fields: Field[] }

// (a row is drawn again only when something it shows has changed: the live view adds rows all the time)
const Row = memo(function Row(p: RowProps) {
  const [open, setOpen] = useState(false)
  const { hit } = p
  return (
    <>
      <tr class={open ? 'opened' : ''} onClick={e => { if (!getSelection()?.toString() && !(e.target as Element).closest('button, input')) setOpen(!open) }}>
        <td class="open"><button class="quiet" aria-expanded={open} aria-label="Show the whole document" onClick={() => setOpen(!open)}>{open ? '▾' : '▸'}</button><input type="checkbox" checked={p.picked} aria-label="Mark this document to compare it" title="Mark to compare" onChange={() => p.onPick(hit)} /></td>
        {p.time && <td class="when">{moment(timeOf(hit))}</td>}
        {p.columns.map(c => <td key={c}><Cell name={c} values={valuesOf(wholeOf(hit), c)} /></td>)}
        {!p.columns.length && <td><Summary hit={hit} /></td>}
      </tr>
      {open && <tr class="whole"><td colSpan={p.span}><Whole {...p} /></td></tr>}
    </>
  )
}, (a, b) => a.hit === b.hit && a.columns === b.columns && a.time === b.time && a.fields === b.fields && a.picked === b.picked)

const LEVEL = /(^|\.)(level|severity|loglevel)$/i

function Cell({ name, values }: { name: string; values: unknown[] }) {
  const text = values.map(show).join(', ')
  if (!LEVEL.test(name)) return <span class="clamp">{text}</span>
  const kind = /^(err|fatal|crit|alert|emerg|panic)/i.test(text) ? 'bad' : /^warn/i.test(text) ? 'warn' : ''
  return <span class={`level ${kind}`}>{text}</span>
}

function Summary({ hit }: { hit: Hit }) {
  const parts = [...flatten(wholeOf(hit), 40)]
  return <span class="clamp">{parts.map(([k, v]) => <span key={k}><i>{k}</i> {v.map(show).join(', ').slice(0, 300)} </span>)}</span>
}

/** The most values of one field that stand below each other. */
const VALUES = 200

function Whole({ hit, fields, onFilter, onColumn, columns, time, onAround }: RowProps) {
  const [tab, setTab] = useState<'fields' | 'json' | 'around'>('fields')
  const [copied, setCopied] = useState('')
  const text = write(hit._source, 2)
  const take = async () => { setCopied(await copy(text)); setTimeout(() => setCopied(''), 2500) }
  return (
    <div class="document">
      <div class="row">
        <div class="switch">
          <button aria-pressed={tab === 'fields'} onClick={() => setTab('fields')}>Fields</button>
          <button aria-pressed={tab === 'json'} onClick={() => setTab('json')}>JSON</button>
          {time && <button aria-pressed={tab === 'around'} onClick={() => setTab('around')}>Before and after</button>}
        </div>
        <button class="quiet" onClick={take}>{copied || 'Copy JSON'}</button>
        <span class="soft name">{hit._index} / {hit._id}</span>
      </div>
      {tab === 'json' ? <pre>{text}</pre> : tab === 'around' ? <Around hit={hit} columns={columns} onAround={onAround} /> : (
        <table class="fields"><tbody>
          {[...flatten(wholeOf(hit))].map(([name, values]) => {
            const field = fields.find(f => f.name === name)
            return (
              <tr key={name}>
                <th>{name}</th>
                <td class="do">{field && <button class="quiet" title={columns.includes(name) ? 'Remove the column' : 'Show as a column'} aria-label={`Column ${name}`} aria-pressed={columns.includes(name)} onClick={() => onColumn(name)}>▥</button>}</td>
                <td>{values.slice(0, VALUES).map((v, i) => <div key={i} class="value">
                  {field && v !== null && <span class="do">
                    <button class="quiet" title="Only this value" aria-label={`Only ${name} ${show(v)}`} onClick={() => onFilter(only('is', field, v))}>+</button>
                    <button class="quiet" title="Without this value" aria-label={`Without ${name} ${show(v)}`} onClick={() => onFilter(only('is_not', field, v))}>−</button>
                  </span>}
                  <span>{show(v)}</span>
                </div>)}{values.length > VALUES && <span class="soft small">and {(values.length - VALUES).toLocaleString('en')} more, all of them under JSON</span>}</td>
              </tr>
            )
          })}
        </tbody></table>
      )}
    </div>
  )
}

function Around({ hit, columns, onAround }: { hit: Hit; columns: string[]; onAround: Actions['onAround'] }) {
  const [hits, setHits] = useState<Hit[] | string | null>(null)
  useEffect(() => {
    const stop = new AbortController()
    onAround(hit, stop.signal).then(setHits, e => stop.signal.aborted || setHits((e as Error).message))
    return () => stop.abort()
  }, [hit])
  if (hits === null) return <p class="soft">Loading…</p>
  if (typeof hits === 'string') return <p class="error">{hits}</p>
  return (
    <div class="around">
      <p class="soft small">The same indices at that moment, without the search and the filters, newest first</p>
      <table><tbody>{hits.map(h => (
        <tr key={nameOf(h)} class={nameOf(h) === nameOf(hit) ? 'this' : ''}>
          <td class="when">{moment(timeOf(h))}</td>
          {columns.map(c => <td key={c}><Cell name={c} values={valuesOf(wholeOf(h), c)} /></td>)}
          {!columns.length && <td><Summary hit={h} /></td>}
        </tr>))}</tbody></table>
    </div>
  )
}

/** A filter for a value out of a document. */
function only(op: 'is' | 'is_not', field: Field, v: unknown): Filter {
  const value = typeof v === 'object' || typeof v === 'bigint' ? show(v) : (v as string | number | boolean)
  // (the keyword beside a text holds the value as a whole, but only up to 256 characters by default)
  const name = field.exact && String(value).length <= 256 ? field.exact : field.name
  return { op, field: name, value }
}
