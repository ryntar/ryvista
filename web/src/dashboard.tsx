import { useCallback, useEffect, useMemo, useRef, useState } from 'preact/hooks'
import { api, numberOf, Refused, scope, warning, ZONE, type Ask, type Cell, type Charted } from './api.ts'
import { AskBar, type Change } from './ask.tsx'
import { taken } from './computed.ts'
import { controlled, Controls } from './controls.tsx'
import type { Field } from './fields.ts'
import { Known, useFields } from './known.ts'
import { MapView } from './map.tsx'
import { PanelForm } from './panelform.tsx'
import { changed, colours, EMPTY, HEAT, isMoment, measureName, metricOf, missing, nameOf, overTime, PANELS, SERIES, short, stacks, suggest, WITHIN, type Before, type Measure, type Panel } from './panels.ts'
import { SeriesChart, type Series } from './series.tsx'
import { Heat, Pie, Rows, textOf, timeColumns } from './shapes.tsx'
import { Text } from './text.tsx'
import { timeField, valueOf } from './fields.ts'
import { agoMs, before, beside, bounds, endOf, fill, moment, step, type Ago } from './time.ts'
import { encodeView, withFilter, type Filter, type View } from './view.ts'

const EVERY = 10_000
const fresh = (time: boolean): Panel => (time ? { ...EMPTY, kind: 'line', width: 2 } : EMPTY)

export function Dashboard({ view, change, fields, time, onSignIn, onImport }: { view: View; change: Change; fields: Field[] | null; time: Field | null; onSignIn: () => void; onImport: () => void }) {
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

  const known = useMemo(() => fields && new Known(view.db, view.index, fields, view.computed), [fields, view.db, view.index])
  const put = (at: number, panel: Panel) => change(v => ({ panels: at < v.panels.length ? v.panels.map((p, i) => (i === at ? panel : p)) : [...v.panels, panel] }))
  const move = (at: number, by: number) => change(v => {
    const all = [...v.panels]
    const [one] = all.splice(at, 1)
    all.splice(at + by, 0, one!)
    return { panels: all }
  })

  return (
    <main class="explore">
      <AskBar view={view} change={change} fields={fields} time={time} busy={false} hidden={f => !!fields && controlled(view, fields, f)} onAgain={() => setTurn(t => t + 1)}
        live={time ? { on: live, title: 'Ask again every 10 seconds', toggle: () => change(v => ({ live: !live, range: 'last' in v.range ? v.range : { last: 3_600_000 } })) } : undefined} />
      {fields && panels.length > 0 && <Controls view={view} change={change} fields={fields} time={time} />}
      {fields && !panels.length && (
        <div class="empty"><h2>An empty dashboard</h2>
          <p class="soft">Begin with panels that fit the fields of {view.index}, or add your own.</p>
          <p class="row"><button class="primary" onClick={() => change({ panels: suggest(fields, !!time) })}>Suggest panels</button><button class="second" onClick={() => setEditing({ at: 0, panel: fresh(!!time) })}>Add a panel</button><button class="second" onClick={onImport}>Bring one from Kibana</button></p>
        </div>
      )}
      <div class="panels">
        {known && fields && panels.map((p, i) => (
          <PanelView key={`${i} ${JSON.stringify(p)}`} palette={palette.current} known={known} panel={p} view={view} time={time} fields={fields} turn={turn} change={change} onSignIn={onSignIn}
            onEdit={() => setEditing({ at: i, panel: p })} onMove={by => move(i, by)} first={i === 0} last={i === panels.length - 1} />
        ))}
      </div>
      {fields && panels.length > 0 && (panels.length < PANELS
        ? <p class="add"><button class="second" onClick={() => setEditing({ at: panels.length, panel: fresh(!!time) })}>Add a panel</button> <span class="soft">The address of this page is the dashboard: save it under Saved, or send it to someone.</span></p>
        : <p class="add soft">A dashboard has at most {PANELS} panels.</p>)}
      {editing && fields && known && <PanelForm {...editing} db={view.db} index={view.index} known={known} isNew={editing.at >= panels.length} fields={fields} time={!!time} timeless={view.timeField === '-'} onClose={() => setEditing(null)}
        onDone={panel => { put(editing.at, panel); setEditing(null) }} onRemove={() => { change(v => ({ panels: v.panels.filter((_, i) => i !== editing.at) })); setEditing(null) }} />}
    </main>
  )
}

type Props = {
  palette: Map<string, Map<string, number>>; known: Known
  panel: Panel; view: View; time: Field | null; fields: Field[]; turn: number; first: boolean; last: boolean
  change: Change; onSignIn: () => void; onEdit: () => void; onMove: (by: number) => void
}
type Got = {
  data: Charted; from: number; to: number; step: number
  /** The same for the time it is compared with, and how long before that is. */
  earlier?: Charted; ago: Ago | null
  /** The columns of a heat map that are no times. */
  columns: Cell[]
  /** What is not complete in the answers. */
  said: string
}

function PanelView(p: Props) {
  const { panel, view } = p
  const index = panel.index || view.index
  const { fields, error: unread } = useFields(p.known, index, p.fields, view.index, p.turn, p.onSignIn)
  const [got, setGot] = useState<Got | null>(null)
  const [error, setError] = useState('')
  const [asTable, setAsTable] = useState(false)
  const [busy, setBusy] = useState(true)
  // (a round that comes while the answer of the one before is still awaited is left out: else a slow panel never shows one)
  const waiting = useRef(false)
  const working = useCallback((on: boolean) => { waiting.current = on; setBusy(on) }, [])
  const [turn, setTurn] = useState(p.turn)
  useEffect(() => { if (!waiting.current) setTurn(p.turn) }, [p.turn])
  const time = useMemo(() => (index === view.index ? p.time : fields && timeField(fields, view.timeField === '-' ? '-' : '')), [fields, index, p.time, view.timeField])
  const over = overTime(panel)
  const wrong = missing(panel, !fields || !!time)
  // the two queries side by side: each keeps its own AND and OR, and its own language
  const also = panel.query ? [panel.query] : []
  const scopeKey = encodeView({ ...view, panels: [], columns: [], controls: [], live: false, page: 'search' })
  // (a filter of a field that another index does not have would leave nothing of it)
  const filters = view.filters.filter(f => index === view.index || fields?.some(x => x.name === f.field || x.exact === f.field))
  const computed = fields ? taken(fields, view.computed) : []
  const ignored = fields && filters.length < view.filters.length

  useEffect(() => {
    if (wrong || !fields || panel.kind === 'text' || panel.kind === 'map') return
    const stop = new AbortController()
    working(true)
    load({ ...view, index, also, filters, computed }, panel, fields, time, stop.signal).then(g => { setGot(g); setError(''); working(false) }, e => {
      if (stop.signal.aborted) return
      if (e instanceof Refused && e.status === 401) p.onSignIn()
      setError((e as Error).message)
      working(false)
    })
    return () => { stop.abort(); waiting.current = false }
  }, [scopeKey, turn, wrong, time, fields])

  const onFilter = (f: Filter) => p.change(v => ({ filters: withFilter(v.filters, f) }))
  const notes = panel.kind === 'text' || wrong ? [] : [
    got?.said, ignored && 'Not filtered by a field that these indices do not have',
    p.time && fields && !time && 'These documents have no time: all of them are counted',
  ].filter(x => !!x)
  const name = nameOf(panel)
  return (
    <section class={`panel-box w${panel.width} ${busy && got ? 'loading' : ''} ${name ? '' : 'unnamed'}`}>
      <header>
        <h2 title={name}>{name}</h2>
        {over && got && !error && <button class="quiet tool" onClick={() => setAsTable(!asTable)}>{asTable ? 'Chart' : 'Table'}</button>}
        {!p.first && <button class="quiet tool" aria-label="Move forward" title="Move forward" onClick={() => p.onMove(-1)}>←</button>}
        {!p.last && <button class="quiet tool" aria-label="Move back" title="Move back" onClick={() => p.onMove(1)}>→</button>}
        <button class="quiet tool" onClick={p.onEdit}>Edit</button>
      </header>
      {panel.kind === 'text' ? <Text text={panel.text} />
        : wrong || unread || error ? <p class="error small">{wrong || unread || error}</p>
        : panel.kind === 'map' && fields ? <MapView key={panel.by} db={view.db} field={panel.by} measure={{ op: panel.op, field: panel.op === 'unique' ? exactOf(fields, panel.field) : panel.field }} date={isMoment(fields, panel)} name={measureName(panel)} tall={panel.width === 4 ? 420 : 300}
            stamp={`${scopeKey} ${turn}`} onBusy={working} scope={() => { const now = Date.now(); const { from, to } = bounds(view.range, now); return scope({ ...view, index, also, filters, computed }, time, now, from, to) }} onFilter={onFilter} onSignIn={p.onSignIn} />
        : !got || !fields ? <p class={`soft small ${panel.kind === 'number' ? '' : 'room'}`}>Loading…</p>
        : <Shown {...p} fields={fields} time={time} got={got} asTable={asTable} onFilter={onFilter} />}
      {notes.map(n => <p key={n} class="small warn-text">{n}</p>)}
    </section>
  )
}

const exactOf = (fields: Field[], name: string) => fields.find(f => f.name === name)?.exact ?? name
const agoOf = (b: Before, length: number): Ago | null => ({ '': null, same: { ms: length }, day: { days: 1 }, week: { days: 7 } })[b]

async function load(view: View & { also: string[] }, panel: Panel, fields: Field[], time: Field | null, signal: AbortSignal): Promise<Got> {
  const now = Date.now()
  const { from, to } = bounds(view.range, now)
  const over = overTime(panel)
  const byTime = over || (panel.kind === 'heat' && !panel.and)
  const ms = step(from, to, (over ? 45 : 28) * (panel.width === 4 ? 2 : 1))
  const metric = (m: Measure) => metricOf({ ...m, field: m.op === 'unique' ? exactOf(fields, m.field) : m.field })
  const ago = time ? agoOf(panel.before, to - from) : null
  const size = { line: SERIES, bars: SERIES, pie: SERIES, heat: HEAT, top: panel.rows, table: panel.rows, number: 1, text: 1, map: 1 }[panel.kind]
  const ask: Ask = {
    scope: scope(view, time, now, from, to), metric: metric(panel),
    ...(panel.more.length && { more: panel.more.map(metric) }),
    ...(byTime && { over: { interval_ms: ms, time_zone: ZONE } }),
    ...(panel.by && { split: { field: exactOf(fields, panel.by), size } }),
  }
  const send = (body: Ask) => api.chart(view.db, body, signal)
  let columns: Cell[] = []
  let said = ''
  if (panel.and) {
    const field = exactOf(fields, panel.and)
    if (panel.kind === 'heat') {
      // first the columns, so that each row has the same ones
      const first = await send({ ...ask, split: { field, size: HEAT } })
      columns = first.aggregations?.split?.buckets ?? []
      said = warning(first)
      if (!columns.length) return { data: first, from, to, step: ms, ago, columns, said }
      const kind = fields.find(f => f.name === panel.and)
      ask.and = { field, values: columns.map(c => valueOf(kind, c)) }
    } else ask.and = { field, size: WITHIN }
  }
  const [data, earlier] = await Promise.all([send(ask), ago ? send({ ...ask, ...(ask.over && { over: { ...ask.over, offset_ms: -agoMs(ago) } }), scope: scope(view, time, now, before(from, ago), before(to, ago)) }) : undefined])
  const then = earlier ? warning(earlier) : ''
  said = warning(data) || said || (then && `The time it is compared with: ${then}`)
  return { data, from, to, step: ms, ago, columns, said, ...(earlier && { earlier }) }
}

function Shown({ panel, got, palette, asTable, fields, time, change, onFilter }: Props & { got: Got; asTable: boolean; onFilter: (f: Filter) => void }) {
  const { aggregations: a, hits } = got.data
  const count = panel.op === 'count'
  const textIn = (n: number | null, m: Measure) => (n === null ? '–' : isMoment(fields, m) ? moment(n, 1000) : short(n))
  const text = (n: number | null) => textIn(n, panel)
  const date = isMoment(fields, panel)
  const pick = (name: string) => (b: Cell) => { const field = fields.find(f => f.name === name); onFilter({ op: 'is', field: field?.exact ?? name, value: valueOf(field, b) }) }
  const onBy = pick(panel.by)
  const range = (from: number, to: number) => change({ range: { from: Math.max(from, got.from), to: Math.min(to, got.to) }, live: false })
  const whole = (c: Charted) => (count ? (c.hits?.total?.value ?? 0) : numberOf({ doc_count: 0, ...(c.aggregations?.m && { m: c.aggregations.m }) }, false))
  const earlier = { '': '', same: 'the time before', day: 'the day before', week: 'the week before' }[panel.before]

  if (panel.kind === 'number') {
    const n = whole(got.data)
    const then = got.earlier ? whole(got.earlier) : null
    const how = date ? '' : changed(n, then)
    return <>
      <p class={`big ${date ? 'date' : ''}`} title={n === null ? '' : String(n)}>{text(n)}</p>
      {got.earlier && <p class="soft small">{how ? <><b>{how}</b> {/same|much/.test(how) ? 'as' : 'than'} {earlier} ({text(then)})</> : `${text(then)} ${earlier}`}</p>}
    </>
  }

  const buckets = a?.split?.buckets ?? []
  const parts = buckets.map(b => ({ name: textOf(b), bucket: b as Cell, n: numberOf(b, count), points: b.time?.buckets ?? [] }))
  if (panel.kind === 'table') return <Rows panel={panel} parts={buckets} text={textIn} onPick={onBy} onSecond={pick(panel.and)} />
  if (panel.kind === 'top') {
    const most = Math.max(...parts.map(x => x.n ?? 0), 0)
    return parts.length ? (
      <ol class="top">{parts.map(x => (
        <li key={x.name}>
          <button class="quiet" title={`Only ${panel.by} ${x.name}`} onClick={() => onBy(x.bucket)}><span class="name">{x.name || '(empty)'}</span><b>{text(x.n)}</b></button>
          {!date && <div class="track"><div style={{ width: `${most > 0 ? Math.max(0.5, ((x.n ?? 0) / most) * 100) : 0}%` }} /></div>}
        </li>))}
      </ol>
    ) : <p class="soft small">Nothing found</p>
  }
  // all rows and lines stand on the same grid of times
  const grid = (points: { key: number }[]) => fill(new Map(points.map(b => [b.key, 0] as const)), got.from, got.to, got.step).map(b => b.at)
  if (panel.kind === 'heat') {
    const times = panel.and ? [] : grid(parts.flatMap(x => x.points))
    const rows = buckets.map((b, i) => {
      const at = new Map(parts[i]!.points.map(x => [x.key, numberOf(x, count)]))
      return { name: textOf(b), onPick: () => onBy(b), cells: panel.and ? (b.and?.buckets ?? []).map(c => (c.doc_count ? numberOf(c, count) : stacks(panel) ? 0 : null)) : times.map(t => at.get(t) ?? (stacks(panel) ? 0 : null)) }
    })
    const columns = panel.and ? got.columns.map(c => ({ name: textOf(c), title: textOf(c), onPick: () => pick(panel.and)(c) })) : timeColumns(times, got.step, (t, i) => range(t, endOf(times, i, got.step)))
    return <Heat name={panel.and ? panel.and : (time?.name ?? '')} rows={rows} columns={columns} numbers={!!panel.and} text={text} adds={stacks(panel)} date={date} />
  }

  const split = panel.by !== ''
  const kept = palette.get(panel.by) ?? new Map<string, number>()
  palette.set(panel.by, kept)
  const lines = split ? parts : [{ name: nameOf({ ...panel, title: '', query: '', index: '' }), bucket: { doc_count: 0 } as Cell, n: null, points: a?.time?.buckets ?? [] }]
  const colour = colours(kept, lines.map(l => l.name))
  const at = (name: string) => colour.get(name) ?? 0
  if (panel.kind === 'pie') {
    return <Pie parts={parts.map(x => ({ name: x.name, n: x.n ?? 0, colour: at(x.name), onPick: () => onBy(x.bucket) }))} whole={(count ? hits?.total?.value : whole(got.data)) ?? 0} text={text} />
  }
  lines.sort((a, b) => at(a.name) - at(b.name))
  const any = lines.flatMap(l => l.points)
  const old = got.earlier?.aggregations?.time?.buckets ?? []
  const times = grid(any)
  const series: Series[] = lines.map(l => {
    const points = new Map(l.points.map(b => [b.key, numberOf(b, count)]))
    return { name: l.name || '(empty)', colour: at(l.name), values: times.map(t => points.get(t) ?? (stacks(panel) ? 0 : null)) }
  })
  if (got.earlier) {
    // (its bars were asked for where ours begin)
    const then = beside(times, old, got.step, got.ago!).map(b => (b ? numberOf(b, count) : null))
    series.push({ name: earlier[0]!.toUpperCase() + earlier.slice(1), colour: -1, values: then.map(n => n ?? (stacks(panel) ? 0 : null)) })
  }
  const rest = split && a?.split?.sum_other_doc_count
  const swatch = (c: number) => `swatch ${c < 0 ? 'past' : `b${c}`}`
  return (
    <>
      {split ? (
        <ul class="legend">{lines.map(l => <li key={l.name}><button class="quiet" title={`Only ${panel.by} ${l.name}`} onClick={() => onBy(l.bucket)}><span class={swatch(at(l.name))} /><span class="name">{l.name || '(empty)'}</span></button></li>)}
          {rest ? <li class="soft">and more values, not shown</li> : null}</ul>
      ) : series.length > 1 && <ul class="legend">{series.map((s, i) => <li key={i} class="line-of"><span class={swatch(s.colour)} /><span class="name">{i ? s.name : 'Now'}</span></li>)}</ul>}
      {!any.length && !old.length ? <p class="soft small">Nothing found</p> : asTable ? (
        <div class="bars-table"><table>
          <thead><tr><th>Time</th>{series.map(s => <th key={s.name} class="num">{s.name}</th>)}</tr></thead>
          <tbody>{times.map((t, i) => <tr key={t}><td>{moment(t, got.step)}</td>{series.map(s => <td key={s.name} class="num">{text(s.values[i] ?? null)}</td>)}</tr>)}</tbody>
        </table></div>
      ) : <SeriesChart times={times} step={got.step} series={series} stacked={panel.kind === 'bars'} date={date} onRange={range} />}
    </>
  )
}
