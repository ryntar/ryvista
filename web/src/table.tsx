import { memo } from 'preact/compat'
import { useEffect, useRef, useState } from 'preact/hooks'
import { flatten, show, valuesOf, type Field } from './fields.ts'
import { timeOf, type Hit } from './live.ts'
import { moment } from './time.ts'
import type { Filter } from './view.ts'

type Actions = { onFilter: (f: Filter) => void; onColumn: (name: string) => void }
type Props = Actions & {
  hits: Hit[]
  fields: Field[]
  columns: string[]
  time: Field | null
  oldestFirst: boolean
  more: boolean
  loading: boolean
  onMore: () => void
  onOrder: () => void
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
  const span = p.columns.length + (p.time ? 2 : 1) + (p.columns.length ? 0 : 1)
  return (
    <>
      <table class="docs">
        <thead>
          <tr>
            <th class="open" />
            {p.time && <th class="when"><button onClick={p.onOrder} title="Change the order">{p.time.name} <span aria-hidden="true">{p.oldestFirst ? '↑' : '↓'}</span><span class="hidden">{p.oldestFirst ? 'oldest first' : 'newest first'}</span></button></th>}
            {p.columns.map(c => <th key={c} class={LEVEL.test(c) ? 'narrow' : ''}>{c}<button class="quiet x" aria-label={`Remove the column ${c}`} title="Remove this column" onClick={() => p.onColumn(c)}>×</button></th>)}
            {!p.columns.length && <th>Document</th>}
          </tr>
        </thead>
        <tbody>
          {p.hits.map(h => <Row key={`${h._index}/${h._id}`} hit={h} columns={p.columns} time={p.time} span={span} fields={p.fields} onFilter={p.onFilter} onColumn={p.onColumn} />)}
        </tbody>
      </table>
      <div ref={end} class="end">{p.more && p.loading ? 'Loading more…' : !p.more && p.hits.length > 20 ? 'That is all' : ''}</div>
    </>
  )
}

type RowProps = Actions & { hit: Hit; columns: string[]; time: Field | null; span: number; fields: Field[] }

// (a row is drawn again only when something it shows has changed: the live view adds rows all the time)
const Row = memo(function Row(p: RowProps) {
  const [open, setOpen] = useState(false)
  const { hit } = p
  return (
    <>
      <tr class={open ? 'opened' : ''} onClick={e => { if (!getSelection()?.toString() && !(e.target as Element).closest('button')) setOpen(!open) }}>
        <td class="open"><button class="quiet" aria-expanded={open} aria-label="Show the whole document" onClick={() => setOpen(!open)}>{open ? '▾' : '▸'}</button></td>
        {p.time && <td class="when">{moment(timeOf(hit))}</td>}
        {p.columns.map(c => <td key={c}><Cell name={c} values={valuesOf(hit._source, c)} /></td>)}
        {!p.columns.length && <td><Summary hit={hit} /></td>}
      </tr>
      {open && <tr class="whole"><td colSpan={p.span}><Whole {...p} /></td></tr>}
    </>
  )
}, (a, b) => a.hit === b.hit && a.columns === b.columns && a.time === b.time && a.fields === b.fields)

const LEVEL = /(^|\.)(level|severity|loglevel)$/i

function Cell({ name, values }: { name: string; values: unknown[] }) {
  const text = values.map(show).join(', ')
  if (!LEVEL.test(name)) return <span class="clamp">{text}</span>
  const kind = /^(err|fatal|crit|alert|emerg|panic)/i.test(text) ? 'bad' : /^warn/i.test(text) ? 'warn' : ''
  return <span class={`level ${kind}`}>{text}</span>
}

function Summary({ hit }: { hit: Hit }) {
  const parts = [...flatten(hit._source)].slice(0, 40)
  return <span class="clamp">{parts.map(([k, v]) => <span key={k}><i>{k}</i> {v.map(show).join(', ').slice(0, 300)} </span>)}</span>
}

function Whole({ hit, fields, onFilter, onColumn, columns }: RowProps) {
  const [json, setJson] = useState(false)
  const [copied, setCopied] = useState(false)
  const text = JSON.stringify(hit._source, null, 2)
  const copy = () => navigator.clipboard?.writeText(text).then(() => { setCopied(true); setTimeout(() => setCopied(false), 1500) }, () => {})
  return (
    <div class="document">
      <div class="row">
        <div class="switch">
          <button aria-pressed={!json} onClick={() => setJson(false)}>Fields</button>
          <button aria-pressed={json} onClick={() => setJson(true)}>JSON</button>
        </div>
        <button class="quiet" onClick={copy}>{copied ? 'Copied' : 'Copy JSON'}</button>
        <span class="soft name">{hit._index} / {hit._id}</span>
      </div>
      {json ? <pre>{text}</pre> : (
        <table class="fields"><tbody>
          {[...flatten(hit._source)].map(([name, values]) => {
            const field = fields.find(f => f.name === name)
            return (
              <tr key={name}>
                <th>{name}</th>
                <td class="do">{field && <button class="quiet" title={columns.includes(name) ? 'Remove the column' : 'Show as a column'} aria-label={`Column ${name}`} aria-pressed={columns.includes(name)} onClick={() => onColumn(name)}>▥</button>}</td>
                <td>{values.map((v, i) => <div key={i} class="value">
                  {field && v !== null && <span class="do">
                    <button class="quiet" title="Only this value" aria-label={`Only ${name} ${show(v)}`} onClick={() => onFilter(only('is', field, v))}>+</button>
                    <button class="quiet" title="Without this value" aria-label={`Without ${name} ${show(v)}`} onClick={() => onFilter(only('is_not', field, v))}>−</button>
                  </span>}
                  <span>{show(v)}</span>
                </div>)}</td>
              </tr>
            )
          })}
        </tbody></table>
      )}
    </div>
  )
}

/** A filter for a value out of a document. */
function only(op: 'is' | 'is_not', field: Field, v: unknown): Filter {
  const value = typeof v === 'object' ? JSON.stringify(v) : (v as string | number | boolean)
  // (the keyword beside a text holds the value as a whole, but only up to 256 characters by default)
  const name = field.exact && String(value).length <= 256 ? field.exact : field.name
  return { op, field: name, value }
}
