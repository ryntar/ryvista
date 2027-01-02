import { useCallback, useEffect, useMemo, useRef, useState } from 'preact/hooks'
import { api, numberOf, Refused, ZONE, type Alert, type Alerted, type AlertList, type Target } from './api.ts'
import type { Change } from './ask.tsx'
import { withComputed } from './computed.ts'
import { beside } from './dialog.ts'
import { readFields, type Field } from './fields.ts'
import { FieldSelect, FormulaInput } from './panelform.tsx'
import { measurable, metricOf, opName, opOf, OPS, short, stacks, type Op, SERIES } from './panels.ts'
import { SeriesChart } from './series.tsx'
import { Sure } from './sure.tsx'
import { TargetForm, wayOf } from './targets.tsx'
import { endOf, fill, moment, stepName } from './time.ts'
import { decodeView, START, words, withFilter, type View } from './view.ts'

const MINUTE = 60_000
const LAST = [1, 5, 10, 15, 30, 60, 180, 720, 1440, 10_080].map(m => m * MINUTE)
const EVERY = [10_000, 30_000, MINUTE, 5 * MINUTE, 15 * MINUTE, 60 * MINUTE, 1440 * MINUTE]
/** How many pieces of time the form shows, to choose a limit by. */
const PIECES = 48
/** So many values of a field are listed. */
const SHOWN = 100
const length = (ms: number) => { const name = stepName(ms); return /^\d/.test(name) ? name : `1 ${name}` }
const on = (n: number) => moment(n, 1000)
/** What is written between two looks, and before the time of the second one, is seen by neither. */
const gap = (a: Alert) => (a.every_ms > a.last_ms ? `It looks every ${stepName(a.every_ms)}, and only at the last ${stepName(a.last_ms)}: what comes in between is not seen.` : '')

export const ringing = (l: AlertList | null) => l?.alerts.filter(a => a.alert.on && (a.status.state === 'ringing' || a.status.state === 'failed')).length ?? 0

/** What is watched, whether it rings, and whom it tells. */
export function Alerts({ list, onChange, change }: { list: AlertList; onChange: () => void; change: Change }) {
  const [editing, setEditing] = useState<Alert | null>(null)
  const [target, setTarget] = useState<Target | 'new' | null>(null)
  const [error, setError] = useState('')
  const run = (what: Promise<unknown>) => void what.then(() => { setError(''); onChange() }, e => setError((e as Error).message))
  const mac = /Mac/.test(navigator.userAgent)
  return (
    <main class="overview alerts">
      {error && <p class="banner error" role="alert">{error}</p>}
      {!list.alerts.length ? <div class="empty"><h2>No alerts yet</h2>
        <p class="soft">{list.changeable ? 'Search for what should not happen, for example level:error, and press "Alert" above the results.' : 'Alerts are set in the config file of Ryvista.'}</p>
        {list.changeable && <button class="primary" onClick={() => change({ page: 'search' })}>Go to the search</button>}</div>
      : <ul class="alert-list">{list.alerts.map(a => <One key={a.alert.name} {...a} changeable={list.changeable} onEdit={() => setEditing(a.alert)}
          onTurn={() => run(api.putAlert(a.alert.name, { ...a.alert, on: !a.alert.on }))} onRemove={() => run(api.removeAlert(a.alert.name))}
          onOpen={group => {
            const v: View = a.alert.view ? decodeView(a.alert.view) : { ...START, db: a.alert.db, index: a.alert.index, query: a.alert.query, filters: a.alert.filters }
            change({ ...v, page: 'search', range: { last: Math.max(a.alert.last_ms, 15 * MINUTE) }, ...(group !== undefined && a.alert.by && { filters: withFilter(v.filters, { op: 'is', field: a.alert.by, value: group }) }) })
          }} />)}</ul>}
      {list.changeable && <>
        <section class="targets"><h2>Messages go to</h2>
          <ul><li><b>This computer</b><span class="soft">always, as a message of the system</span></li>
            {list.targets.map(t => <li key={t.name}><b>{t.name}</b><span class="soft">{wayOf(t)}</span><button class="quiet" onClick={() => setTarget(t)}>Change</button></li>)}</ul>
          <button class="second" onClick={() => setTarget('new')}>Add Telegram, mail or a web address</button></section>
        <p class="soft small">Ryvista checks alerts itself, while it is open{mac ? '. On this Mac it stays open when you close its window: quit it with ⌘Q' : ', also when its window is minimized'}. To be told at any time, run Ryvista on a server and write the alerts into its config file.</p>
      </>}
      {editing && <AlertForm alert={editing} old={editing.name} targets={list.targets} onClose={() => setEditing(null)} onDone={() => { setEditing(null); onChange() }} />}
      {target && <TargetForm {...(target !== 'new' && { old: target })} onClose={() => setTarget(null)} onDone={() => { setTarget(null); onChange() }} />}
    </main>
  )
}

const measured = (a: Alert) => {
  const { op, field } = opOf(a.metric)
  return op === 'count' ? 'documents' : op === 'formula' ? `as ${field}` : `${opName(op).toLowerCase()} of ${field}`
}

function One({ alert: a, status: s, changeable, onEdit, onTurn, onRemove, onOpen }: Alerted & { changeable: boolean; onEdit: () => void; onTurn: () => void; onRemove: () => void; onOpen: (group?: string) => void }) {
  const [open, setOpen] = useState(false)
  const state = !a.on ? 'off' : s.state
  const name = { off: 'Switched off', new: 'Not checked yet', quiet: 'Quiet', ringing: 'Ringing', failed: 'Not checked' }[state]
  return (
    <li class={`alert is-${state}`}>
      <div class="row"><span class="state">{name}</span><h2>{a.name}</h2><span class="space" />
        <button class="quiet" onClick={() => onOpen()}>Show the documents</button>
        {changeable && <><button class="quiet" onClick={onTurn}>{a.on ? 'Switch off' : 'Switch on'}</button><button class="quiet" onClick={onEdit}>Edit</button></>}</div>
      <p class="soft">{a.above ? 'More' : 'Less'} than <b>{short(a.limit)}</b> {measured(a)} in the last {stepName(a.last_ms)}{a.by && <>, for any <b>{a.by}</b></>}, {a.index} in {a.db}{a.query && <>, <code>{a.query}</code></>}{a.filters.map(f => `, ${words(f)[0]}${f.field}${words(f)[1]}`)}. Checked every {stepName(a.every_ms)}{a.send.length > 0 && `, tells ${a.send.join(', ')}`}.</p>
      {a.on && s.warning && <p class="warn-text">It cannot ring: {s.warning}.</p>}
      {a.on && s.partly && <p class="warn-text">Not all are watched: {s.partly}.</p>}
      {a.on && gap(a) && <p class="warn-text">{gap(a)}</p>}
      {a.on && !s.error && s.groups.length > 0 && <ul class="groups small">{s.groups.slice(0, SHOWN).map(g => <li key={g.name}><button class="link" title="Show its documents" onClick={() => onOpen(g.name)}>{g.name || '(empty)'}</button> <b>{short(g.value)}</b> <span class="soft">since {on(g.since)}</span></li>)}{s.groups.length > SHOWN && <li class="soft">and {s.groups.length - SHOWN} more</li>}</ul>}
      {a.on && (s.error ? <p class="error">{s.error}</p> : s.checked > 0 && <p><b>{s.value === null ? 'Nothing to measure' : a.by ? `${a.above ? 'At most' : 'At least'} ${short(s.value)}` : short(s.value)}</b> <span class="soft">at {on(s.checked)}, {name.toLowerCase()} since {on(s.since)}</span></p>)}
      <p class="row small">{s.log.length > 0 && <button class="link" aria-expanded={open} onClick={() => setOpen(!open)}>What happened</button>}<span class="space" />{open && changeable && <Sure label="Remove this alert" ask={`Nobody is told of "${a.name}" any longer.`} yes="Remove it" onYes={onRemove} />}</p>
      {open && <ul class="log small">{s.log.map((l, i) => <li key={i}><span class="soft">{on(l.at)}</span> {l.text}</li>)}</ul>}
    </li>
  )
}

export function AlertForm(p: { alert: Alert; old?: string; targets: Target[]; onDone: () => void; onClose: () => void }) {
  const [a, setA] = useState(p.alert)
  const [fields, setFields] = useState<Field[]>([])
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => dialog.current!.showModal(), [])
  useEffect(() => { api.fields(a.db, a.index).then(c => setFields(withComputed(readFields(c), (a.computed ?? []).map(x => ({ ...x, type: 'double' })))), e => setError((e as Error).message)) }, [])
  const set = (x: Partial<Alert>) => setA(old => ({ ...old, ...x }))
  const { op, field } = opOf(a.metric)
  const measure = (op: Op, name: string) => set({ metric: metricOf({ op, field: op === 'count' ? '' : op === 'formula' ? (a.metric.op === 'formula' ? name : '') : measurable(fields, op).some(f => f.name === name) ? name : '' }) })
  const missing = op !== 'count' && !field
  const exact = { ...a, metric: op === 'unique' ? metricOf({ op, field: fields.find(f => f.name === field)?.exact ?? field }) : a.metric }
  const send = async (e: Event) => {
    e.preventDefault()
    setBusy(true)
    try { await api.putAlert(p.old, { ...exact, name: a.name.trim() }); p.onDone() } catch (e) { setError((e as Error).message); setBusy(false) }
  }
  const pick = (all: number[], now: number) => (all.includes(now) ? all : [...all, now].sort((x, y) => x - y))
  return (
    <dialog ref={dialog} onClose={p.onClose} {...beside}>
      <form class="panel-form" onSubmit={send}>
        <h1>{p.old === undefined ? 'Tell me when' : 'Edit the alert'}</h1>
        <label>this <select value={op} onChange={e => measure(e.currentTarget.value as Op, field)}>{[...OPS, ...(OPS.some(([o]) => o === op) ? [] : [[op, opName(op)] as const])].map(([o, name]) => <option key={o} value={o}>{name}</option>)}</select></label>
        {op === 'formula' ? <FormulaInput value={field} onValue={f => measure(op, f)} /> : op !== 'count' && <label>of the field <FieldSelect fields={measurable(fields, op)} value={field} none="Choose a field" onField={f => measure(op, f)} /></label>}
        <label>for <FieldSelect fields={fields.filter(f => f.exact && f.type !== 'date')} value={fields.find(f => f.exact === a.by)?.name ?? a.by ?? ''} none="everything together" onField={f => setA(({ by: _, ...old }) => (f ? { ...old, by: fields.find(x => x.name === f)?.exact ?? f } : old))} />{a.by && <span class="soft small">Each value is measured for itself, and the message says which one it is.{!a.above && ' One that had documents today and has none now counts as 0, until it has some again.'}</span>}</label>
        <div class="row two">
          <select aria-label="More or less"  value={a.above ? 'more' : 'less'} onChange={e => set({ above: e.currentTarget.value === 'more' })}><option value="more">more than</option><option value="less">less than</option></select>
          <input type="number" step="any" required aria-label="The limit" value={Number.isNaN(a.limit) ? '' : a.limit} onInput={e => set({ limit: e.currentTarget.value === '' ? NaN : Number(e.currentTarget.value) })} />
        </div>
        <label>in the last <select value={a.last_ms} onChange={e => { const last_ms = Number(e.currentTarget.value); set({ last_ms, every_ms: a.every_ms <= last_ms ? a.every_ms : EVERY.findLast(ms => ms <= last_ms) ?? a.every_ms }) }}>{pick(LAST, a.last_ms).map(ms => <option key={ms} value={ms}>{length(ms)}</option>)}</select></label>
        {!missing && <Before alert={exact} />}
        <label>Only documents with <input type="text" spellcheck={false} placeholder="all, or for example level:error" value={a.query} onInput={e => set({ query: e.currentTarget.value })} /></label>
        {a.filters.length > 0 && <p class="small soft">and {a.filters.map(f => `${words(f)[0]}${f.field}${words(f)[1]}`).join(', ')}</p>}
        <label>Check it every <select value={a.every_ms} onChange={e => set({ every_ms: Number(e.currentTarget.value) })}>{pick(EVERY, a.every_ms).map(ms => <option key={ms} value={ms}>{length(ms)}</option>)}</select></label>
        {gap(a) && <p class="small warn-text">{gap(a)}</p>}
        {p.targets.length > 0 && <fieldset><legend>Tell this computer and</legend>{p.targets.map(t => <label key={t.name} class="row"><input type="checkbox" checked={a.send.includes(t.name)} onChange={e => set({ send: e.currentTarget.checked ? [...a.send, t.name] : a.send.filter(s => s !== t.name) })} />{t.name}</label>)}</fieldset>}
        <label>Name <input type="text" required maxLength={100} placeholder="for example: Many errors in the shop" value={a.name} onInput={e => set({ name: e.currentTarget.value })} /></label>
        {error && <p class="error" role="alert">{error}</p>}
        <div class="row"><button class="primary" disabled={busy || missing}>{missing ? (op === 'formula' ? 'Write the formula' : 'Choose the field to measure') : p.old === undefined ? 'Watch this' : 'Save'}</button><button type="button" class="link" onClick={() => dialog.current!.close()}>Cancel</button></div>
      </form>
    </dialog>
  )
}

/** What the number was before, in pieces of the same length: a limit is hard to choose without it. */
function Before({ alert: a }: { alert: Alert }) {
  const [got, setGot] = useState<{ times: number[]; lines: { name: string; values: (number | null)[] }[]; step: number; /** Which of them lie in that time as a whole. */ whole: boolean[] } | null>(null)
  const [error, setError] = useState('')
  const op = opOf(a.metric).op
  const key = JSON.stringify([a.db, a.index, a.query, a.filters, a.metric, a.last_ms, a.by])
  useEffect(() => {
    const stop = new AbortController()
    const timer = setTimeout(() => {
      const to = Date.now()
      const from = to - PIECES * a.last_ms
      const scope = { index: a.index, query: a.query, zone: a.zone ?? '', filters: a.filters, ...(a.computed && { computed: a.computed }), time: { field: a.time_field, nanos: a.nanos, from, to } }
      api.chart(a.db, { scope, metric: a.metric, over: { interval_ms: a.last_ms, time_zone: ZONE }, ...(a.by && { split: { field: a.by, size: SERIES } }) }, stop.signal).then(r => {
        const all = a.by ? (r.aggregations?.split?.buckets ?? []).map(b => ({ name: String(b.key_as_string ?? b.key), points: b.time?.buckets ?? [] })) : [{ name: 'Measured', points: r.aggregations?.time?.buckets ?? [] }]
        const times = fill(new Map(all.flatMap(l => l.points.map(b => [b.key, 0] as const))), from, to, a.last_ms).map(b => b.at)
        setError('')
        setGot({ times, step: a.last_ms, whole: times.map((t, i) => t >= from && endOf(times, i, a.last_ms) <= to), lines: all.map(l => {
          const points = new Map(l.points.map(b => [b.key, numberOf(b, op === 'count')]))
          return { name: l.name, values: times.map(t => points.get(t) ?? (stacks({ op }) ? 0 : null)) }
        }) })
      }, e => { if (!stop.signal.aborted) { setGot(null); setError((e as Error).message) } })
    }, 250)
    return () => { clearTimeout(timer); stop.abort() }
  }, [key])
  const series = useMemo(() => got && [...got.lines.map((l, colour) => ({ ...l, colour })), ...(Number.isFinite(a.limit) ? [{ name: 'Limit', colour: -1, values: got.times.map(() => a.limit) }] : [])], [got, a.limit])
  if (error) return <p class="small error before">It cannot be shown what it was before: {error}</p>
  if (!got || !series) return <p class="soft small before">Looking at what it was before…</p>
  const passed = (v: number | null | undefined) => v != null && (a.above ? v > a.limit : v < a.limit)
  // (the first and the last piece are not there as a whole: they would always be below a limit)
  const pieces = got.whole.filter(Boolean).length
  const over = got.times.filter((_, i) => got.whole[i] && got.lines.some(l => passed(l.values[i]))).length
  return (
    <div class="before">{a.by && <ul class="legend">{got.lines.map((l, i) => <li key={l.name} class="line-of"><span class={`swatch b${i}`} /><span class="name">{l.name || '(empty)'}</span></li>)}</ul>}<SeriesChart times={got.times} step={got.step} series={series} stacked={false} onRange={() => {}} />
      <p class="soft small">{Number.isFinite(a.limit) ? (over ? `It would have been over the limit in ${over} of these ${pieces} pieces of time.` : 'It would not have rung in this time.').replace('over', a.above ? 'over' : 'below') : 'This is what it was before.'}</p></div>
  )
}

/** The alerts, asked for again and again while the page is open. */
export function useAlerts(shown: boolean, often: boolean): [AlertList | null, () => void] {
  const [list, setList] = useState<AlertList | null>(null)
  const ask = useCallback(() => { api.alerts().then(setList, e => e instanceof Refused && e.status === 0 && setList(null)) }, [])
  useEffect(() => {
    if (!shown) return
    ask()
    const timer = setInterval(() => document.visibilityState === 'visible' && ask(), often ? 3000 : 15_000)
    return () => clearInterval(timer)
  }, [shown, often])
  return [list, ask]
}
