import { useEffect, useRef, useState } from 'preact/hooks'
import { moment, stepName, tick } from './time.ts'

type Bar = { at: number; n: number }
const HEIGHT = 96
const AXIS = 18
const number = new Intl.NumberFormat('en')

/** How many documents there are over time. Drag over it to look closer. */
export function Chart(p: { bars: Bar[]; step: number; from: number; to: number; loading: boolean; onRange: (from: number, to: number) => void }) {
  const box = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(0)
  const [over, setOver] = useState<number | null>(null)
  const [drag, setDrag] = useState<[number, number] | null>(null)
  const [asTable, setAsTable] = useState(false)
  useEffect(() => {
    const look = new ResizeObserver(([e]) => setWidth(Math.floor(e!.contentRect.width)))
    look.observe(box.current!)
    return () => look.disconnect()
  }, [asTable])

  const { bars, step } = p
  const start = bars[0]?.at ?? p.from
  const span = Math.max(1, bars.length * step)
  const most = Math.max(1, ...bars.map(b => b.n))
  const slot = width / Math.max(1, bars.length)
  const wide = Math.max(1, Math.min(24, slot - 2))
  const x = (i: number) => i * slot + (slot - wide) / 2
  const y = (n: number) => (n ? Math.max(2, (n / most) * (HEIGHT - 6)) : 0)
  const index = (e: PointerEvent) => {
    const left = box.current!.getBoundingClientRect().left
    return Math.max(0, Math.min(bars.length - 1, Math.floor((e.clientX - left) / slot)))
  }
  const choose = (a: number, b: number) => {
    const [i, j] = a < b ? [a, b] : [b, a]
    p.onRange(Math.max(p.from, start + i * step), Math.min(p.to, start + (j + 1) * step))
  }
  const every = Math.max(1, Math.ceil(84 / Math.max(slot, 0.01)))
  const shown = over === null ? null : bars[over]
  const label = (b: Bar) => `${moment(b.at, step)} – ${moment(b.at + step, step)}`

  return (
    <figure class={`chart ${p.loading ? 'loading' : ''}`}>
      <figcaption>
        <span>Documents per {stepName(step)}</span>
        <button class="quiet" onClick={() => setAsTable(!asTable)}>{asTable ? 'Show as chart' : 'Show as table'}</button>
      </figcaption>
      {asTable ? (
        <div class="bars-table"><table>
          <thead><tr><th>Time</th><th class="num">Documents</th></tr></thead>
          <tbody>{bars.map(b => <tr key={b.at}><td>{label(b)}</td><td class="num">{number.format(b.n)}</td></tr>)}</tbody>
        </table></div>
      ) : (
        <div
          ref={box} class="plot"
          onPointerDown={e => { if (e.button === 0 && bars.length) { box.current!.setPointerCapture(e.pointerId); setDrag([index(e), index(e)]) } }}
          onPointerMove={e => { if (!bars.length) return; const i = index(e); setOver(i); if (drag) setDrag([drag[0], i]) }}
          onPointerUp={() => { if (drag) { setDrag(null); choose(...drag) } }}
          onPointerCancel={() => setDrag(null)}
          onPointerLeave={() => setOver(null)}
        >
          <svg width={width} height={HEIGHT + AXIS} role="img" aria-label={`${number.format(bars.reduce((s, b) => s + b.n, 0))} documents over time`}>
            <line class="grid" x1="0" x2={width} y1={HEIGHT + 0.5} y2={HEIGHT + 0.5} />
            {over !== null && !drag && <rect class="over" x={over * slot} y="0" width={slot} height={HEIGHT} />}
            {drag && <rect class="drag" x={Math.min(...drag) * slot} y="0" width={(Math.abs(drag[1] - drag[0]) + 1) * slot} height={HEIGHT} />}
            {bars.map((b, i) => b.n > 0 && <path key={b.at} class="bar" d={column(x(i), HEIGHT - y(b.n), wide, y(b.n))} />)}
            {bars.map((b, i) => i % every === 0 && i * slot + 40 < width && <text key={b.at} x={i * slot} y={HEIGHT + 14}>{tick(b.at, step)}</text>)}
          </svg>
          <span class="most">{number.format(most)}</span>
          {shown && (
            <div class="tip" style={{ left: `${Math.max(90, Math.min(width - 90, ((shown.at - start + step / 2) / span) * width))}px` }}>
              <b>{number.format(shown.n)}</b> {shown.n === 1 ? 'document' : 'documents'}<br />{label(shown)}
            </div>
          )}
        </div>
      )}
    </figure>
  )
}

/** A column with a round top. */
function column(x: number, y: number, w: number, h: number): string {
  const r = Math.min(3, w / 2, h)
  return `M${x} ${y + h}v${r - h}q0 ${-r} ${r} ${-r}h${w - 2 * r}q${r} 0 ${r} ${r}v${h - r}z`
}
