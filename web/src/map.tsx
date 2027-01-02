import { useEffect, useMemo, useRef, useState } from 'preact/hooks'
import { api, numberOf, Refused, warning, type Places, type Scope } from './api.ts'
import { edges, fine, fit, project, tile, within, type Look } from './geo.ts'
import { metricOf, short, stacks, type Measure } from './panels.ts'
import { moment } from './time.ts'
import type { Filter } from './view.ts'

type World = { grid: number; land: string; borders: string }
let world: Promise<World> | undefined
/** The outlines, which the program brings along. They are asked for when the first map is shown. */
const outlines = () => (world ??= fetch('/world.json').then(r => r.json() as Promise<World>).catch(e => { world = undefined; throw e }))

const number = new Intl.NumberFormat('en')
const WHOLE: Look = { x: 0.5, y: 0.45, span: 1 }
const LEAST = 4
const MOST = 20

type Props = { db: string; field: string; measure: Measure; /** What is measured is a moment. */ date: boolean; name: string; scope: () => Scope; stamp: string; tall: number; onFilter: (f: Filter) => void; onSignIn: () => void; /** Whether an answer is awaited. */ onBusy: (on: boolean) => void }

/** Where the documents are: a circle for those close to each other, and more of them the nearer one looks. */
export function MapView(p: Props) {
  const [drawn, setDrawn] = useState<World | null>(null)
  const [look, setLook] = useState<Look | null>(null)
  const [got, setGot] = useState<Places | null>(null)
  const [error, setError] = useState('')
  const [bare, setBare] = useState('')
  /** The circle the Tab key comes to. The arrows go from one to the next. */
  const [here, setHere] = useState(0)
  const [over, setOver] = useState<number | null>(null)
  const [width, setWidth] = useState(0)
  const box = useRef<HTMLDivElement>(null)
  const drag = useRef<{ x: number; y: number; look: Look; moved: boolean } | null>(null)
  useEffect(() => {
    const see = new ResizeObserver(([e]) => setWidth(e!.contentRect.width))
    see.observe(box.current!)
    return () => see.disconnect()
  }, [])
  // (the circle that was pressed is gone with the next answer: without this a keyboard would begin at the top of the page again)
  const pressed = useRef(false)
  useEffect(() => {
    if (!pressed.current || !got) return
    pressed.current = false
    const at = document.activeElement
    if (!at || at === document.body || box.current!.contains(at)) (box.current!.querySelector<SVGElement>('.spot') ?? box.current!).focus()
  }, [got])
  // (asked for again with each answer, as long as they have not come)
  useEffect(() => { if (!drawn) outlines().then(w => { setDrawn(w); setBare('') }, () => setBare('The outlines of the countries did not come')) }, [got])
  const tall = width ? Math.min(p.tall, Math.max(240, width * 0.9)) : p.tall
  const ratio = width ? tall / width : 0.5
  const failed = (signal: AbortSignal) => (e: unknown) => {
    if (signal.aborted) return
    p.onBusy(false)
    if (e instanceof Refused && e.status === 401) p.onSignIn()
    setError((e as Error).message)
  }
  // first where there is anything at all. What a person looks at then stays, also when it is asked again
  useEffect(() => {
    if (!width || look) return
    const stop = new AbortController()
    p.onBusy(true)
    api.places(p.db, { scope: p.scope(), field: p.field, metric: { op: 'count' } }, stop.signal).then(r => {
      p.onBusy(false)
      const b = r.aggregations?.bounds?.bounds
      setLook(b ? fit({ top: b.top_left.lat, left: b.top_left.lon, bottom: b.bottom_right.lat, right: b.bottom_right.lon }, ratio) : within(WHOLE, ratio))
    }, failed(stop.signal))
    return () => stop.abort()
  }, [p.stamp, width > 0, !look])
  const shown = look && within(look, ratio)
  const key = shown && JSON.stringify([shown, p.stamp])
  useEffect(() => {
    if (!shown || !width) return
    const stop = new AbortController()
    p.onBusy(true)
    // (not for each step of a hand that is moving)
    const timer = setTimeout(() => {
      const e = edges(shown, ratio)
      api.places(p.db, { scope: p.scope(), field: p.field, metric: metricOf(p.measure), part: { ...e, zoom: fine(shown.span, width) } }, stop.signal).then(r => { p.onBusy(false); setGot(r); setError(''); setOver(null); setHere(0) }, failed(stop.signal))
    }, got ? 200 : 0)
    return () => { clearTimeout(timer); stop.abort() }
  }, [key])

  const count = p.measure.op === 'count'
  const all = useMemo(() => (got?.aggregations?.grid?.buckets ?? []).map(b => ({ key: b.key, docs: b.doc_count, n: numberOf(b, count), at: project(b.at.location.lon, b.at.location.lat) })).sort((a, b) => b.docs - a.docs), [got])
  const adds = stacks(p.measure)
  const sizes = all.map(c => (adds ? (c.n ?? 0) : c.docs))
  const most = Math.max(...sizes, 0)
  const values = all.map(c => c.n).filter(n => n !== null)
  const [low, high] = [Math.min(...values), Math.max(...values)]
  const scale = shown ? width / shown.span : 0
  const place = (at: [number, number]) => [(at[0] - shown!.x) * scale + width / 2, (at[1] - shown!.y) * scale + tall / 2] as const
  const near = (by: number, at?: [number, number]) => setLook(l => {
    if (!l) return l
    const now = within(l, ratio)
    const next = within({ ...now, span: now.span * by }, ratio)
    // (the place under the pointer stays where it is)
    const [dx, dy] = at ? [(at[0] - width / 2) / width, (at[1] - tall / 2) / width] : [0, 0]
    return within({ span: next.span, x: now.x + dx * (now.span - next.span), y: now.y + dy * (now.span - next.span) }, ratio)
  })
  const wheel = useRef<(e: WheelEvent) => void>(null!)
  wheel.current = e => {
    // (two fingers that come together are a wheel with ctrl; a wheel alone moves the page)
    if (!e.ctrlKey && !e.metaKey) return
    e.preventDefault()
    const r = box.current!.getBoundingClientRect()
    near(Math.exp(Math.max(-60, Math.min(60, e.deltaY)) * 0.01), [e.clientX - r.left, e.clientY - r.top])
  }
  useEffect(() => {
    const on = (e: WheelEvent) => wheel.current(e)
    const el = box.current!
    el.addEventListener('wheel', on, { passive: false })
    return () => el.removeEventListener('wheel', on)
  }, [])
  const note = got && warning(got)
  const hover = over === null ? null : all[over]
  const words = (c: (typeof all)[number]) => `${number.format(c.docs)} ${c.docs === 1 ? 'document' : 'documents'}${count ? '' : `, ${p.name}: ${c.n === null ? 'nothing to measure' : p.date ? moment(c.n, 1000) : short(c.n)}`}`
  return (
    <div class="map" ref={box} tabindex={-1} style={{ height: `${tall}px` }}>
      {shown && width > 0 && <svg width={width} height={tall} role="group" aria-label={`Map of ${p.field}`}
        onPointerDown={e => { if (e.button === 0) drag.current = { x: e.clientX, y: e.clientY, look: shown, moved: false } }}
        onPointerMove={e => {
          const d = drag.current
          if (!d) return
          const [dx, dy] = [e.clientX - d.x, e.clientY - d.y]
          if (!d.moved && Math.hypot(dx, dy) < 4) return
          if (!d.moved) { d.moved = true; e.currentTarget.setPointerCapture(e.pointerId) }
          setLook(within({ ...d.look, x: d.look.x - dx / scale, y: d.look.y - dy / scale }, ratio))
        }}
        onPointerUp={() => { setTimeout(() => { drag.current = null }) }} onPointerCancel={() => { drag.current = null }}
        onDblClick={e => { const r = box.current!.getBoundingClientRect(); near(0.5, [e.clientX - r.left, e.clientY - r.top]) }}>
        {drawn && <g transform={`translate(${width / 2 - shown.x * scale} ${tall / 2 - shown.y * scale}) scale(${scale / drawn.grid})`}><path class="land" d={drawn.land} /><path class="borders" d={drawn.borders} /></g>}
        {all.map((c, i) => {
          const [x, y] = place(c.at)
          const r = most > 0 ? Math.max(LEAST, MOST * Math.sqrt(Math.max(0, sizes[i]!) / most)) : LEAST
          const strong = adds || high <= low ? 0.62 : 0.25 + 0.7 * (((c.n ?? low) - low) / (high - low))
          const nearer = () => { if (!drag.current?.moved) setLook(tile(c.key, ratio)) }
          return <circle key={c.key} class="spot" cx={x} cy={y} r={r} fill-opacity={strong} tabindex={i === here ? 0 : -1} role="button" aria-label={`${words(c)}. Look nearer`} onClick={nearer}
            onKeyDown={e => {
              const by = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key]
              if (e.key === 'Enter' || e.key === ' ') { pressed.current = true; nearer() }
              else if (by) e.currentTarget.parentElement!.querySelectorAll<SVGElement>('.spot')[(i + by + all.length) % all.length]!.focus()
              else return
              e.preventDefault()
            }} onPointerEnter={() => setOver(i)} onPointerLeave={() => setOver(null)} onFocus={() => { setOver(i); setHere(i) }} onBlur={() => setOver(null)} />
        })}
      </svg>}
      {hover && shown && (() => { const [x, y] = place(hover.at); return <div class="tip" role="status" style={{ left: `${Math.min(Math.max(x, 90), width - 90)}px`, top: `${y < 60 ? y + 24 : y - 44}px` }}>{words(hover)}</div> })()}
      <div class="map-tools"><button class="quiet" aria-label="Nearer" title="Nearer" onClick={() => near(0.5)}>+</button><button class="quiet" aria-label="Farther" title="Farther" onClick={() => near(2)}>−</button><button class="quiet" title="Show all places" onClick={() => setLook(null)}>All</button>
        {shown && <button class="quiet" title="Filter the whole dashboard by what the map shows" onClick={() => { const e = edges(shown, ratio); const r = (n: number) => Number(n.toFixed(5)); p.onFilter({ op: 'within', field: p.field, top: r(e.top), left: r(e.left), bottom: r(e.bottom), right: r(e.right) }) }}>Only here</button>}</div>
      {error ? <p class="map-note error">{error}</p> : note ? <p class="map-note warn-text">{note}</p> : bare ? <p class="map-note error">{bare}</p> : got && !all.length ? <p class="map-note soft">Nothing here</p> : null}
    </div>
  )
}
