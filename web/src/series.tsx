import { useEffect, useRef, useState } from 'preact/hooks'
import { short, ticks } from './panels.ts'
import { endOf, moment, names, timeTicks } from './time.ts'

/** `null`: there was nothing to measure at that time. The colour -1: the time that is compared with, always a line. */
export type Series = { name: string; colour: number; values: (number | null)[] }
type Props = {
  /** The start of each bar. */
  times: number[]; step: number; series: Series[]; stacked: boolean
  /** The values are moments. */
  date?: boolean
  onRange: (from: number, to: number) => void
}

const HEIGHT = 168
const DAY = 24 * 3_600_000
const BELOW = 20

/** Lines, or bars put on each other, over time. */
export function SeriesChart({ times, step, series, stacked, date, onRange }: Props) {
  const LEFT = date ? 104 : 46
  const box = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(0)
  const [over, setOver] = useState<number | null>(null)
  const [drag, setDrag] = useState<[number, number] | null>(null)
  useEffect(() => {
    const look = new ResizeObserver(([e]) => setWidth(Math.floor(e!.contentRect.width)))
    look.observe(box.current!)
    return () => look.disconnect()
  }, [])

  const n = Math.max(1, times.length)
  const slot = Math.max(0, width - LEFT) / n
  const all = series.flatMap(s => s.values).filter(v => v !== null)
  const now = series.filter(s => s.colour >= 0)
  const lines = stacked ? series.filter(s => s.colour < 0) : series
  const sums = times.map((_, i) => now.reduce((sum, s) => sum + Math.max(0, s.values[i] ?? 0), 0))
  // (moments have no zero anyone would want to see)
  const marks = date && all.length ? timeTicks(Math.min(...all), Math.max(...all)) : ticks(Math.min(0, ...all), Math.max(0, ...(stacked ? sums : []), ...(stacked ? lines.flatMap(s => s.values).filter(v => v !== null) : all)))
  const [low, high] = [marks[0]!, marks[marks.length - 1]!]
  const apart = marks[1]! - marks[0]!
  const text = (v: number, unit = 1000) => (date ? moment(v, unit) : short(v))
  const y = (v: number) => 6 + (HEIGHT - 6) * (1 - (v - low) / (high - low || 1))
  const x = (i: number) => LEFT + i * slot
  const index = (e: PointerEvent) => Math.max(0, Math.min(n - 1, Math.floor((e.clientX - box.current!.getBoundingClientRect().left - LEFT) / slot)))
  const named = names(times, step, Math.max(1, Math.ceil(84 / Math.max(slot, 0.01))))
  const wide = Math.max(1, Math.min(24, slot - 2))

  return (
    <div
      ref={box} class="series"
      onPointerDown={e => { if (e.button === 0 && times.length) { box.current!.setPointerCapture(e.pointerId); setDrag([index(e), index(e)]) } }}
      onPointerMove={e => { if (!times.length) return; const i = index(e); setOver(i); if (drag) setDrag([drag[0], i]) }}
      onPointerUp={() => { if (!drag) return; setDrag(null); const [a, b] = [Math.min(...drag), Math.max(...drag)]; if (b > a || stacked) onRange(times[a]!, endOf(times, b, step)) }}
      onPointerCancel={() => setDrag(null)} onPointerLeave={() => setOver(null)}
    >
      <svg width={width} height={HEIGHT + BELOW} role="img" aria-label={`${series.map(s => s.name).join(', ')} over time`}>
        {marks.map(m => <g key={m}><line class="grid" x1={LEFT} x2={width} y1={y(m)} y2={y(m)} /><text x={LEFT - 8} y={y(m) + 4} text-anchor="end">{text(m, apart >= DAY ? DAY : apart >= 60_000 ? 60_000 : 1000)}</text></g>)}
        {drag && <rect class="drag" x={x(Math.min(...drag))} y="0" width={(Math.abs(drag[1] - drag[0]) + 1) * slot} height={HEIGHT} />}
        {over !== null && !drag && (stacked ? <rect class="over" x={x(over)} y="0" width={slot} height={HEIGHT} /> : <line class="cross" x1={x(over) + slot / 2} x2={x(over) + slot / 2} y1="0" y2={HEIGHT} />)}
        {stacked && times.map((t, i) => <g key={t}>{pile(now, i).map(([s, from, to, last]) => {
          // (a gap between the parts, where there is room for one)
          const h = y(from) - y(to) - (from > 0 && y(from) - y(to) > 3 ? 1.5 : 0)
          return h > 0 && <path key={s} class={`s${now[s]!.colour}`} d={bar(x(i) + (slot - wide) / 2, y(to), wide, h, last)} />
        })}</g>)}
        {lines.map(s => <g key={s.name}>
          <path class={`line ${s.colour < 0 ? 'past-line' : `l${s.colour}`}`} d={line(s.values, i => x(i) + slot / 2, y)} />
          {s.values.map((v, i) => v !== null && (i === over || (s.values[i - 1] ?? null) === null && (s.values[i + 1] ?? null) === null) && <circle key={i} class={`dot ${s.colour < 0 ? 'past-dot' : `s${s.colour}`}`} cx={x(i) + slot / 2} cy={y(v)} r={i === over ? 4 : 2.5} />)}
        </g>)}
        {[...named].map(([i, name]) => x(i) + 40 < width && <text key={times[i]} x={x(i)} y={HEIGHT + 15}>{name}</text>)}
      </svg>
      {over !== null && times[over] !== undefined && (
        <div class={`tip at-side ${x(over) > width / 2 ? 'left' : ''}`} style={x(over) > width / 2 ? { right: `${width - x(over) + 8}px` } : { left: `${x(over) + slot + 8}px` }}>
          <div>{moment(times[over]!, step)} – {moment(endOf(times, over, step), step)}</div>
          {series.map(s => <div key={s.name} class="key"><span class={`swatch ${s.colour < 0 ? 'past' : `b${s.colour}`}`} /><span class="name">{s.name}</span><b>{s.values[over] == null ? '–' : text(s.values[over]!)}</b></div>)}
        </div>
      )}
    </div>
  )
}

/** The parts of a bar that are there: which series, from, to, and whether it is the top one. */
function pile(series: Series[], i: number): [number, number, number, boolean][] {
  const out: [number, number, number, boolean][] = []
  let sum = 0
  series.forEach((s, k) => { const v = s.values[i] ?? 0; if (v > 0) { out.push([k, sum, sum + v, false]); sum += v } })
  if (out.length) out[out.length - 1]![3] = true
  return out
}

function bar(x: number, y: number, w: number, h: number, round: boolean): string {
  const r = round ? Math.min(3, w / 2, h) : 0
  return `M${x} ${y + h}v${r - h}q0 ${-r} ${r} ${-r}h${w - 2 * r}q${r} 0 ${r} ${r}v${h - r}z`
}

/** A line with a gap where nothing was measured. */
function line(values: (number | null)[], x: (i: number) => number, y: (v: number) => number): string {
  let down = false
  return values.map((v, i) => {
    if (v === null) { down = false; return '' }
    const d = `${down ? 'L' : 'M'}${x(i).toFixed(1)} ${y(v).toFixed(1)}`
    down = true
    return d
  }).join('')
}
