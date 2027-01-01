import { useEffect, useState } from 'preact/hooks'
import { api, type Scope, type Top } from './api.ts'
import { COMPUTED, type Computed } from './computed.ts'
import { valueOf, type Field } from './fields.ts'
import { isNumber, short } from './panels.ts'
import { moment } from './time.ts'
import type { Filter } from './view.ts'

const GLYPHS: Record<string, string> = { text: 'T', match_only_text: 'T', keyword: 'K', constant_keyword: 'K', wildcard: 'K', date: 'D', boolean: 'B', ip: 'IP', mixed: '?', geo_point: 'G', geo_shape: 'G' }
const glyph = (type: string) => GLYPHS[type] ?? (/long|int|short|byte|float|double/.test(type) ? '#' : '·')
const number = new Intl.NumberFormat('en')

type Props = { db: string; fields: Field[]; columns: string[]; /** The one column there is stays. */ locked: boolean; scope: () => Scope; stamp: unknown; onFilter: (f: Filter) => void; onColumn: (name: string) => void; computed: Computed[]; onCompute: (old?: Computed) => void }

export function Sidebar(p: Props) {
  const [text, setText] = useState('')
  const [open, setOpen] = useState('')
  const found = p.fields.filter(f => f.name.toLowerCase().includes(text.trim().toLowerCase()))
  return (
    <nav class="sidebar" aria-label="Fields">
      <input type="search" placeholder={`Find one of ${p.fields.length} fields`} aria-label="Find a field" value={text} onInput={e => setText(e.currentTarget.value)} />
      <ul>
        {found.slice(0, 300).map(f => (
          <li key={f.name} class={open === f.name ? 'opened' : ''}>
            <div class="field">
              <button class="quiet label" aria-expanded={open === f.name} onClick={() => setOpen(open === f.name ? '' : f.name)}>
                <span class="glyph" title={p.computed.some(c => c.name === f.name) ? 'worked out with a formula' : f.type}>{p.computed.some(c => c.name === f.name) ? 'ƒ' : glyph(f.type)}</span><span class="name">{f.name}</span>
              </button>
              <button class="quiet" aria-pressed={p.columns.includes(f.name)} disabled={p.locked && p.columns.includes(f.name)} title={p.columns.includes(f.name) ? (p.locked ? 'The last column stays. Add another one first' : 'Remove the column') : 'Show as a column'} aria-label={`Column ${f.name}`} onClick={() => p.onColumn(f.name)}>{p.columns.includes(f.name) ? '✓' : '+'}</button>
            </div>
            {open === f.name && p.computed.some(c => c.name === f.name) && <p class="small made"><code>{p.computed.find(c => c.name === f.name)!.formula}</code> <button class="link" onClick={() => p.onCompute(p.computed.find(c => c.name === f.name))}>Edit</button></p>}
            {open === f.name && <Values {...p} field={f} />}
          </li>
        ))}
      </ul>
      {found.length > 300 && <p class="soft">{number.format(found.length - 300)} more: type a part of the name</p>}
      {p.computed.length < COMPUTED && <button class="link small" onClick={() => p.onCompute()}>New field from a formula</button>}
    </nav>
  )
}

/** The most frequent values of a field among the documents found. */
function Values(p: Props & { field: Field }) {
  const [top, setTop] = useState<Top | null>(null)
  const [error, setError] = useState('')
  const { exact, name } = p.field
  const about = isNumber(p.field) ? 'numbers' : p.field.type === 'date' ? 'dates' : 'values'
  useEffect(() => {
    if (!exact) return
    const stop = new AbortController()
    setError('')
    api.values(p.db, p.scope(), exact, stop.signal, 10, about).then(setTop, e => stop.signal.aborted || setError(e.message))
    return () => stop.abort()
  }, [p.db, exact, p.stamp])

  const exists = (
    <p class="row small">
      <button class="link" onClick={() => p.onFilter({ op: 'exists', field: name })}>With this field</button>
      <button class="link" onClick={() => p.onFilter({ op: 'missing', field: name })}>Without it</button>
    </p>
  )
  if (!exact) return <div class="values"><p class="soft small">{p.field.type === 'mixed' ? 'This field has different types in these indices.' : 'The database cannot count the values of this field.'}</p>{exists}</div>
  if (error) return <div class="values"><p class="error small">{error}</p></div>
  if (!top) return <div class="values"><p class="soft small">Counting…</p></div>
  const all = top.hits?.total?.value ?? 0
  const has = top.aggregations?.with?.doc_count ?? 0
  const { stats, unique, percentiles } = top.aggregations ?? {}
  const different = unique?.value ?? 0
  const at = (percent: number) => percentiles?.values.find(x => Number(x.key) === percent)?.value ?? null
  const date = about === 'dates'
  // (the most frequent of thousands of measured numbers say nothing)
  const few = !date && !(about === 'numbers' && different > 50)
  return (
    <div class="values">
      {date && stats?.min != null && <dl class="stats"><dt>First</dt><dd>{moment(stats.min)}</dd><dt>Last</dt><dd>{moment(stats.max!)}</dd></dl>}
      {about === 'numbers' && stats?.min != null && <>
        <dl class="stats"><dt>Smallest</dt><dd>{short(stats.min)}</dd><dt>Largest</dt><dd>{short(stats.max!)}</dd><dt>Average</dt><dd>{short(stats.avg!)}</dd>
          {at(50) !== null && <><dt>Median</dt><dd>{short(at(50)!)}</dd></>}{at(95) !== null && <><dt>95% are below</dt><dd>{short(at(95)!)}</dd></>}</dl>
        {stats.max! > stats.min && <Spread {...p} at={exact} from={stats.min} to={stats.max!} />}
      </>}
      {has > 0 && <p class="soft small">{different === 1 ? 'One value' : `${different > 3000 ? 'About ' : ''}${number.format(different)} different values`}{few && different > 10 ? ', the most frequent:' : ''}</p>}
      {few && <ol>
        {(top.aggregations?.values?.buckets ?? []).map(b => {
          const share = has ? b.doc_count / has : 0
          const value = valueOf(p.field, b)
          const text = String(b.key_as_string ?? b.key)
          return (
            <li key={text} title={`${text}: ${number.format(b.doc_count)}`}>
              <div class="value"><span class="name">{text || '(empty)'}</span><span class="share">{share >= 0.01 ? `${Math.round(share * 100)}%` : '<1%'}</span>
                <button class="quiet" title="Only this value" aria-label={`Only ${name} ${text}`} onClick={() => p.onFilter({ op: 'is', field: exact, value })}>+</button>
                <button class="quiet" title="Without this value" aria-label={`Without ${name} ${text}`} onClick={() => p.onFilter({ op: 'is_not', field: exact, value })}>−</button>
              </div>
              <div class="track"><div style={{ width: `${Math.max(1, share * 100)}%` }} /></div>
            </li>
          )
        })}
      </ol>}
      <p class="soft small">{has === all ? `In all ${number.format(all)} documents` : `In ${number.format(has)} of ${number.format(all)} documents`}</p>
      {exists}
    </div>
  )
}

const BARS = 20

/** How the numbers of a field are spread from the smallest to the largest. */
function Spread(p: Props & { at: string; from: number; to: number }) {
  const [counts, setCounts] = useState<Map<number, number> | null>(null)
  const whole = /long|integer|short|byte/.test(p.fields.find(f => f.name === p.at)?.type ?? '')
  const by = width(p.from, p.to, whole)
  const first = Math.floor(p.from / by)
  const n = Math.floor(p.to / by) - first + 1
  useEffect(() => {
    const stop = new AbortController()
    api.spread(p.db, p.scope(), p.at, p.from, p.to, by, stop.signal)
      .then(r => setCounts(new Map((r.aggregations?.spread?.buckets ?? []).map(b => [Math.round(b.key / by), b.doc_count]))), () => stop.signal.aborted || setCounts(null))
    return () => stop.abort()
  }, [p.db, p.at, p.from, p.to, p.stamp])
  if (!counts) return null
  const most = Math.max(...counts.values(), 1)
  const edge = (i: number) => Number(((first + i) * by).toPrecision(12))
  return (
    <div class="spread">
      <div class="columns">{Array.from({ length: n }, (_, i) => {
        const count = counts.get(first + i) ?? 0
        const [from, to] = [edge(i), whole ? edge(i + 1) - 1 : edge(i + 1)]
        const name = from === to ? short(from) : `${short(from)} to ${short(to)}`
        return <button key={i} class="quiet" disabled={!count} title={`${name}: ${number.format(count)}`} aria-label={`Only ${p.at} ${name}`} onClick={() => p.onFilter({ op: 'between', field: p.at, from, to, ...(!whole && { below: true }) })}><span style={{ height: `${count ? Math.max(4, (count / most) * 100) : 0}%` }} /></button>
      })}</div>
      <p class="soft small row"><span>{short(edge(0))}</span><span class="space" /><span>{short(edge(n))}</span></p>
    </div>
  )
}

/** A round width for about so many bars. */
function width(from: number, to: number, whole: boolean): number {
  const rough = (to - from) / BARS
  const ten = 10 ** Math.floor(Math.log10(rough))
  const by = [1, 2, 5, 10].map(n => n * ten).find(n => n >= rough)!
  return whole ? Math.max(1, Math.round(by)) : by
}
