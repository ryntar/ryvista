import { useEffect, useMemo, useRef, useState } from 'preact/hooks'
import { api, numberOf, Refused, scope, warning, ZONE, type Charted } from './api.ts'
import { AskBar, type Change } from './ask.tsx'
import type { Field } from './fields.ts'
import { colours, KINDS, measurable, metricOf, missing, nameOf, OPS, PANELS, SERIES, short, stacks, suggest, tidy, TOP, type Panel } from './panels.ts'
import { SeriesChart, type Series } from './series.tsx'
import { bounds, fill, moment, step } from './time.ts'
import { encodeView, withFilter, type Filter, type View } from './view.ts'

const EVERY = 10_000
const NEW: Panel = { kind: 'line', title: '', op: 'count', field: '', by: '', query: '', width: 2 }

export function Dashboard({ view, change, fields, time, onSignIn }: { view: View; change: Change; fields: Field[] | null; time: Field | null; onSignIn: () => void }) {
  const [turn, setTurn] = useState(0)
  const [editing, setEditing] = useState<{ at: number; panel: Panel } | null>(null)
  const { panels } = view
  // the colours of the values of a field are the same in all panels
  const palette = useRef(new Map<string, Map<string, number>>())
  const live = view.live && 'last' in view.range
  useEffect(() => {
    if (!live) return
    const timer = setInterval(() => document.visibilityState === 'visible' && setTurn(t => t + 1), EVERY)
    return () => clearInterval(timer)
  }, [live])

  const put = (at: number, panel: Panel) => change(v => ({ panels: at < v.panels.length ? v.panels.map((p, i) => (i === at ? panel : p)) : [...v.panels, panel] }))
  const move = (at: number, by: number) => change(v => {
    const all = [...v.panels]
    const [one] = all.splice(at, 1)
    all.splice(at + by, 0, one!)
    return { panels: all }
  })

  return (
    <main class="explore">
      <AskBar view={view} change={change} fields={fields} time={time} busy={false} onAgain={() => setTurn(t => t + 1)}
        live={time ? { on: live, title: 'Ask again every 10 seconds', toggle: () => change(v => ({ live: !live, range: 'last' in v.range ? v.range : { last: 3_600_000 } })) } : undefined} />
      {fields && !panels.length && (
        <div class="empty"><h2>An empty dashboard</h2>
          <p class="soft">Begin with panels that fit the fields of {view.index}, or add your own.</p>
          <p class="row"><button class="primary" onClick={() => change({ panels: suggest(fields, !!time) })}>Suggest panels</button><button class="second" onClick={() => setEditing({ at: 0, panel: NEW })}>Add a panel</button></p>
        </div>
      )}
      <div class="panels">
        {fields && panels.map((p, i) => (
          <PanelView key={`${i} ${JSON.stringify(p)}`} palette={palette.current} panel={p} view={view} time={time} fields={fields} turn={turn} change={change} onSignIn={onSignIn}
            onEdit={() => setEditing({ at: i, panel: p })} onMove={by => move(i, by)} first={i === 0} last={i === panels.length - 1} />
        ))}
      </div>
      {fields && panels.length > 0 && (panels.length < PANELS
        ? <p class="add"><button class="second" onClick={() => setEditing({ at: panels.length, panel: NEW })}>Add a panel</button> <span class="soft">The address of this page is the dashboard: save it under Saved, or send it to someone.</span></p>
        : <p class="add soft">A dashboard has at most {PANELS} panels.</p>)}
      {editing && fields && <PanelForm {...editing} isNew={editing.at >= panels.length} fields={fields} time={!!time} onClose={() => setEditing(null)}
        onDone={panel => { put(editing.at, panel); setEditing(null) }} onRemove={() => { change(v => ({ panels: v.panels.filter((_, i) => i !== editing.at) })); setEditing(null) }} />}
    </main>
  )
}

type Props = {
  palette: Map<string, Map<string, number>>
  panel: Panel; view: View; time: Field | null; fields: Field[]; turn: number; first: boolean; last: boolean
  change: Change; onSignIn: () => void; onEdit: () => void; onMove: (by: number) => void
}
type Got = { data: Charted; from: number; to: number; step: number }

function PanelView(p: Props) {
  const { panel, view, time } = p
  const [got, setGot] = useState<Got | null>(null)
  const [error, setError] = useState('')
  const [asTable, setAsTable] = useState(false)
  const [busy, setBusy] = useState(true)
  const exact = (name: string) => p.fields.find(f => f.name === name)?.exact ?? name
  const over = panel.kind === 'line' || panel.kind === 'bars'
  const wrong = missing(panel) || (over && !time ? 'These documents have no time' : '')
  // the two queries side by side: each keeps its own AND and OR
  const query = panel.query && view.query ? `(${view.query}) AND (${panel.query})` : panel.query || view.query
  const scopeKey = encodeView({ ...view, panels: [], columns: [], live: false, page: 'search', query })

  useEffect(() => {
    if (wrong) return
    const stop = new AbortController()
    setBusy(true)
    const now = Date.now()
    const { from, to } = bounds(view.range, now)
    const ms = step(from, to, panel.width === 4 ? 90 : 45)
    api.chart(view.db, {
      scope: scope({ ...view, query }, time, now), metric: metricOf({ ...panel, field: panel.op === 'unique' ? exact(panel.field) : panel.field }),
      ...(over && { over: { interval_ms: ms, time_zone: ZONE } }),
      ...(panel.by && { split: { field: exact(panel.by), size: over ? SERIES : TOP } }),
    }, stop.signal).then(data => { setGot({ data, from, to, step: ms }); setError(''); setBusy(false) }, e => {
      if (stop.signal.aborted) return
      if (e instanceof Refused && e.status === 401) p.onSignIn()
      setError((e as Error).message)
      setBusy(false)
    })
    return () => stop.abort()
  }, [scopeKey, p.turn, wrong, time])

  const onFilter = (f: Filter) => p.change(v => ({ filters: withFilter(v.filters, f) }))
  const note = got && warning(got.data)
  return (
    <section class={`panel-box w${panel.width} ${busy && got ? 'loading' : ''}`}>
      <header>
        <h2 title={nameOf(panel)}>{nameOf(panel)}</h2>
        {over && got && !error && <button class="quiet tool" onClick={() => setAsTable(!asTable)}>{asTable ? 'Chart' : 'Table'}</button>}
        {!p.first && <button class="quiet tool" aria-label="Move forward" title="Move forward" onClick={() => p.onMove(-1)}>←</button>}
        {!p.last && <button class="quiet tool" aria-label="Move back" title="Move back" onClick={() => p.onMove(1)}>→</button>}
        <button class="quiet tool" onClick={p.onEdit}>Edit</button>
      </header>
      {wrong || error ? <p class="error small">{wrong || error}</p> : !got ? <p class={`soft small ${over ? 'room' : ''}`}>Loading…</p>
        : <Shown {...p} got={got} asTable={asTable} onFilter={onFilter} />}
      {note && <p class="small warn-text">{note}</p>}
    </section>
  )
}

function Shown({ panel, got, palette, asTable, fields, change, onFilter }: Props & { got: Got; asTable: boolean; onFilter: (f: Filter) => void }) {
  const { aggregations: a, hits } = got.data
  const count = panel.op === 'count'
  const date = (panel.op === 'min' || panel.op === 'max') && fields.find(f => f.name === panel.field)?.type === 'date'
  const text = (n: number | null) => (n === null ? '–' : date ? moment(n, 1000) : short(n))
  const by = fields.find(f => f.name === panel.by)
  const filterOf = (key: string | number, name: string): Filter => ({ op: 'is', field: by?.exact ?? panel.by, value: by?.type === 'boolean' ? name === 'true' : key })

  if (panel.kind === 'number') {
    const n = count ? (hits?.total?.value ?? 0) : numberOf({ doc_count: 0, ...(a?.m && { m: a.m }) }, false)
    return <p class={`big ${date ? 'date' : ''}`} title={n === null ? '' : String(n)}>{text(n)}</p>
  }
  const parts = (a?.split?.buckets ?? []).map(b => ({ name: String(b.key_as_string ?? b.key), key: b.key, n: numberOf(b, count), points: b.time?.buckets ?? [] }))
  if (panel.kind === 'top') {
    const most = Math.max(...parts.map(x => x.n ?? 0), 0)
    return parts.length ? (
      <ol class="top">{parts.map(x => (
        <li key={x.name}>
          <button class="quiet" title={`Only ${panel.by} ${x.name}`} onClick={() => onFilter(filterOf(x.key, x.name))}><span class="name">{x.name || '(empty)'}</span><b>{text(x.n)}</b></button>
          {!date && <div class="track"><div style={{ width: `${most > 0 ? Math.max(0.5, ((x.n ?? 0) / most) * 100) : 0}%` }} /></div>}
        </li>))}
      </ol>
    ) : <p class="soft small">Nothing found</p>
  }

  const lines = panel.by ? parts : [{ name: nameOf({ ...panel, title: '', query: '' }), key: '', n: null, points: a?.time?.buckets ?? [] }]
  const kept = palette.get(panel.by) ?? new Map<string, number>()
  palette.set(panel.by, kept)
  const colour = colours(kept, lines.map(l => l.name))
  const at = (name: string) => colour.get(name) ?? 0
  lines.sort((a, b) => at(a.name) - at(b.name))
  // all lines stand on the same grid of times
  const any = new Map(lines.flatMap(l => l.points.map(b => [b.key, 0] as const)))
  const times = fill(any, got.from, got.to, got.step).map(b => b.at)
  const series: Series[] = lines.map(l => {
    const points = new Map(l.points.map(b => [b.key, numberOf(b, count)]))
    return { name: l.name || '(empty)', colour: at(l.name), values: times.map(t => points.get(t) ?? (stacks(panel) ? 0 : null)) }
  })
  const rest = panel.by && a?.split?.sum_other_doc_count
  return (
    <>
      {series.length > 1 || panel.by ? (
        <ul class="legend">{lines.map(l => <li key={l.name}><button class="quiet" title={`Only ${panel.by} ${l.name}`} onClick={() => onFilter(filterOf(l.key, l.name))}><span class={`swatch b${at(l.name)}`} /><span class="name">{l.name || '(empty)'}</span></button></li>)}
          {rest ? <li class="soft">and more values, not shown</li> : null}</ul>
      ) : null}
      {!any.size ? <p class="soft small">Nothing found</p> : asTable ? (
        <div class="bars-table"><table>
          <thead><tr><th>Time</th>{series.map(s => <th key={s.name} class="num">{s.name}</th>)}</tr></thead>
          <tbody>{times.map((t, i) => <tr key={t}><td>{moment(t, got.step)}</td>{series.map(s => <td key={s.name} class="num">{text(s.values[i] ?? null)}</td>)}</tr>)}</tbody>
        </table></div>
      ) : <SeriesChart times={times} step={got.step} series={series} stacked={panel.kind === 'bars'} onRange={(from, to) => change({ range: { from: Math.max(from, got.from), to: Math.min(to, got.to) }, live: false })} />}
    </>
  )
}

function PanelForm(p: { panel: Panel; isNew: boolean; fields: Field[]; time: boolean; onDone: (p: Panel) => void; onRemove: () => void; onClose: () => void }) {
  const [panel, setPanel] = useState(p.panel)
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => dialog.current!.showModal(), [])
  const set = (x: Partial<Panel>) => setPanel(old => {
    const next = { ...old, ...x }
    if (x.op && !measurable(p.fields, next.op).some(f => f.name === next.field)) next.field = ''
    if (x.kind) next.width = x.kind === 'number' ? 1 : next.width === 1 ? 2 : next.width
    return next
  })
  const values = useMemo(() => p.fields.filter(f => f.exact && f.type !== 'date'), [p.fields])
  const wrong = missing(panel)
  const split = panel.kind === 'top' || panel.kind === 'line' || (panel.kind === 'bars' && stacks(panel))
  return (
    <dialog ref={dialog} onClose={p.onClose} onClick={e => { if (e.target === dialog.current) dialog.current!.close() }}>
      <form class="panel-form" onSubmit={e => { e.preventDefault(); if (!wrong) p.onDone(tidy(panel)) }}>
        <h1>{p.isNew ? 'Add a panel' : 'Edit the panel'}</h1>
        <label>Show as <select value={panel.kind} onChange={e => set({ kind: e.currentTarget.value as Panel['kind'] })}>{KINDS.filter(([k]) => p.time || k === 'number' || k === 'top').map(([k, name]) => <option key={k} value={k}>{name}</option>)}</select></label>
        <label>Measure <select value={panel.op} onChange={e => set({ op: e.currentTarget.value as Panel['op'] })}>{OPS.map(([o, name]) => <option key={o} value={o}>{name}</option>)}</select></label>
        {panel.op !== 'count' && <label>of the field <FieldSelect fields={measurable(p.fields, panel.op)} value={panel.field} none="Choose a field" onField={field => set({ field })} /></label>}
        {split && <label>{panel.kind === 'top' ? 'for the values of' : 'for each value of'} <FieldSelect fields={values} value={panel.by} none={panel.kind === 'top' ? 'Choose a field' : 'nothing, one line for all'} onField={by => set({ by })} /></label>}
        <label>Only documents with <input type="text" spellcheck={false} placeholder="all, or for example level:error" value={panel.query} onInput={e => set({ query: e.currentTarget.value.trim() })} /></label>
        <label>Name <input type="text" placeholder={nameOf({ ...tidy(panel), title: '' })} value={panel.title} onInput={e => set({ title: e.currentTarget.value })} /></label>
        <label>Width <select value={panel.width} onChange={e => set({ width: Number(e.currentTarget.value) as Panel['width'] })}><option value="1">A quarter</option><option value="2">Half</option><option value="4">All of it</option></select></label>
        <div class="row">
          <button class="primary" disabled={!!wrong}>{wrong || (p.isNew ? 'Add' : 'Done')}</button>
          <button type="button" class="link" onClick={() => dialog.current!.close()}>Cancel</button><span class="space" />
          {!p.isNew && <button type="button" class="link danger" onClick={p.onRemove}>Remove the panel</button>}
        </div>
      </form>
    </dialog>
  )
}

const FieldSelect = (p: { fields: Field[]; value: string; none: string; onField: (name: string) => void }) => (
  <select value={p.value} onChange={e => p.onField(e.currentTarget.value)}>
    <option value="">{p.none}</option>
    {p.value && !p.fields.some(f => f.name === p.value) && <option value={p.value}>{p.value}</option>}
    {p.fields.map(f => <option key={f.name} value={f.name}>{f.name}</option>)}
  </select>
)
