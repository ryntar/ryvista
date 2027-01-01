import { useEffect, useMemo, useState } from 'preact/hooks'
import { api, scope, type Some } from './api.ts'
import type { Field } from './fields.ts'
import { ANY, linesOf, messageField, patterns, spark, type Line } from './patterns.ts'
import { bounds, moment } from './time.ts'
import type { Filter, View } from './view.ts'

const number = new Intl.NumberFormat('en')
const PARTS = 24
const SHOWN = 100

type Props = { view: View; stamp: string; fields: Field[]; time: Field | null; onField: (name: string) => void; onFilter: (f: Filter, show: boolean) => void; onError: (e: unknown) => void }

/** Messages that say the same, each kind once: how many there are, and when. */
export function Similar({ view, stamp, fields, time, onField, onFilter, onError }: Props) {
  const field = view.group === '-' || !fields.some(f => f.name === view.group) ? messageField(fields) : view.group
  const [found, setFound] = useState<{ lines: Line[]; read: number; total: number; part: boolean; from: number; to: number; field: string } | null>(null)
  const [failed, setFailed] = useState(false)
  const [rare, setRare] = useState(false)
  const [all, setAll] = useState(false)
  const [open, setOpen] = useState('')
  useEffect(() => {
    if (!field) return
    const stop = new AbortController()
    const now = Date.now()
    setFailed(false)
    api.drawn(view.db, scope(view, time, now), field, stop.signal).then((r: Some) => {
      setFound({ lines: linesOf(r.hits?.hits ?? [], field, time?.name ?? ''), read: r.hits?.hits?.length ?? 0, total: r.hits?.total?.value ?? 0, part: !!(r.timed_out || r._shards?.failed), field, ...bounds(view.range, now) })
    }).catch(e => { if (!stop.signal.aborted) { setFailed(true); setFound(null); onError(e) } })
    return () => stop.abort()
  }, [stamp, field, time])
  const list = useMemo(() => { const p = patterns(found?.lines ?? []); return rare ? p.reverse() : p }, [found, rare])
  const texts = fields.filter(f => /^(text|match_only_text|keyword|wildcard)$/.test(f.type))

  if (!field) return <p class="soft empty">There is no text in these documents that could be compared.</p>
  // (what went wrong is told above)
  if (failed) return null
  if (!found) return <p class="soft empty">Reading the messages…</p>
  // (also those without this field: the rest of the documents has as many of them)
  const drawn = found.read
  const whole = drawn >= found.total
  // (of very many documents some were drawn, and the counts are what that means for all)
  const count = (n: number) => (whole || drawn === 0 ? number.format(n) : `≈ ${number.format(Number(((n / drawn) * found.total).toPrecision(2)))}`)
  const words = !/^(keyword|wildcard)$/.test(fields.find(f => f.name === field)?.type ?? '')
  const as = (op: 'like' | 'unlike', pattern: string): Filter => ({ op, field, pattern, words })
  return (
    <>
      <div class="row small similar-head">
        <label class="row">Compare <select value={field} onChange={e => onField(e.currentTarget.value)}>{texts.map(f => <option key={f.name}>{f.name}</option>)}</select></label>
        <span class="soft">{number.format(list.length)} {list.length === 1 ? 'kind' : 'kinds'} of messages{!whole && `, found in ${number.format(drawn)} documents drawn at random`}{found.part && '. The database gave only a part of them: choose a shorter time'}</span>
        <span class="space" />
        <button class="quiet" aria-pressed={rare} onClick={() => setRare(!rare)}>{rare ? 'Rare first' : 'Frequent first'}</button>
      </div>
      {!list.length ? <p class="soft empty">No document here has a text in {field}.</p> : <div class="scroll"><table class="list similar"><thead><tr><th class="num">Documents</th>{time && <th>When</th>}<th>Message</th><th><span class="hidden">Filter</span></th></tr></thead><tbody>
        {list.slice(0, all ? undefined : SHOWN).map(p => {
          const bars = spark(p.times, found.from, found.to, PARTS)
          const most = Math.max(...bars, 1)
          return (
            <tr key={p.text}>
              <td class="num"><b>{count(p.count)}</b><span class="soft small">{((p.count / drawn) * 100).toFixed(p.count / drawn < 0.1 ? 1 : 0)}%</span></td>
              {time && <td><svg class="spark" viewBox={`0 0 ${PARTS * 4} 24`} width={PARTS * 4} height="24" role="img" aria-label={p.times.length ? `From ${moment(p.times.reduce((a, b) => Math.min(a, b)))} to ${moment(p.times.reduce((a, b) => Math.max(a, b)))}` : ''}>
                <title>{p.times.length ? `From ${moment(p.times.reduce((a, b) => Math.min(a, b)))} to ${moment(p.times.reduce((a, b) => Math.max(a, b)))}` : ''}</title>
                {bars.map((n, i) => n > 0 && <rect key={i} x={i * 4} width="3" y={24 - Math.max(2, (n / most) * 24)} height={Math.max(2, (n / most) * 24)} rx="1" />)}</svg></td>}
              <td class="said"><button class="link" aria-expanded={open === p.text} title="Show one of them" onClick={() => setOpen(open === p.text ? '' : p.text)}>{p.text.split(ANY).map((t, i) => <>{i > 0 && <i>{ANY}</i>}{t}</>)}</button>{open === p.text && <pre>{p.example}</pre>}</td>
              <td class="acts"><button class="quiet" title={words ? 'Show the documents with these words. Others may stand around them' : 'Show the documents with such a message'} onClick={() => onFilter(as('like', p.text), true)}>Show</button><button class="quiet" title={words ? 'Leave out the documents with these words, whatever stands around them' : 'Leave out such messages'} onClick={() => onFilter(as('unlike', p.text), false)}>Hide</button></td>
            </tr>
          )
        })}</tbody></table>{!all && list.length > SHOWN && <p class="more"><button class="link" onClick={() => setAll(true)}>{number.format(list.length - SHOWN)} more</button></p>}</div>}
    </>
  )
}
