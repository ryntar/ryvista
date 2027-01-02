import { useEffect, useMemo, useState } from 'preact/hooks'
import { api, Refused, scope, type Answer } from './api.ts'
import type { Change } from './ask.tsx'
import { cell } from './csv.ts'
import { drawn, indexOf, ordered, without } from './esql.ts'
import { readFields, show, timeField, type Field } from './fields.ts'
import { fileName, saveFile } from './files.ts'
import { short } from './panels.ts'
import { TimePicker } from './pickers.tsx'
import { SeriesChart } from './series.tsx'
import { moment } from './time.ts'
import type { View } from './view.ts'

/** The rows drawn at once. All of them go into the file. */
const SHOWN = 500

const examples = (index: string): [string, string][] => [
  ['The newest documents', `FROM ${index}\n| SORT @timestamp DESC\n| LIMIT 100`],
  ['How many in each hour', `FROM ${index}\n| STATS documents = COUNT(*) BY time = BUCKET(@timestamp, 1 hour)\n| SORT time`],
  ['A word in the messages', `FROM ${index}\n| WHERE message LIKE "*timeout*"\n| KEEP @timestamp, message\n| LIMIT 100`],
]

/** Questions in ES|QL, and the answers as a table and, where it fits, as a chart. */
export function Esql({ view, change, desktop, onSignIn }: { view: View; change: Change; desktop: boolean; onSignIn: () => void }) {
  const { db } = view
  const [text, setText] = useState(view.esql || `FROM ${view.index || 'logs-*'}\n| LIMIT 100`)
  useEffect(() => { if (view.esql) setText(view.esql) }, [view.esql])
  const [out, setOut] = useState<{ answer: Answer; query: string } | null>(null)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const [turn, setTurn] = useState(0)
  const [about, setAbout] = useState<{ index: string; fields: Field[]; /** Why they are not known. */ error?: string } | null>(null)
  const [order, setOrder] = useState<{ by: number; up: boolean } | null>(null)
  const [said, setSaid] = useState('')
  const run = (query: string) => { setText(query); if (query.trim() === view.esql) setTurn(t => t + 1); else change({ esql: query.trim() }) }

  useEffect(() => {
    if (!view.esql) {
      // (one went back to before the question)
      setBusy(false); setOut(null); setError(''); setAbout(null)
      return
    }
    const stop = new AbortController()
    const fail = (e: unknown) => {
      if (stop.signal.aborted) return
      if (e instanceof Refused && e.status === 401) onSignIn()
      setError((e as Error).message)
      setOut(null)
      setBusy(false)
    }
    const ask = async () => {
      setBusy(true)
      setSaid('')
      // the time belongs to a field, and that to the indices of the question
      const index = indexOf(view.esql)
      const known = !index ? { index, fields: [], ...(!without(view.esql) && { error: 'Ryvista cannot tell which indices this question is about.' }) } : about?.index === index && !about.error ? about
        : await api.fields(db, index, stop.signal).then(c => ({ index, fields: readFields(c) }), e => ({ index, fields: [], error: (e as Error).message }))
      if (stop.signal.aborted) return
      const { fields } = known
      setAbout(known)
      const time = timeField(fields, view.timeField)
      const answer = await api.esql(db, view.esql, time ? scope(view, time, Date.now()).time : undefined, stop.signal)
      setOut({ answer, query: view.esql })
      setOrder(null)
      setError('')
      setBusy(false)
    }
    ask().catch(fail)
    return () => stop.abort()
  }, [db, view.esql, JSON.stringify(view.range), view.timeField, turn])

  const time = about && timeField(about.fields, view.timeField)
  const { columns = [], values = [] } = out?.answer ?? {}
  const rows = useMemo(() => (order ? ordered(values, order.by, order.up) : values), [out, order])
  const picture = useMemo(() => (out ? drawn(out.answer) : null), [out])
  const dates = columns.map(c => c.type === 'date' || c.type === 'date_nanos')
  const numbers = columns.map(c => /^(long|integer|double|unsigned_long)$/.test(c.type))
  const save = async () => {
    const lines = [columns.map(c => cell([c.name])), ...rows.map(r => r.map(v => cell(v === null ? [] : Array.isArray(v) ? v : [v])))]
    const data = new Blob(['\uFEFF', lines.map(l => `${l.join(',')}\r\n`).join('')], { type: 'text/csv' })
    try { setSaid(`Saved ${rows.length.toLocaleString('en')} rows${await saveFile(desktop, fileName(indexOf(out!.query) || 'answer', 'csv'), data)}`) } catch (e) { setSaid((e as Error).message) }
  }
  const index = about?.index || view.index || 'logs-*'
  return (
    <main class="explore esql">
      <form onSubmit={e => { e.preventDefault(); run(text) }}>
        <textarea rows={Math.min(14, Math.max(4, text.split('\n').length + 1))} spellcheck={false} autocapitalize="off" aria-label="A question in ES|QL" value={text} onInput={e => setText(e.currentTarget.value)}
          onKeyDown={e => { if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); run(e.currentTarget.value) } }} />
        <div class="row">
          <button class="primary">{busy ? 'Asking…' : 'Ask'}</button>
          {about && (time || about.fields.some(f => f.type === 'date')) && <TimePicker range={view.range} fields={about.fields} field={time} onRange={range => change({ range })} onField={f => change({ timeField: f })} />}
          <span class="soft small keys">Ctrl+Enter, on a Mac ⌘+Enter</span><span class="space" />
          <a class="link small" href="https://www.elastic.co/docs/reference/query-languages/esql" target="_blank" rel="noreferrer">The language</a>
        </div>
      </form>
      {error && <p class="banner error" role="alert">{error}</p>}
      {out?.answer.said && <p class="banner" role="status">The database says: {out.answer.said}</p>}
      {out && about?.error && <p class="banner" role="status">{about.index && `The fields of ${about.index} are not known. `}{about.error} So the time above was not asked for, and these may be rows of all times.</p>}
      {out?.answer.is_partial && <p class="banner" role="status">Some of the shards did not answer, so this is incomplete.</p>}
      {!out && !error && !busy && <div class="examples"><p class="soft">Try one of these:</p>{examples(index).map(([name, q]) => <button key={name} type="button" onClick={() => run(q)}><b>{name}</b><code>{q}</code></button>)}</div>}
      {out && <>
        <div class="row status"><span><b>{values.length.toLocaleString('en')}</b> {values.length === 1 ? 'row' : 'rows'}{out.answer.took !== undefined && <span class="soft"> in {out.answer.took} ms</span>}</span><span class="space" />
          {said && <span class="soft" role="status">{said}</span>}{values.length > 0 && <button class="quiet" onClick={save}>Save as CSV</button>}</div>
        {picture && <section class="panel-box picture">{picture.kind === 'time' ? <>
          {(picture.measure || picture.lines > picture.series.length) && <p class="soft small">{picture.measure && `${picture.measure} by ${picture.field}`}{picture.lines > picture.series.length && `${picture.measure ? ', ' : ''}the largest ${picture.series.length} of ${picture.lines}`}</p>}
          {picture.series.length > 1 && <ul class="legend">{picture.series.map((s, i) => <li key={s.name} class="line-of"><span class={`swatch b${i}`} /><span class="name">{s.name || '(empty)'}</span></li>)}</ul>}
          <SeriesChart times={picture.times} step={picture.step} stacked={false} series={picture.series.map((s, i) => ({ ...s, colour: i }))} onRange={(from, to) => change({ range: { from, to } })} />
        </> : <><p class="soft small">{picture.measure} by {picture.field}</p><ol class="top">{picture.bars.map(b => (
          <li key={b.name}><div class="line-of"><span class="name">{b.name || '(empty)'}</span><span class="space" /><b>{b.n === null ? '–' : short(b.n)}</b></div><div class="track">{b.n !== null && <div style={{ width: `${Math.max(0.5, (b.n / Math.max(...picture.bars.map(x => x.n ?? 0), 1e-300)) * 100)}%` }} />}</div></li>))}</ol></>}
        </section>}
        {values.length > 0 && <div class="scroll"><table class="list answer">
          <thead><tr>{columns.map((c, i) => <th key={i} class={numbers[i] ? 'num' : ''} title={c.type}><button onClick={() => setOrder(o => (o?.by !== i ? { by: i, up: !numbers[i] } : o.up === !numbers[i] ? { by: i, up: !o.up } : null))}>{c.name}{order?.by === i && <span aria-hidden="true"> {order.up ? '↑' : '↓'}</span>}</button></th>)}</tr></thead>
          <tbody>{rows.slice(0, SHOWN).map((r, k) => <tr key={k}>{r.map((v, i) => <td key={i} class={numbers[i] ? 'num' : ''}>{v === null ? <span class="soft">–</span> : dates[i] && typeof v === 'string' ? <span title={v}>{moment(Date.parse(v.replace(/(\.\d{3})\d+/, '$1')))}</span> : (Array.isArray(v) ? v : [v]).map(show).join(', ')}</td>)}</tr>)}</tbody>
        </table></div>}
        {values.length > SHOWN && <p class="end">The first {SHOWN} of {values.length.toLocaleString('en')} rows. The file has them all.</p>}
      </>}
    </main>
  )
}
