import type { ComponentChildren } from 'preact'
import { useCallback, useEffect, useErrorBoundary, useMemo, useRef, useState } from 'preact/hooks'
import { api, Refused, scope, warning, ZONE, type Alert, type Info, type Setup, type Target } from './api.ts'
import { AlertForm, Alerts, ringing, useAlerts } from './alerts.tsx'
import { Chart } from './chart.tsx'
import { AskBar, type Change, type Patch } from './ask.tsx'
import { Compare } from './compare.tsx'
import { Console } from './console.tsx'
import { DatabaseForm, Databases, keepLast, last, Steps } from './databases.tsx'
import { Dashboard } from './dashboard.tsx'
import { Esql } from './esql.tsx'
import { Export } from './export.tsx'
import { LogFiles, stuck, useFollows } from './follow.tsx'
import { Importer } from './importer.tsx'
import { LoadButton, type Loaded } from './loader.tsx'
import { NotUpdated, RestartButton, UpdateSettings, useUpdates } from './updates.tsx'
import { Similar } from './similar.tsx'
import { COMPUTED, encodeComputed, sent, taken, withComputed, type Computed } from './computed.ts'
import { ComputedForm } from './computedform.tsx'
import { Manage } from './manage.tsx'
import { Overview } from './overview.tsx'
import { List, SavedMenu } from './savedmenu.tsx'
import { readFields, sortOf, timeField, usualColumns, type Field } from './fields.ts'
import { EVERY, Follower, lastWords, merge, nameOf, timeOf, type Hit } from './live.ts'
import { useFile } from './saved.ts'
import { IndexList, SignIn } from './pickers.tsx'
import { Sidebar } from './sidebar.tsx'
import { Table } from './table.tsx'
import { bounds, fill, step } from './time.ts'
import { decodeView, encodeView, START, withFilter, type Filter, type Page, type View } from './view.ts'

const PAGE = 100
/** The most rows of one search. Each stays in the page, and nobody reads on to the ten thousandth. */
const ROWS = 10_000
/** How many rows the live view keeps. */
const KEEP = 1000
/** The documents shown before and after one. */
const AROUND = 11
/** The most documents beside each other. */
const COMPARED = 5
const number = new Intl.NumberFormat('en')

type Bars = { bars: { at: number; n: number }[]; step: number; from: number; to: number }

/** The view, kept in the address. */
function useView(): [View, Change] {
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
  const again = useCallback(() => setVisit(n => n + 1), [])
  const begin = useCallback(async () => {
    try {
      const s = await api.setup()
      if (s.own && !location.hash && last()) { history.replaceState(null, '', last()); dispatchEvent(new PopStateEvent('popstate')) }
      if (s.own) useFile(s.saved).catch(e => setError(`What you have saved is not in the file of Ryvista yet: ${(e as Error).message}`))
      setSetup(s)
    } catch (e) { setError((e as Error).message) }
  }, [])
  useEffect(() => { void begin() }, [])
  const own = setup?.own ?? null
  useEffect(() => { if (own) keepLast() }, [own, view])
  /** After the list of the desktop program was changed, or one of it was chosen. */
  const listed = async (name: string) => {
    setError('')
    await begin()
    if (name) change(v => (v.db === name ? {} : { ...START, db: name }))
    again()
  }
  useEffect(() => {
    if (setup?.databases.length && !setup.databases.includes(view.db)) change({ db: setup.databases[0]!, ...(view.db ? { index: '' } : {}) }, true)
  }, [setup, view.db])
  const db = setup?.databases.includes(view.db) ? view.db : ''
  useEffect(() => {
    if (!db) { setInfo(null); return }
    let gone = false
    setInfo(null)
    setError('')
    api.info(db).then(i => gone || setInfo(i), e => gone || setError(e.message))
    return () => { gone = true }
  }, [db, visit])
  const { page } = view
  const [alerts, askAlerts] = useAlerts(!!setup?.alerts, page === 'alerts')
  const [follows, askFollows] = useFollows(!!setup?.follows, page === 'files')
  const [updates, setUpdates] = useUpdates(!!own)
  const [notUpdated, setNotUpdated] = useState('')
  const title = page === 'files' ? 'Log files' : page === 'console' ? 'Console' : page === 'overview' ? 'Overview' : page === 'esql' ? 'ES|QL' : page === 'alerts' ? 'Alerts' : page === 'manage' ? 'Manage' : view.index && (page === 'dashboard' ? `Dashboard of ${view.index}` : view.index)
  useEffect(() => { document.title = title ? `${title} · Ryvista` : 'Ryvista' }, [title])

  /** Changes were switched on. What was open stays open, and when it needs a new sign-in, that is asked for. */
  const allowed = () => { void begin(); void api.info(db).then(setInfo, e => setError((e as Error).message)) }

  const ready = info?.state === 'ready'
  // (alerts and log files belong to all databases: one that does not answer must not hide them)
  const shown = (p: Page) => (p === 'alerts' ? setup?.alerts : p === 'files' ? setup?.follows : p === 'search' || (ready && (p === 'console' || p === 'esql' ? setup?.console : p !== 'manage' || info.manage)))
  const pages = setup?.databases.length && (ready || setup.alerts || setup.follows) ? PAGES.filter(([p]) => shown(p)) : []
  // (someone who has not signed in gets lists with nothing in them)
  const open = setup && (own || info?.state !== 'sign_in')
  const [told, setTold] = useState(false)
  const [importing, setImporting] = useState<{ file?: File } | null>(null)
  const mine = own?.find(d => d.name === db)
  const loaded: Loaded = (index, range) => change({ ...START, db, index, ...(range && { range }) })
  const loader = info?.state === 'ready' && (info.manage || mine) ? <LoadButton db={db} allowed={!!info.manage} own={mine} onKibana={file => setImporting({ file })} onDone={loaded} onAllowed={allowed} /> : null
  const product = info?.product === 'Ryntar' ? 'Ryntar' : info?.product && `${info.product} ${info.version}`
  return (
    <>
      <header>
        {own && <Steps />}
        <a class="brand" href="#" onClick={e => { e.preventDefault(); change({ ...START, db: view.db }) }}><img src="/icon.svg" alt="" width="22" height="22" />Ryvista</a>
        {setup && setup.databases.length > 1
          ? <select aria-label="Database" value={db} onChange={e => change({ ...START, db: e.currentTarget.value })}>{setup.databases.map(d => <option key={d}>{d}</option>)}</select>
          : <span class="soft name">{db}</span>}
        {product && <span class="soft product">{product}</span>}
        {pages.length > 0 && <nav class="pages">{pages.map(([p, name]) => <button key={p} aria-current={p === page ? 'page' : undefined} onClick={() => change({ page: p })}>{name}{p === 'alerts' && ringing(alerts) > 0 && <span class="badge" title="Alerts that ring or cannot be checked">{ringing(alerts)}</span>}{p === 'files' && stuck(follows) > 0 && <span class="badge" title="Files that are not read">{stuck(follows)}</span>}</button>)}</nav>}
        <span class="space" />
        {updates?.ready && <RestartButton version={updates.ready} onError={setNotUpdated} />}
        {info?.state === 'ready' && <SavedMenu links={info.links ?? []} desktop={!!own} onImport={() => setImporting({})} />}
        {info?.signed_in && <button class="quiet" onClick={() => api.logout(db).then(again)}>Sign out</button>}
        {own && own.length > 0 && <Databases own={own} onDone={listed} below={updates && <UpdateSettings version={setup!.version} updates={updates} onChange={setUpdates} />} />}
        <Theme />
      </header>
      {setup && setup.lost.length > 0 && !told && <div class="banner lost row" role="alert"><span>{setup.lost.map(t => <span key={t}>{t} </span>)}</span><span class="space" /><button class="link" onClick={() => setTold(true)}>All right</button></div>}
      {updates?.ready && notUpdated && <NotUpdated version={updates.ready} why={notUpdated} onClose={() => setNotUpdated('')} />}
      <Safe at={`${page} ${db} ${visit}`}>{own && !setup?.databases.length ? <main class="center"><div class="card"><DatabaseForm key={own[0]?.name} {...(own[0] && { old: own[0] })} own={own} onDone={listed} /></div></main>
        : open && page === 'alerts' ? (alerts ? <Alerts list={alerts} onChange={askAlerts} change={change} /> : <main class="center"><p class="soft">{setup.alerts ? 'Loading…' : 'There are no alerts here.'}</p></main>)
        : open && page === 'files' ? (follows ? <LogFiles list={follows} db={db} own={own} databases={setup.databases} onChange={askFollows} onAllowed={allowed} change={change} /> : <main class="center"><p class="soft">{setup.follows ? 'Loading…' : 'No files are followed here.'}</p></main>)
        : error ? <main class="center"><div class="card message" role="alert"><h1>{db ? `No connection to ${db}` : 'Something is wrong'}</h1><p>{error}</p><button class="primary" onClick={() => (setup ? again() : location.reload())}>Try again</button></div></main>
        : !setup || !info ? <main class="center"><p class="soft">Connecting…</p></main>
        : info.state === 'sign_in' ? <main class="center"><SignIn db={db} onDone={again} /></main>
        : page === 'manage' ? (info.manage ? <Manage key={`${db}/${visit}`} db={db} loader={loader} onSignIn={again} /> : <main class="center"><p class="soft">Changes are switched off for this database.{own && ' You can switch them on under "Databases".'}</p></main>)
        : page === 'overview' ? <Overview key={`${db}/${visit}`} db={db} onIndex={index => change({ ...START, db, index })} onSignIn={again} />
        : page === 'console' ? (setup.console ? <Console key={`${db}/${visit}`} db={db} desktop={!!own} onSignIn={again} /> : <main class="center"><p class="soft">The console is switched off here.</p></main>)
        : page === 'esql' ? (setup.console ? <Esql key={`${db}/${visit}`} view={view} change={change} desktop={!!own} onSignIn={again} /> : <main class="center"><p class="soft">ES|QL is switched off here.</p></main>)
        : !view.index ? <main class="center"><div class="card choose"><h1>What do you want to look at?</h1><IndexList db={db} index="" onIndex={index => change({ index })} />{loader && <p class="row load-row">{loader}<span class="soft small">CSV, JSON or a log: it becomes an index. You can also drop it here.</span></p>}{follows?.changeable && <p class="row load-row"><button type="button" class="second" onClick={() => change({ page: 'files' })}>Follow a log file</button><span class="soft small">Each line that comes can be searched at once.</span></p>}<List links={info.links ?? []} desktop={!!own} /></div></main>
        : <Work key={`${db}/${visit}`} setup={setup} view={view} change={change} onSignIn={again} onImport={() => setImporting({})} />}</Safe>
      {importing && info?.state === 'ready' && <Importer db={db} {...importing} onClose={() => setImporting(null)} onDone={hash => { setImporting(null); change(decodeView(hash)) }} />}
    </>
  )
}

/** A mistake in one page leaves the others, and says what it was: an empty window says nothing. */
function Safe({ at, children }: { at: string; children: ComponentChildren }) {
  const [error, again] = useErrorBoundary(e => console.error(e))
  useEffect(() => { if (error) again() }, [at])
  if (!error) return <>{children}</>
  return <main class="center"><div class="card message" role="alert"><h1>This page cannot be shown</h1><p>That is a mistake in Ryvista: {String((error as Error).message ?? error)}</p><button class="primary" onClick={again}>Try again</button></div></main>
}

const PAGES: [Page, string][] = [['search', 'Search'], ['dashboard', 'Dashboard'], ['esql', 'ES|QL'], ['console', 'Console'], ['overview', 'Overview'], ['alerts', 'Alerts'], ['files', 'Log files'], ['manage', 'Manage']]

/** The fields of the index, which the search and the dashboard both need. */
function Work(p: { setup: Setup; view: View; change: Change; onSignIn: () => void; onImport: () => void }) {
  const { db, index, timeField: wanted } = p.view
  const [fields, setFields] = useState<{ index: string; list: Field[] } | null>(null)
  const [error, setError] = useState('')
  useEffect(() => {
    const stop = new AbortController()
    setFields(null)
    setError('')
    api.fields(db, index, stop.signal).then(c => setFields({ index, list: readFields(c) }), e => {
      if (stop.signal.aborted) return
      if (e instanceof Refused && e.status === 401) p.onSignIn()
      else setError((e as Error).message)
    })
    return () => stop.abort()
  }, [db, index])
  const made = p.view.computed.map(encodeComputed).join('\n')
  const list = useMemo(() => (fields?.index === index ? withComputed(fields.list, p.view.computed) : null), [fields, index, made])
  // (a link cannot put a formula in the place of a real field, and people hear that it tried)
  const left = list ? p.view.computed.filter(c => !taken(list, [c]).length).map(c => c.name).join(', ') : ''
  const view = useMemo(() => (left && list ? { ...p.view, computed: taken(list, p.view.computed) } : p.view), [p.view, left, list])
  const time = useMemo(() => (list ? timeField(list, wanted) : null), [list, wanted])
  if (error) return <main class="explore"><AskBar {...p} fields={null} time={null} busy={false} onAgain={p.onSignIn} /><p class="banner error" role="alert">{error}</p></main>
  return (
    <>
      {left && <p class="banner lost" role="status">These indices have {left.includes(', ') ? 'fields' : 'a field'} called {left}. What is in the documents is shown, and not the formula of the same name in this view.</p>}
      {view.page === 'dashboard' ? <Dashboard {...p} view={view} fields={list} time={time} /> : <Explore {...p} view={view} list={list} time={time} />}
    </>
  )
}

function Explore({ setup, view, change, onSignIn, list, time }: { setup: Setup; view: View; change: Change; onSignIn: () => void; list: Field[] | null; time: Field | null }) {
  const { db, index } = view
  const [hits, setHits] = useState<Hit[] | null>(null)
  /** `now`: when it was searched. The pages after the first belong to the same time. */
  const [cursor, setCursor] = useState<{ pit: string; after: unknown[]; now: number; to?: number } | null>(null)
  /** There are more documents than those in the list. Without a cursor the list goes on from the time of its last row. */
  const [below, setBelow] = useState(false)
  /** What stood in the way of reading on. */
  const [stuck, setStuck] = useState(false)
  const [chart, setChart] = useState<Bars | null>(null)
  const [undrawn, setUndrawn] = useState('')
  const [total, setTotal] = useState<number | null>(null)
  const [busy, setBusy] = useState(false)
  const [moreBusy, setMoreBusy] = useState(false)
  const [error, setError] = useState('')
  const [note, setNote] = useState('')
  const [newest, setNewest] = useState<number | null>(null)
  const [turn, setTurn] = useState(0)
  const [live, setLive] = useState<{ count: number; behind: boolean } | null>(null)
  /** Why the live view sees nothing right now. */
  const [late, setLate] = useState('')
  const [side, setSide] = useState(false)
  const [picked, setPicked] = useState<Hit[]>([])
  const [alerting, setAlerting] = useState<Alert | null>(null)
  const [targets, setTargets] = useState<Target[]>([])
  const [comparing, setComparing] = useState(false)
  const [making, setMaking] = useState<{ old?: Computed } | null>(null)
  const pit = useRef('')
  const running = useRef<AbortController | null>(null)

  const failed = useCallback((e: unknown) => {
    if ((e as Error).name === 'AbortError') return
    if (e instanceof Refused && e.status === 401) onSignIn()
    else setError((e as Error).message)
  }, [onSignIn])
  const leave = useCallback(() => { if (pit.current) { api.close(db, pit.current); pit.current = '' } }, [db])

  useEffect(() => { setHits(null); setChart(null); setTotal(null); setError(''); setPicked([]) }, [db, index])

  const columns = useMemo(() => (view.columns.length ? view.columns : list ? usualColumns(list) : []), [list, view.columns.join('\n')])

  const sort = useMemo(() => (list && view.sort ? sortOf(list, view.sort) : undefined), [list, view.sort])

  const draw = useCallback(async (signal: AbortSignal) => {
    if (!time) { setChart(null); return }
    const now = Date.now()
    const { from, to } = bounds(view.range, now)
    const ms = step(from, to, innerWidth < 700 ? 40 : 90)
    const r = await api.histogram(db, scope(view, time, now), ms, signal)
    const counts = new Map((r.aggregations?.time?.buckets ?? []).map(b => [b.key, b.doc_count]))
    setChart({ bars: fill(counts, from, to, ms), step: ms, from, to })
    setTotal(r.hits?.total?.value ?? 0)
    setUndrawn('')
    const w = warning(r)
    if (w) setNote(w)
  }, [db, time, view])

  const wanted = encodeView({ ...view, columns: [], live: false, group: '', panels: [] })
  useEffect(() => {
    if (!list) return
    running.current?.abort()
    const stop = (running.current = new AbortController())
    leave()
    setBusy(true); setError(''); setNote(''); setNewest(null); setUndrawn('')
    const now = Date.now()
    const table = api.search(db, { scope: scope(view, time, now), size: PAGE, oldest_first: view.oldestFirst, ...(sort && { sort }) }, stop.signal).then(async r => {
      if (stop.signal.aborted) { if (r.pit_id) api.close(db, r.pit_id); return }
      const found = r.hits?.hits ?? []
      pit.current = r.pit_id ?? ''
      setHits(found)
      setBelow(found.length === PAGE)
      setStuck(false)
      setCursor(found.length === PAGE && r.pit_id ? { pit: r.pit_id, after: found.at(-1)!.sort, now } : null)
      const w = warning(r)
      if (w) setNote(w)
      if (!found.length && time) {
        // nothing here: say where the documents are
        const any = await api.search(db, { scope: scope(view, time, now, null), size: 1 }, stop.signal).catch(() => null)
        if (any?.pit_id) api.close(db, any.pit_id)
        const hit = any?.hits?.hits?.[0]
        if (hit && !stop.signal.aborted) setNewest(timeOf(hit))
      }
    })
    // (each for itself: documents that were found stay when only the picture of them fails)
    const listed = table.catch(e => { if (!stop.signal.aborted) { failed(e); setHits([]); setCursor(null); setBelow(false) } })
    const pictured = draw(stop.signal).catch(e => {
      if (stop.signal.aborted) return
      setChart(null)
      setTotal(null)
      if (e instanceof Refused && e.status === 401) failed(e)
      else setUndrawn((e as Error).message)
    })
    Promise.all([listed, pictured]).finally(() => { if (!stop.signal.aborted) setBusy(false) })
    return () => stop.abort()
  }, [wanted, list, time, turn])
  useEffect(() => { addEventListener('pagehide', leave); return () => { removeEventListener('pagehide', leave); leave() } }, [leave])

  // the live view: only newest first, and up to now
  const following = view.live && !!time && !view.oldestFirst && !view.sort && 'last' in view.range
  const newestFirst = !!time && !view.sort && !view.oldestFirst
  const goesOn = below && !stuck && !following && !!hits?.length && hits.length < ROWS && (!!cursor || newestFirst)
  const more = async () => {
    if (!goesOn || moreBusy || busy) return
    // (after the live view there is none: what it has shown stays, and what is older follows)
    const on = cursor ?? { now: Date.now(), to: timeOf(hits!.at(-1)!) + 1 }
    const signal = running.current?.signal
    setMoreBusy(true)
    try {
      const r = await api.search(db, { scope: on.to === undefined ? scope(view, time, on.now) : scope(view, time, on.now, bounds(view.range, on.now).from, on.to), size: PAGE, oldest_first: view.oldestFirst, ...(sort && { sort }), ...(cursor && { cursor: { pit: cursor.pit, after: cursor.after } }) }, signal)
      if (!signal?.aborted) {
        const found = r.hits?.hits ?? []
        pit.current = r.pit_id ?? pit.current
        setHits(h => {
          // (sorted by numbers of different kinds not every database ends a page exactly)
          const names = new Set((h ?? []).map(nameOf))
          return [...(h ?? []), ...found.filter(x => !names.has(nameOf(x)))]
        })
        const open = r.pit_id ?? cursor?.pit
        setBelow(found.length === PAGE)
        setStuck(found.length === PAGE && !open)
        setCursor(found.length === PAGE && open ? { ...on, pit: open, after: found.at(-1)!.sort } : null)
      }
    } catch (e) {
      if (!signal?.aborted) {
        setCursor(null)
        const old = !!cursor && e instanceof Refused && e.status === 404
        // (the place where the list ended was kept for two minutes. By its times it goes on without)
        setStuck(!old || !newestFirst)
        if (old) { if (!newestFirst) setNote('This list was left for more than two minutes. Search again to read on.') }
        else failed(e)
      }
    }
    setMoreBusy(false)
  }

  const rows = useRef<Hit[]>([])
  rows.current = hits ?? []
  const older = useRef(false)
  older.current = below
  const ready = !busy && hits !== null && !error
  useEffect(() => {
    if (!following || !ready) return
    const stop = new AbortController()
    const follower = new Follower(Date.now(), setup.ids, rows.current, older.current)
    let timer = 0
    let looks = 0
    let drawn = 0
    let drawing = false
    let wait = EVERY
    const look = async () => {
      if (document.visibilityState === 'visible') {
        try {
          const now = Date.now()
          const ask = async (from: number, to: number) => (await api.ids(db, scope(view, time, now, from, to), stop.signal)).hits?.hits ?? []
          await follower.look(now, ask, async fresh => {
            const wanted = fresh.slice(0, KEEP)
            const sorts = new Map(wanted.map(h => [nameOf(h), h.sort]))
            const got: Hit[] = []
            for (let i = 0; i < wanted.length; i += setup.rows) {
              const names = wanted.slice(i, i + setup.rows).map(h => ({ index: h._index, id: h._id }))
              for (const h of (await api.docs(db, index, names, view.computed, stop.signal)).hits?.hits ?? []) got.push({ ...h, sort: sorts.get(nameOf(h)) ?? [] })
            }
            if (!got.length || stop.signal.aborted) return
            if (rows.current.length + got.length > KEEP) setBelow(true)
            setHits(h => merge(h ?? [], got, KEEP))
            setCursor(null)
          })
          if (stop.signal.aborted) return
          setLive({ count: follower.count, behind: follower.behind })
          // the chart is dearer than a look: every 6 seconds when something came, else every 30
          // (new rows do not wait for it, and come also when it fails)
          if (!drawing && looks % 3 === 0 && (drawn !== follower.count || looks % 15 === 0)) {
            drawing = true
            const upTo = follower.count
            draw(stop.signal).then(() => { drawn = upTo }, e => { if (!stop.signal.aborted) setUndrawn((e as Error).message) }).finally(() => { drawing = false })
          }
          looks++
          wait = EVERY
          setLate('')
        } catch (e) {
          if (stop.signal.aborted) return
          if (e instanceof Refused && e.status === 401) return failed(e)
          // (it goes on by itself: the rows that were shown stay)
          wait = Math.min(wait * 2, 30_000)
          setLate((e as Error).message)
        }
      }
      if (!stop.signal.aborted) timer = setTimeout(look, wait) as unknown as number
    }
    void look()
    return () => { stop.abort(); clearTimeout(timer); setLive(null); setLate('') }
  }, [following, ready, wanted, time, index])

  const onFilter = useCallback((f: Filter) => change(v => ({ filters: withFilter(v.filters, f) })), [change])
  const usual = useRef(columns)
  usual.current = columns
  // (without any column the usual ones come back: the last of them stays, unless there are no usual ones)
  const locked = columns.length === 1 && !!list && usualColumns(list).length > 0
  const fixed = useRef(locked)
  fixed.current = locked
  const onColumn = useCallback((name: string) => fixed.current && usual.current.includes(name) || change(() => ({ columns: usual.current.includes(name) ? usual.current.filter(c => c !== name) : [...usual.current, name] })), [change])
  const near = useRef<(hit: Hit, signal: AbortSignal) => Promise<Hit[]>>(null!)
  near.current = async (hit, signal) => {
    const at = timeOf(hit)
    const plain = { ...view, query: '', filters: [] }
    const ask = async (from: number | null, to: number | undefined, oldest_first: boolean) => {
      const { to: _, ...rest } = { ...scope(plain, time, at, from, to).time! }
      const r = await api.search(db, { scope: { ...scope(plain, null, at), time: to === undefined ? rest : { ...rest, to } }, size: AROUND, oldest_first }, signal)
      if (r.pit_id) api.close(db, r.pit_id)
      return r.hits?.hits ?? []
    }
    const [before, after] = await Promise.all([ask(null, at + 1, false), ask(at, undefined, true)])
    return merge(merge([hit], before, 2 * AROUND), after, 3 * AROUND)
  }
  const onAround = useCallback((hit: Hit, signal: AbortSignal) => near.current(hit, signal), [])
  // the same field again: the other way round, and then by time again
  const onSort = useCallback((name: string) => change(v => (v.sort !== name ? { sort: name, oldestFirst: false, live: false }
    : name && v.oldestFirst ? { sort: '', oldestFirst: false } : { oldestFirst: !v.oldestFirst, live: false })), [change])
  const onPick = useCallback((hit: Hit) => setPicked(all => (all.some(h => nameOf(h) === nameOf(hit)) ? all.filter(h => nameOf(h) !== nameOf(hit)) : [...all, hit].slice(-COMPARED))), [])
  const alert = () => {
    if (!time) return
    void api.alerts().then(l => setTargets(l.targets), () => {})
    setAlerting({
      name: '', on: true, db, index, query: view.query, filters: view.filters, ...(view.computed.length && { computed: sent(view.computed) }), time_field: time.name, nanos: time.nanos, zone: ZONE, metric: { op: 'count' }, above: true, limit: NaN,
      last_ms: 5 * 60_000, every_ms: 60_000, send: [], view: encodeView({ ...view, live: false, group: '', panels: [], controls: [], esql: '' }),
    })
  }
  const toggleLive = () => change(v => (following ? { live: false } : { live: true, sort: '', oldestFirst: false, range: 'last' in v.range ? v.range : { last: 15 * 60_000 } }))

  return (
    <main class="explore">
      <AskBar view={view} change={change} fields={list} time={time} busy={busy} onAgain={() => setTurn(t => t + 1)}
        live={time ? { on: following, title: 'Show new documents as they come', toggle: toggleLive } : undefined} />
      {error && <p class="banner error" role="alert">{error}</p>}
      {note && <p class="banner" role="status">{note}</p>}
      {late && <p class="banner error" role="alert">{late} New documents are looked for again in a moment.</p>}
      {live?.behind && <p class="banner" role="status">More is written than can be followed. Add a filter to see everything.</p>}
      <div class={`body ${side ? 'with-side' : ''}`}>
        {list && <Sidebar db={db} fields={list} columns={columns} locked={locked} stamp={`${wanted} ${turn}`} scope={() => scope(view, time, Date.now())} onFilter={onFilter} onColumn={onColumn} computed={view.computed} onCompute={old => setMaking(old ? { old } : {})} />}
        <section class="results">
          <div class="row status" aria-live="polite">
            <button class="quiet only-small" aria-expanded={side} onClick={() => setSide(!side)}>Fields</button>
            {total !== null && time ? <span><b>{number.format(total)}</b> {total === 1 ? 'document' : 'documents'}</span> : !time && hits && <span class="soft">Without a time, in the order of the index</span>}
            {live && <span class="soft">{live.count ? `${number.format(live.count)} new` : 'Waiting for new documents'}</span>}
            {picked.length > 0 && <span class="picked"><button class="second" disabled={picked.length < 2} onClick={() => setComparing(true)}>{picked.length < 2 ? 'Mark another one to compare' : `Compare ${picked.length} documents`}</button><button class="link" onClick={() => setPicked([])}>Unmark</button></span>}
            <span class="space" />
            <span class="two-ways" role="group" aria-label="What is shown"><button aria-pressed={!view.group} onClick={() => change({ group: '' })}>Documents</button><button aria-pressed={!!view.group} title="Messages that say the same, each kind once" onClick={() => change({ group: '-', live: false })}>Similar together</button></span>
            {setup.own && time && <button class="quiet" onClick={alert}>Alert</button>}
            {list && hits && hits.length > 0 && <Export desktop={!!setup.own} db={db} index={index} scope={() => scope(view, time, Date.now())} time={time} columns={columns} fields={list} sort={sort} oldestFirst={view.oldestFirst} />}
          </div>
          {undrawn && !error && <p class="banner error" role="alert">How many there are over time cannot be shown: {undrawn}</p>}
          {time && chart && <Chart {...chart} loading={busy} onRange={(from, to) => change({ range: { from, to }, live: false })} />}
          {hits === null ? !error && <p class="soft empty">Loading…</p> : hits.length === 0 ? !busy && !error && (
            <div class="empty"><h2>Nothing found</h2>
              {newest !== null ? <><p class="soft">Nothing in this time, but there are documents of other times.</p><button class="primary" onClick={() => change({ range: around(newest), live: false })}>Go to the newest of them</button></>
                : <p class="soft">{view.query || view.filters.length ? 'No document fits this search.' : 'There are no documents.'}</p>}
            </div>
          ) : view.group && list ? <Similar view={view} stamp={`${wanted} ${turn}`} fields={list} time={time} onError={failed} onField={group => change({ group })} onFilter={(f, show) => change(v => ({ filters: withFilter(v.filters, f), ...(show && { group: '' }) }))} />
            : <div class="scroll"><Table hits={hits} fields={list ?? []} columns={columns} time={time} sort={view.sort} oldestFirst={view.oldestFirst} picked={picked} onPick={onPick} more={goesOn} end={lastWords(hits.length, { below, following, full: hits.length >= ROWS })} locked={locked} loading={moreBusy} onMore={more} onSort={onSort} onFilter={onFilter} onColumn={onColumn} onAround={onAround} /></div>}
        </section>
      </div>
      {alerting && <AlertForm alert={alerting} targets={targets} onClose={() => setAlerting(null)} onDone={() => { setAlerting(null); change({ page: 'alerts' }) }} />}
      {making && list && <ComputedForm db={db} fields={list.filter(f => !view.computed.some(c => c.name === f.name))} scope={() => scope(view, time, Date.now())} {...(making.old && { old: making.old })}
        taken={list.map(f => f.name).filter(n => n !== making.old?.name)} onClose={() => setMaking(null)}
        onDone={c => { setMaking(null); change(v => ({ computed: making.old ? v.computed.map(x => (x.name === making.old!.name ? c : x)) : [...v.computed, c].slice(-COMPUTED) })) }}
        onRemove={() => { const { name } = making.old!; setMaking(null); change(v => ({ computed: v.computed.filter(c => c.name !== name), columns: v.columns.filter(c => c !== name), filters: v.filters.filter(f => f.field !== name), ...(v.sort === name && { sort: '' }) })) }} />}
      {comparing && picked.length > 1 && <Compare hits={picked} time={!!time} onRemove={onPick} onClose={() => setComparing(false)} />}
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
