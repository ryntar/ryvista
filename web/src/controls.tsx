import { useEffect, useState } from 'preact/hooks'
import { api, scope, type Top } from './api.ts'
import type { Change } from './ask.tsx'
import { valueOf, type Field } from './fields.ts'
import { isNumber } from './panels.ts'
import { Popover } from './pickers.tsx'
import { beginning, quoted } from './suggest.ts'
import { CONTROLS, type Filter, type View } from './view.ts'

type Value = string | number | boolean
type Props = { view: View; change: Change; fields: Field[]; time: Field | null }

const chosenIn = (f: Filter) => f.op === 'is' || f.op === 'one_of' || f.op === 'between'
/** The filter of a field that is chosen from above the panels. */
const own = (view: View, field: Field) => view.filters.find(f => chosenIn(f) && f.field === (field.exact ?? field.name))
/** Whether a filter is shown there, and so not among the others. */
export const controlled = (view: View, fields: Field[], f: Filter) =>
  chosenIn(f) && view.controls.some(c => { const field = fields.find(x => x.name === c); return !!field && f.field === (field.exact ?? field.name) && own(view, field) === f })

/** Fields to choose values from, above the panels of a dashboard. */
export function Controls({ view, change, fields, time }: Props) {
  const free = fields.filter(f => (f.exact && f.type !== 'date') && !view.controls.includes(f.name))
  return (
    <div class="controls">
      {view.controls.map(c => <Control key={c} name={c} view={view} change={change} fields={fields} time={time} />)}
      {view.controls.length < CONTROLS && free.length > 0 && (
        <select class="quiet-select" aria-label="Add a field to choose from" value="" onChange={e => { const name = e.currentTarget.value; e.currentTarget.value = ''; if (name) change(v => ({ controls: [...v.controls, name] })) }}>
          <option value="">{view.controls.length ? 'Another field…' : 'Choose values of a field here…'}</option>
          {free.map(f => <option key={f.name} value={f.name}>{f.name}</option>)}
        </select>
      )}
    </div>
  )
}

function Control({ name, view, change, fields, time }: Props & { name: string }) {
  const field = fields.find(f => f.name === name)
  const at = field ? (field.exact ?? field.name) : name
  const now = field && own(view, field)
  const set = (f: Filter | null) => change(v => ({ filters: [...v.filters.filter(x => !(chosenIn(x) && x.field === at)), ...(f ? [f] : [])] }))
  const remove = () => change(v => ({ controls: v.controls.filter(c => c !== name), filters: v.filters.filter(x => !(chosenIn(x) && x.field === at)) }))
  const some = now?.op === 'one_of' ? (now.values.length > 2 ? `${now.values.length} values` : now.values.join(', ')) : now?.op === 'is' ? String(now.value)
    : now?.op === 'between' ? `${now.from ?? '…'} – ${now.below ? 'below ' : ''}${now.to ?? '…'}` : 'any'
  return (
    <Popover title={`Choose values of ${name}`} label={<><span class="soft">{name}</span> <span class={`name ${now ? 'chosen' : ''}`}>{some}</span></>}>
      {close => <div class="control">
        {!field ? <p class="soft small">These indices have no such field.</p>
          // (several values of a number come from a link, or from a dashboard of Kibana)
          : isNumber(field) && now?.op !== 'one_of' ? <Between key={JSON.stringify(now)} now={now?.op === 'between' ? now : now?.op === 'is' ? { from: Number(now.value), to: Number(now.value) } : undefined} onSet={(from, to) => { set(from === null && to === null ? null : { op: 'between', field: at, from, to, ...(now?.op === 'between' && now.below && to === now.to && { below: true }) }); close() }} />
          : <Options view={view} field={field} time={time} now={now} onSet={set} />}
        <p class="row small">{now && <button class="link" onClick={() => set(null)}>Any value</button>}<span class="space" /><button class="link" onClick={remove}>Remove this field</button></p>
      </div>}
    </Popover>
  )
}

function Options({ view, field, time, now, onSet }: { view: View; field: Field; time: Field | null; now: Filter | undefined; onSet: (f: Filter | null) => void }) {
  const [text, setText] = useState('')
  const [top, setTop] = useState<Top | null>(null)
  const [error, setError] = useState('')
  const at = field.exact!
  const others = JSON.stringify(view.filters.filter(f => f !== now))
  const chosen: Value[] = now?.op === 'one_of' ? now.values : now?.op === 'is' ? [now.value] : []
  useEffect(() => {
    const stop = new AbortController()
    const timer = setTimeout(() => {
      // what there is under all the other filters
      const filters = JSON.parse(others) as Filter[]
      // (the digits of a number are not looked for by their beginning)
      const find = !text.trim() || field.type === 'boolean' ? '' : isNumber(field) ? `${at}:${quoted(text.trim())}` : beginning(at, text.trim())
      api.values(view.db, scope({ ...view, filters, also: find ? [find] : [] }, time, Date.now()), at, stop.signal, 50).then(t => { setTop(t); setError('') }, e => stop.signal.aborted || setError((e as Error).message))
    }, text ? 150 : 0)
    return () => { clearTimeout(timer); stop.abort() }
  }, [text, view.db, view.index, view.query, view.range, others, at])
  const toggle = (v: Value) => {
    const next = chosen.includes(v) ? chosen.filter(x => x !== v) : [...chosen, v]
    onSet(!next.length ? null : next.length === 1 ? { op: 'is', field: at, value: next[0]! } : { op: 'one_of', field: at, values: next })
  }
  const found = (top?.aggregations?.values?.buckets ?? []).map(b => ({
    value: valueOf(field, b), name: String(b.key_as_string ?? b.key), n: b.doc_count,
  }))
  // (what was chosen stays in the list, also when nothing of it is left)
  const gone = text ? [] : chosen.filter(v => !found.some(f => f.value === v)).map(v => ({ value: v, name: String(v), n: 0 }))
  return (
    <>
      <input type="search" placeholder="Find a value" aria-label="Find a value" value={text} onInput={e => setText(e.currentTarget.value)} />
      {error ? <p class="error small">{error}</p> : !top ? <p class="soft small">Loading…</p> : !found.length && !gone.length ? <p class="soft small">No such value now</p> : (
        <ul>{[...gone, ...found].map(f => (
          <li key={f.name}><label><input type="checkbox" checked={chosen.includes(f.value)} onChange={() => toggle(f.value)} /><span class="name">{f.name || '(empty)'}</span><span class="soft">{f.n.toLocaleString('en')}</span></label></li>))}
        </ul>)}
    </>
  )
}

function Between({ now, onSet }: { now: { from: number | null; to: number | null } | undefined; onSet: (from: number | null, to: number | null) => void }) {
  const [from, setFrom] = useState(now?.from ?? null)
  const [to, setTo] = useState(now?.to ?? null)
  const read = (text: string) => (text.trim() === '' || Number.isNaN(Number(text)) ? null : Number(text))
  const wrong = from !== null && to !== null && from > to
  return (
    <form onSubmit={e => { e.preventDefault(); if (!wrong) onSet(from, to) }}>
      <div class="row"><input type="number" step="any" aria-label="From" placeholder="from" value={from ?? ''} onInput={e => setFrom(read(e.currentTarget.value))} /><span class="soft">to</span><input type="number" step="any" aria-label="To" placeholder="to" value={to ?? ''} onInput={e => setTo(read(e.currentTarget.value))} /></div>
      <button class="primary" disabled={wrong}>{wrong ? 'The first is larger' : 'Show'}</button>
    </form>
  )
}
