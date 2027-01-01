import { useEffect, useRef, useState } from 'preact/hooks'
import { api, Refused, type Own } from './api.ts'
import { write } from './json.ts'
import { isKibana } from './kibana.ts'
import { ENCODINGS, encodingOf, kept, planned, ready, records, shapeOf, textOf, TYPES, typesOf, UNREAD, type Doc, type Shape, type Type } from './load.ts'
import { timeField, type Field } from './fields.ts'
import { bytes } from './overview.tsx'
import type { Range } from './time.ts'

const number = new Intl.NumberFormat('en')
/** What is looked at to find out the kind and the types: so many letters, so many documents. */
const LOOK = 512 << 10
const SAMPLE = 1000
/** What is sent at once. */
const DOCS = 1000
const LETTERS = 2 << 20

type Sample = { shape: Shape; docs: Doc[]; bad: number; why: string; types: Map<string, Type | ''> }
type State = { read: number; written: number; failed: number; bad: number; reasons: string[]; /** Letters that could not be read. */ odd: boolean; note: string }
export type Loaded = (index: string, range: Range | null) => void

async function* one(text: string) { yield text }

async function look(start: string, shape: Shape, whole: boolean): Promise<Sample> {
  const all = []
  for await (const r of records(one(start), shape)) if (all.push(r) >= SAMPLE) break
  // (the last one was cut off with the text. Of JSON it is no document then, and the one before it is whole)
  if (!whole && all.length > 1 && all.length < SAMPLE && (shape.kind === 'csv' || shape.kind === 'text' || 'bad' in all.at(-1)!)) all.pop()
  const docs = all.flatMap(r => ('doc' in r ? [r.doc] : []))
  const why = all.flatMap(r => ('bad' in r ? [r.bad] : []))
  return { shape, docs, bad: why.length, why: why[0] ?? '', types: new Map(typesOf(docs)) }
}

const example = (docs: Doc[], name: string) => {
  const v = docs.find(d => d[name] !== undefined && d[name] !== null && d[name] !== '')?.[name]
  return (typeof v === 'string' ? v : write(v)).slice(0, 80)
}

const nameFor = (file: string) => file.toLowerCase().replace(/\.gz$/, '').replace(/\.[a-z0-9]{1,6}$/, '').replace(/[^a-z0-9\p{Ll}_.-]+/gu, '-').replace(/^[-_.+]+|[-.]+$/g, '') || 'my-file'

/** A file becomes an index: what is in it, what the fields are, and then it goes into the database. */
export function Loader({ db, file, onDone, onClose }: { db: string; file: File; onDone: Loaded; onClose: () => void }) {
  const [start, setStart] = useState<{ text: string; whole: boolean; encoding: string } | null>(null)
  const [sample, setSample] = useState<Sample | null>(null)
  const [index, setIndex] = useState(nameFor(file.name))
  const [names, setNames] = useState<string[]>([])
  const [state, setState] = useState<State | null>(null)
  const [ended, setEnded] = useState('')
  const [error, setError] = useState('')
  const running = useRef<AbortController | null>(null)
  const range = useRef<[number, number]>([Infinity, -Infinity])
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => { dialog.current!.showModal(); return () => running.current?.abort() }, [])
  useEffect(() => { api.indices(db).then(i => setNames([...(i.indices ?? []), ...(i.aliases ?? []), ...(i.data_streams ?? [])].map(x => x.name)), () => {}) }, [db])
  const begin = async (wanted?: string) => {
      const encoding = wanted ?? await encodingOf(file, file.name)
      let text = ''
      let whole = true
      for await (const p of textOf(file, file.name, undefined, encoding)) { text += p; if (text.length >= LOOK) { whole = false; break } }
      if (!text.trim()) throw new Error('This file is empty')
      if (text.slice(0, 2000).includes('\0')) throw new Error('This is no text. Ryvista reads CSV, JSON and logs, also packed as .gz. Save a spreadsheet as CSV first.')
      setStart({ text, whole, encoding })
      setSample(await look(text, shapeOf(text), whole))
      setError('')
  }
  const failed = (e: unknown) => setError((e as Error).message)
  useEffect(() => { begin().catch(failed) }, [file])

  const reshape = (shape: Shape) => void look(start!.text, shape, start!.whole).then(setSample, failed)
  const there = names.includes(index.trim())
  const good = !!sample?.docs.length && /^[^A-Z\\/*?"<>|\s,#:_+.-][^A-Z\\/*?"<>|\s,#:]*$/.test(index.trim())

  const run = async () => {
    const { shape } = sample!
    const name = index.trim()
    const stop = (running.current = new AbortController())
    const s: State = { read: 0, written: 0, failed: 0, bad: 0, reasons: [], odd: false, note: '' }
    const show = () => setState({ ...s, reasons: [...s.reasons] })
    setError('')
    show()
    let batch: Doc[] = []
    let letters = 0
    const send = async (last: boolean) => {
      const r = await api.load(db, name, batch, last, stop.signal)
      s.written += r.written
      s.failed += r.failed
      s.note = r.note ?? ''
      for (const reason of r.reasons) if (s.reasons.length < 5 && !s.reasons.includes(reason)) s.reasons.push(reason)
      batch = []
      letters = 0
      show()
    }
    try {
      // (in an index that is there its own types count)
      const own = there ? kept(await api.fields(db, name), await api.formats(db, name).catch(() => ({}))) : undefined
      const { types, fields } = planned(sample!.types, sample!.docs, own)
      if (!there) {
        await api.manage(db, { do: 'create_index', index: name, shards: 1, fields })
        // (when the first documents do not arrive, the next try finds the index there)
        setNames(n => [...n, name])
      }
      else if (fields.length) {
        await api.manage(db, { do: 'add_fields', index: name, fields }).catch((e: Refused) => {
          if (e.status !== 403) throw e
          // (who may only write leaves it to the database: then the first value decides)
          for (const [f, t] of fields) if (t !== 'long') types.delete(f)
          s.reasons.push(`New fields get the type of their first value: ${e.message}`)
        })
      }
      const time = timeField([...sample!.types.keys()].filter(f => types.get(f) === 'date').map((name): Field => ({ name, type: 'date', exact: name, nanos: false })), '')?.name
      const told = new Set<string>()
      const watched = async function* () {
        for await (const p of textOf(file, file.name, n => { s.read = n }, start!.encoding)) { s.odd ||= p.includes(UNREAD); yield p }
      }
      for await (const r of records(watched(), shape)) {
        if (stop.signal.aborted) break
        if ('bad' in r) { s.bad++; if (s.reasons.length < 5) s.reasons.push(`Not read: ${r.bad}`); continue }
        const made = ready(r.doc, types)
        if ('bad' in made) { s.bad++; if (s.reasons.length < 5 && !told.has(made.field)) s.reasons.push(made.bad); told.add(made.field); continue }
        const { doc } = made
        if (time && doc[time]) { const t = typeof doc[time] === 'string' ? Date.parse(doc[time] as string) : NaN; if (t < range.current[0]) range.current[0] = t; if (t > range.current[1]) range.current[1] = t }
        const long = write(doc).length
        if (batch.length >= DOCS || (batch.length && letters + long > LETTERS)) await send(false)
        batch.push(doc)
        letters += long
      }
      if (stop.signal.aborted) throw new Error('Stopped')
      await send(true)
      setEnded('Done')
    } catch (e) {
      if (stop.signal.aborted) setEnded(s.written ? 'Stopped. What was written until then stays.' : 'Stopped')
      else if (s.written) { setEnded('It broke off. What was written until then stays.'); setError((e as Error).message) }
      else { setState(null); setError((e as Refused).message) }
    }
  }
  const finish = () => { const [from, to] = range.current; onDone(index.trim(), from <= to ? { from, to: to + 1000 } : null) }
  const busy = !!state && !ended
  const kind = sample?.shape.kind

  return (
    <dialog ref={dialog} class="wide-form" onClose={onClose} onCancel={e => { if (busy) e.preventDefault() }}>
      <form class="panel-form" onSubmit={e => { e.preventDefault(); void run() }}>
        <h1>Load {file.name}</h1>
        {error && <p class="error" role="alert">{error}</p>}
        {state ? <>
          <progress max={file.size} value={ended === 'Done' ? file.size : Math.min(state.read, file.size)} aria-label="How much of the file was read" />
          <p role="status"><b>{number.format(state.written)}</b> {state.written === 1 ? 'document' : 'documents'} written{ended ? '' : `, ${bytes(state.read)} of ${bytes(file.size)} read`}{ended && ended !== 'Done' && <>. {ended}</>}</p>
          {state.odd && <p class="warn-text small">Some letters could not be read and stand there as {UNREAD}: this file may have another encoding.</p>}
          {state.note && <p class="warn-text small">{state.note}</p>}
          {state.failed + state.bad > 0 && <div class="small"><p class="warn-text">{number.format(state.failed + state.bad)} left out:</p><ul class="log">{state.reasons.map(r => <li key={r}>{r}</li>)}</ul></div>}
          <div class="row">{busy ? <button type="button" class="second" onClick={() => running.current?.abort()}>Stop</button>
            : <><button type="button" class="primary" disabled={!state.written} onClick={finish}>Look at the documents</button><button type="button" class="link" onClick={() => dialog.current!.close()}>Close</button></>}</div>
        </> : !sample ? !error && <p class="soft">Looking into the file…</p> : <>
          <label>Kind of file <select value={kind === 'csv' ? `csv${sample.shape.kind === 'csv' ? sample.shape.separator : ''}` : kind} onChange={e => {
            const v = e.currentTarget.value
            reshape(v.startsWith('csv') ? { kind: 'csv', separator: v.slice(3), head: sample.shape.kind === 'csv' ? sample.shape.head : true } : { kind: v as 'text' })
          }}><option value="csv,">Table, with commas</option><option value="csv;">Table, with semicolons</option><option value={'csv\t'}>Table, with tabs</option><option value="csv|">Table, with |</option><option value="lines">JSON, a document on each line</option><option value="array">JSON, a list of documents</option><option value="text">Log or text, by its lines</option></select></label>
          {sample.shape.kind === 'csv' && <label class="check"><input type="checkbox" checked={sample.shape.head} onChange={e => reshape({ ...sample.shape, head: e.currentTarget.checked } as Shape)} />The first row has the names of the columns</label>}
          <label>Letters are in <select value={start!.encoding} onChange={e => { begin(e.currentTarget.value).catch(failed) }}>{ENCODINGS.map(([e, name]) => <option key={e} value={e}>{name}</option>)}</select></label>
          {start!.text.includes(UNREAD) ? <p class="warn-text small">Some letters cannot be read this way.</p> : !start!.encoding.startsWith('utf') && <p class="soft small">This is no UTF-8. Look at the examples: are the letters right?</p>}
          {!sample.docs.length ? <p class="error">No document could be read this way. Choose another kind.</p> : <>
            {sample.bad > 0 && <p class="warn-text small">{number.format(sample.bad)} at the beginning could not be read, and would be left out: {sample.why}</p>}
            {!there && <div class="scroll fields-of"><table class="list"><thead><tr><th>Field</th><th>Is a</th><th>For example</th></tr></thead><tbody>
              {[...sample.types].map(([name, type]) => <tr key={name}><td>{name}</td>
                <td><select aria-label={`Type of ${name}`} value={type} onChange={e => { const t = e.currentTarget.value as Type | ''; setSample(s => s && { ...s, types: new Map(s.types).set(name, t) }) }}>{TYPES.map(([t, words]) => <option key={t} value={t}>{words}</option>)}<option value="">left out</option></select></td>
                <td class="soft example">{example(sample.docs, name)}</td></tr>)}</tbody></table></div>}
            {[...sample.types.values()].includes('date') && <p class="soft small">Times without a zone are taken as times of this computer.</p>}
          </>}
          <label>Name of the index <input type="text" required spellcheck={false} autocapitalize="off" autocomplete="off" value={index} onInput={e => setIndex(e.currentTarget.value)} /></label>
          {there ? <p class="warn-text small">There is an index {index.trim()} already. The documents are added to it. Its fields keep their types, and those it does not have are added.</p> : !good && sample.docs.length > 0 && <p class="soft small">Small letters, digits, - and _ only.</p>}
          <div class="row"><button class="primary" disabled={!good}>{there ? 'Add to this index' : 'Load'}</button><button type="button" class="link" onClick={() => dialog.current!.close()}>Cancel</button></div>
        </>}
        {!sample && !state && error && <div class="row"><button type="button" class="link" onClick={() => dialog.current!.close()}>Close</button></div>}
      </form>
    </dialog>
  )
}

/** A button, and the page itself: a file can be dropped on it. */
export function LoadButton({ db, allowed, own, onKibana, onAllowed, onDone, plain }: { db: string; allowed: boolean; own?: Own | undefined; onKibana: (file: File) => void; onAllowed: () => void; onDone: Loaded; plain?: boolean }) {
  const [file, setFile] = useState<File | null>(null)
  const [asking, setAsking] = useState<File | null>(null)
  const [over, setOver] = useState('')
  const [error, setError] = useState('')
  const input = useRef<HTMLInputElement>(null)
  const take = async (files: FileList | null | undefined) => {
    const f = files?.[0]
    if (!f) return
    if (files.length > 1) { setOver('One file at a time, please'); setTimeout(() => setOver(''), 3000); return }
    // (dashboards that were exported from Kibana are no documents)
    const start = await f.slice(0, 1 << 20).text().catch(() => '')
    if (isKibana(start)) onKibana(f)
    else (allowed ? setFile : setAsking)(f)
  }
  const latest = useRef(take)
  latest.current = take
  useEffect(() => {
    const files = (e: DragEvent) => !!e.dataTransfer?.types.includes('Files') && !document.querySelector('dialog[open]')
    const move = (e: DragEvent) => { if (files(e)) { e.preventDefault(); setOver('Drop a CSV, JSON or log file here') } }
    const leave = (e: DragEvent) => { if (!e.relatedTarget) setOver('') }
    const drop = (e: DragEvent) => { if (!files(e)) return; e.preventDefault(); setOver(''); void latest.current(e.dataTransfer!.files) }
    addEventListener('dragover', move); addEventListener('dragleave', leave); addEventListener('drop', drop)
    return () => { removeEventListener('dragover', move); removeEventListener('dragleave', leave); removeEventListener('drop', drop) }
  }, [])
  const allow = async () => {
    try { await api.putDatabase({ ...own!, old: own!.name, manage: true }); setFile(asking); setAsking(null); onAllowed() } catch (e) { setError((e as Error).message) }
  }
  return (
    <>
      <button type="button" class={plain ? 'link' : 'second'} onClick={() => input.current!.click()}>Load a file</button>
      <input ref={input} type="file" hidden accept=".csv,.tsv,.json,.ndjson,.jsonl,.log,.txt,.gz" onChange={e => { void take(e.currentTarget.files).finally(() => { input.current!.value = '' }) }} />
      {over && <div class="drop" role="status"><p>{over}</p></div>}
      {asking && <Allow db={db} error={error} onYes={allow} onClose={() => setAsking(null)} />}
      {file && <Loader db={db} file={file} onClose={() => setFile(null)} onDone={(i, r) => { setFile(null); onDone(i, r) }} />}
    </>
  )
}

function Allow({ db, error, onYes, onClose }: { db: string; error: string; onYes: () => void; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => dialog.current!.showModal(), [])
  return (
    <dialog ref={dialog} onClose={onClose}><div class="panel-form"><h1>Allow changes in {db}?</h1>
      <p class="soft">Until now Ryvista only reads from this database. To load a file it has to write. Then there is also the page "Manage". You can switch it off again under "Databases".</p>
      {error && <p class="error" role="alert">{error}</p>}
      <div class="row"><button class="primary" onClick={onYes}>Allow changes</button><button class="link" onClick={() => dialog.current!.close()}>Cancel</button></div></div></dialog>
  )
}
