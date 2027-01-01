import { useCallback, useEffect, useMemo, useRef, useState } from 'preact/hooks'
import { api, Refused, scope, warning, type Info, type Setup } from './api.ts'
import { Chart } from './chart.tsx'
import { readFields, show, timeField, usualColumns, type Field } from './fields.ts'
import { EVERY, Follower, merge, nameOf, timeOf, type Hit } from './live.ts'
import { IndexList, Popover, SignIn, TimePicker } from './pickers.tsx'
import { Sidebar } from './sidebar.tsx'
import { Table } from './table.tsx'
import { bounds, fill, step } from './time.ts'
import { decodeView, encodeView, START, withFilter, type Filter, type View } from './view.ts'

const PAGE = 100
/** How many rows the live view keeps. */
const KEEP = 1000
const number = new Intl.NumberFormat('en')

type Bars = { bars: { at: number; n: number }[]; step: number; from: number; to: number }
type Patch = Partial<View> | ((v: View) => Partial<View>)

/** The view, kept in the address. */
function useView(): [View, (p: Patch, replace?: boolean) => void] {
  const [view, setView] = useState(() => decodeView(location.hash))
  const now = useRef(view)
  useEffect(() => {
    const back = () => { now.current = decodeView(location.hash); setView(now.current) }
    addEventListener('popstate', back)
    return () => removeEventListener('popstate', back)
  }, [])
  const change = useCallback((p: Patch, replace = false) => {
    const next = { ...now.current, ...(typeof p === 'function' ? p(now.current) : p) }
    const hash = encodeView(next)
    if (hash === encodeView(now.current)) return
    now.current = next
    history[replace ? 'replaceState' : 'pushState'](null, '', hash)
    setView(next)
  }, [])
  return [view, change]
}

export function App() {
  const [view, change] = useView()
  const [setup, setSetup] = useState<Setup | null>(null)
  const [info, setInfo] = useState<Info | null>(null)
  const [error, setError] = useState('')
  const [visit, setVisit] = useState(0)
  useEffect(() => { api.setup().then(setSetup, e => setError(e.message)) }, [])
  useEffect(() => {
    if (setup && !setup.databases.includes(view.db)) change({ db: setup.databases[0]!, ...(view.db ? { index: '' } : {}) }, true)
  }, [setup, view.db])
  const db = setup?.databases.includes(view.db) ? view.db : ''
  useEffect(() => {
    if (!db) return
    let gone = false
    setInfo(null)
    setError('')
    api.info(db).then(i => gone || setInfo(i), e => gone || setError(e.message))
    return () => { gone = true }
  }, [db, visit])
  useEffect(() => { document.title = view.index ? `${view.index} · Ryvista` : 'Ryvista' }, [view.index])
  const again = useCallback(() => setVisit(n => n + 1), [])

  const product = info?.product === 'Ryntar' ? 'Ryntar' : info?.product && `${info.product} ${info.version}`
  return (
    <>
      <header>
        <a class="brand" href="#" onClick={e => { e.preventDefault(); change({ ...START, db: view.db }) }}><img src="/icon.svg" alt="" width="22" height="22" />Ryvista</a>
        {setup && setup.databases.length > 1
          ? <select aria-label="Database" value={db} onChange={e => change({ ...START, db: e.currentTarget.value })}>{setup.databases.map(d => <option key={d}>{d}</option>)}</select>
          : <span class="soft name">{db}</span>}
        {product && <span class="soft product">{product}</span>}
        <span class="space" />
        {info?.signed_in && <button class="quiet" onClick={() => api.logout(db).then(again)}>Sign out</button>}
        <Theme />
      </header>
      {error ? <main class="center"><div class="card message" role="alert"><h1>{db ? `No connection to ${db}` : 'Something is wrong'}</h1><p>{error}</p><button class="primary" onClick={() => (setup ? again() : location.reload())}>Try again</button></div></main>
        : !setup || !info ? <main class="center"><p class="soft">Connecting…</p></main>
        : info.state === 'sign_in' ? <main class="center"><SignIn db={db} onDone={again} /></main>
        : !view.index ? <main class="center"><div class="card choose"><h1>What do you want to look at?</h1><IndexList db={db} index="" onIndex={index => change({ index })} /></div></main>
        : <Explore key={`${db}/${visit}`} setup={setup} view={view} change={change} onSignIn={again} />}
    </>
  )
}

function Explore({ setup, view, change, onSignIn }: { setup: Setup; view: View; change: (p: Patch, replace?: boolean) => void; onSignIn: () => void }) {
  const { db, index } = view
  const [fields, setFields] = useState<{ index: string; list: Field[] } | null>(null)
  const [hits, setHits] = useState<Hit[] | null>(null)
  const [cursor, setCursor] = useState<{ pit: string; after: unknown[] } | null>(null)
  const [chart, setChart] = useState<Bars | null>(null)
  const [total, setTotal] = useState<number | null>(null)
  const [busy, setBusy] = useState(false)
  const [moreBusy, setMoreBusy] = useState(false)
  const [error, setError] = useState('')
  const [note, setNote] = useState('')
  const [newest, setNewest] = useState<number | null>(null)
  const [turn, setTurn] = useState(0)
  const [live, setLive] = useState<{ count: number; behind: boolean } | null>(null)
  const [text, setText] = useState(view.query)
  const [side, setSide] = useState(false)
  const pit = useRef('')
  const running = useRef<AbortController | null>(null)

  const failed = useCallback((e: unknown) => {
    if ((e as Error).name === 'AbortError') return
    if (e instanceof Refused && e.status === 401) onSignIn()
    else setError((e as Error).message)
  }, [onSignIn])
  const leave = useCallback(() => { if (pit.current) { api.close(db, pit.current); pit.current = '' } }, [db])

  useEffect(() => setText(view.query), [view.query])
  useEffect(() => {
    const stop = new AbortController()
    setFields(null); setHits(null); setChart(null); setTotal(null); setError('')
    api.fields(db, index, stop.signal).then(c => setFields({ index, list: readFields(c) }), failed)
    return () => stop.abort()
  }, [db, index])

  const list = fields?.index === index ? fields.list : null
  const time = useMemo(() => (list ? timeField(list, view.timeField) : null), [list, view.timeField])
  const columns = useMemo(() => (view.columns.length ? view.columns : list ? usualColumns(list) : []), [list, view.columns.join('\n')])

  const draw = useCallback(async (signal: AbortSignal) => {
    if (!time) { setChart(null); return }
    const now = Date.now()
    const { from, to } = bounds(view.range, now)
    const ms = step(from, to, innerWidth < 700 ? 40 : 90)
    const r = await api.histogram(db, scope(view, time, now), ms, signal)
    const counts = new Map((r.aggregations?.time?.buckets ?? []).map(b => [b.key, b.doc_count]))
    setChart({ bars: fill(counts, from, to, ms), step: ms, from, to })
    setTotal(r.hits?.total?.value ?? 0)
    const w = warning(r)
    if (w) setNote(w)
  }, [db, time, view])

  const wanted = encodeView({ ...view, columns: [], live: false })
  useEffect(() => {
    if (!list) return
    running.current?.abort()
    const stop = (running.current = new AbortController())
    leave()
    setBusy(true); setError(''); setNote(''); setNewest(null)
    const now = Date.now()
    const table = api.search(db, { scope: scope(view, time, now), size: PAGE, oldest_first: view.oldestFirst }, stop.signal).then(async r => {
      if (stop.signal.aborted) { if (r.pit_id) api.close(db, r.pit_id); return }
      const found = r.hits?.hits ?? []
      pit.current = r.pit_id ?? ''
      setHits(found)
      setCursor(found.length === PAGE && r.pit_id ? { pit: r.pit_id, after: found.at(-1)!.sort } : null)
      const w = warning(r)
      if (w) setNote(w)
      if (!found.length && time) {
        // nothing here: say where the documents are
        const any = await api.search(db, { scope: scope(view, time, now, 0), size: 1 }, stop.signal).catch(() => null)
        if (any?.pit_id) api.close(db, any.pit_id)
        const hit = any?.hits?.hits?.[0]
        if (hit && !stop.signal.aborted) setNewest(timeOf(hit))
      }
    })
    Promise.all([table, draw(stop.signal)]).catch(e => { if (!stop.signal.aborted) { failed(e); setHits([]); setCursor(null); setChart(null); setTotal(null) } })
      .finally(() => { if (!stop.signal.aborted) setBusy(false) })
    return () => stop.abort()
  }, [wanted, list, time, turn])
  useEffect(() => { addEventListener('pagehide', leave); return () => { removeEventListener('pagehide', leave); leave() } }, [leave])

  const more = async () => {
    if (!cursor || moreBusy || busy) return
    const signal = running.current?.signal
    setMoreBusy(true)
    try {
      const r = await api.search(db, { scope: scope(view, time, Date.now()), size: PAGE, oldest_first: view.oldestFirst, cursor }, signal)
      if (!signal?.aborted) {
        const found = r.hits?.hits ?? []
        pit.current = r.pit_id ?? pit.current
        setHits(h => [...(h ?? []), ...found])
        setCursor(found.length === PAGE ? { pit: r.pit_id ?? cursor.pit, after: found.at(-1)!.sort } : null)
      }
    } catch (e) {
      if (!signal?.aborted) {
        setCursor(null)
        if (e instanceof Refused && e.status === 404) setNote('This list was left for more than two minutes. Search again to read on.')
        else failed(e)
      }
    }
    setMoreBusy(false)
  }

  // the live view: only newest first, and up to now
  const following = view.live && !!time && !view.oldestFirst && 'last' in view.range
  const rows = useRef<Hit[]>([])
  rows.current = hits ?? []
  const ready = !busy && hits !== null && !error
  useEffect(() => {
    if (!following || !ready) return
    const stop = new AbortController()
    const follower = new Follower(Date.now(), setup.ids, rows.current)
    let timer = 0
    let looks = 0
    let drawn = 0
    const look = async () => {
      if (document.visibilityState === 'visible') {
        try {
          const now = Date.now()
          const fresh = await follower.look(now, async (from, to) => (await api.ids(db, scope(view, time, now, from, to), stop.signal)).hits?.hits ?? [])
          const wanted = fresh.slice(0, KEEP)
          const sorts = new Map(wanted.map(h => [nameOf(h), h.sort]))
          const got: Hit[] = []
          for (let i = 0; i < wanted.length; i += setup.rows) {
            const names = wanted.slice(i, i + setup.rows).map(h => ({ index: h._index, id: h._id }))
            for (const h of (await api.docs(db, index, names, stop.signal)).hits?.hits ?? []) got.push({ ...h, sort: sorts.get(nameOf(h)) ?? [] })
          }
          if (stop.signal.aborted) return
          if (got.length) {
            setHits(h => merge(h ?? [], got, KEEP))
            setCursor(null)
          }
          setLive({ count: follower.count, behind: follower.behind })
          // the chart is dearer than a look: every 6 seconds when something came, else every 30
          if (looks % 3 === 0 && (drawn !== follower.count || looks % 15 === 0)) {
            drawn = follower.count
            await draw(stop.signal)
          }
          looks++
        } catch (e) { if (!stop.signal.aborted) { failed(e); return } }
      }
      if (!stop.signal.aborted) timer = setTimeout(look, EVERY) as unknown as number
    }
    void look()
    return () => { stop.abort(); clearTimeout(timer); setLive(null) }
  }, [following, ready, wanted, time, index])

  const onFilter = useCallback((f: Filter) => change(v => ({ filters: withFilter(v.filters, f) })), [change])
  const usual = useRef(columns)
  usual.current = columns
  const onColumn = useCallback((name: string) => change(() => ({ columns: usual.current.includes(name) ? usual.current.filter(c => c !== name) : [...usual.current, name] })), [change])
  const search = (e: Event) => {
    e.preventDefault()
    if (text.trim() === view.query) setTurn(t => t + 1)
    else change({ query: text.trim() })
  }

  return (
    <main class="explore">
      <form class="ask" onSubmit={search}>
        <Popover title="Index" label={<span class="name">{index}</span>}>
          {close => <IndexList db={db} index={index} onIndex={i => { change({ index: i, filters: [], columns: [], timeField: '' }); close() }} />}
        </Popover>
        <input type="search" class="query" spellcheck={false} autocomplete="off" aria-label="Search" placeholder="Search: timeout, level:error, status:>=500, &quot;card expired&quot;" value={text} onInput={e => setText(e.currentTarget.value)} />
        {list && <TimePicker range={view.range} fields={list} field={time} onRange={range => change({ range })} onField={f => change({ timeField: f })} />}
        <button class="primary">{busy ? 'Searching…' : 'Search'}</button>
        {time && <button type="button" class={`live-button ${following ? 'on' : ''}`} aria-pressed={following} title="Show new documents as they come" onClick={() => change(v => (following ? { live: false } : { live: true, oldestFirst: false, range: 'last' in v.range ? v.range : { last: 15 * 60_000 } }))}><span class="dot" />Live</button>}
      </form>
      {view.filters.length > 0 && <ul class="chips">{view.filters.map((f, i) => (
        <li key={JSON.stringify(f)} class={f.op === 'is_not' || f.op === 'missing' ? 'not' : ''}>
          <span>{f.op === 'is_not' ? 'not ' : f.op === 'missing' ? 'without ' : f.op === 'exists' ? 'with ' : ''}<b>{f.field}</b>{'value' in f && `: ${show(f.value)}`}</span>
          <button class="quiet" aria-label="Remove this filter" onClick={() => change(v => ({ filters: v.filters.filter((_, j) => j !== i) }))}>×</button>
        </li>))}
        <li class="plain"><button class="link" onClick={() => change({ filters: [] })}>Remove all</button></li></ul>}
      {error && <p class="banner error" role="alert">{error}</p>}
      {note && <p class="banner" role="status">{note}</p>}
      {live?.behind && <p class="banner" role="status">More is written than can be followed. Add a filter to see everything.</p>}
      <div class={`body ${side ? 'with-side' : ''}`}>
        {list && <Sidebar db={db} fields={list} columns={columns} stamp={`${wanted} ${turn}`} scope={() => scope(view, time, Date.now())} onFilter={onFilter} onColumn={onColumn} />}
        <section class="results">
          <div class="row status" aria-live="polite">
            <button class="quiet only-small" aria-expanded={side} onClick={() => setSide(!side)}>Fields</button>
            {total !== null && time ? <span><b>{number.format(total)}</b> {total === 1 ? 'document' : 'documents'}</span> : !time && hits && <span class="soft">Without a time, in the order of the index</span>}
            {live && <span class="soft">{live.count ? `${number.format(live.count)} new` : 'Waiting for new documents'}</span>}
          </div>
          {time && chart && <Chart {...chart} loading={busy} onRange={(from, to) => change({ range: { from, to }, live: false })} />}
          {hits === null ? !error && <p class="soft empty">Loading…</p> : hits.length === 0 ? !busy && !error && (
            <div class="empty"><h2>Nothing found</h2>
              {newest !== null ? <><p class="soft">Nothing in this time, but there are documents of other times.</p><button class="primary" onClick={() => change({ range: around(newest), live: false })}>Go to the newest of them</button></>
                : <p class="soft">{view.query || view.filters.length ? 'No document fits this search.' : 'There are no documents.'}</p>}
            </div>
          ) : <div class="scroll"><Table hits={hits} fields={list ?? []} columns={columns} time={time} oldestFirst={view.oldestFirst} more={!!cursor && !following} loading={moreBusy} onMore={more} onOrder={() => change(v => ({ oldestFirst: !v.oldestFirst, live: false }))} onFilter={onFilter} onColumn={onColumn} /></div>}
        </section>
      </div>
    </main>
  )
}

const around = (t: number) => ({ from: t - 24 * 3_600_000, to: t + 1000 })

function Theme() {
  const [theme, setTheme] = useState(() => { try { return localStorage.getItem('theme') ?? '' } catch { return '' } })
  useEffect(() => {
    if (theme) document.documentElement.dataset.theme = theme
    else delete document.documentElement.dataset.theme
    try { if (theme) localStorage.setItem('theme', theme); else localStorage.removeItem('theme') } catch { /* private window */ }
  }, [theme])
  return <select class="theme" aria-label="Appearance" value={theme} onChange={e => setTheme(e.currentTarget.value)}><option value="">Auto</option><option value="light">Light</option><option value="dark">Dark</option></select>
}
