import { useEffect, useMemo, useRef, useState } from 'preact/hooks'
import { api } from './api.ts'
import { readFields, type Field } from './fields.ts'
import { bring, readExport, settle, type Brought, type Thing } from './kibana.ts'
import { save, saved } from './saved.ts'
import { encodeView } from './view.ts'

/** The largest export that is read: it is text, and all of it is looked at at once. */
const MOST = 50 << 20

/** Dashboards of Kibana, from the file it writes. Nothing goes into the database: they are kept where the saved views are. */
export function Importer({ db, file: given, onDone, onClose }: { db: string; file?: File; onDone: (view: string) => void; onClose: () => void }) {
  const [things, setThings] = useState<Thing[] | null>(null)
  const [names, setNames] = useState<Record<string, string>>({})
  const [known, setKnown] = useState<string[]>([])
  const [fields, setFields] = useState<Map<string, Field[] | null>>(new Map())
  const [off, setOff] = useState<Set<string>>(new Set())
  const [error, setError] = useState('')
  const dialog = useRef<HTMLDialogElement>(null)
  const input = useRef<HTMLInputElement>(null)
  useEffect(() => dialog.current!.showModal(), [])
  useEffect(() => { api.indices(db).then(i => setKnown([...(i.aliases ?? []), ...(i.data_streams ?? []), ...(i.indices ?? [])].map(x => x.name)), () => {}) }, [db])

  const take = async (file: File | undefined) => {
    if (!file) return
    setError('')
    try {
      if (file.size > MOST) throw new Error('This file is too large to be an export of dashboards')
      const all = readExport(await file.text())
      if (!all.some(t => t.type === 'dashboard' || t.type === 'search')) throw new Error(all.length ? 'There is no dashboard in this file, only parts of some. Export the dashboard itself.' : 'This is no export of Kibana. Make one there under "Stack Management", "Saved Objects": choose the dashboards, then "Export".')
      setThings(all)
    } catch (e) { setError((e as Error).message) }
  }
  useEffect(() => void take(given), [given])

  const found = useMemo(() => things && bring(things, names), [things, names])
  // (the ids that had no index at the beginning: a name that is being typed does not take its own field away)
  const asked = useMemo(() => (things ? bring(things).unknown : []), [things])
  const all = found ? [...found.dashboards, ...found.searches] : []
  const indices = [...new Set(all.flatMap(b => [b.view.index, ...b.view.panels.map(p => p.index)]))].filter(Boolean)
  useEffect(() => {
    const stop = new AbortController()
    const timer = setTimeout(() => {
      for (const index of indices.filter(i => !fields.has(i))) {
        api.fields(db, index, stop.signal).then(readFields, () => null).then(f => stop.signal.aborted || setFields(m => new Map(m).set(index, f)))
      }
    }, 300)
    return () => { clearTimeout(timer); stop.abort() }
  }, [indices.join('\n'), db])
  const ready = indices.every(i => fields.has(i))
  const settled = (b: Brought) => (ready ? settle(b, i => fields.get(i) ?? null) : b)
  const there = new Set(saved().map(s => s.name))
  const key = (b: Brought) => `${b.view.page} ${b.name}`
  const chosen = all.filter(b => !off.has(key(b)) && b.kept > 0)

  // (without its index a panel would quietly show the documents of another one)
  const nameless = !!found?.unknown.length

  const finish = () => {
    for (const b of chosen) {
      if (!save({ name: b.name, view: encodeView({ ...settled(b).view, db }) })) { setError('This browser does not let pages keep anything'); return }
    }
    onDone(encodeView({ ...settled(chosen[0]!).view, db }))
  }
  const line = (raw: Brought) => {
    const b = settled(raw)
    const lost = b.notes.filter(n => n.lost)
    const other = b.notes.filter(n => !n.lost)
    return (
      <li key={key(b)}>
        <label class="check"><input type="checkbox" disabled={!b.kept} checked={!off.has(key(b)) && b.kept > 0} onChange={() => setOff(o => { const n = new Set(o); if (!n.delete(key(b))) n.add(key(b)); return n })} /><span><b>{b.name}</b> <span class="soft">{b.view.page === 'dashboard' ? `${b.kept} of ${b.of} ${b.of === 1 ? 'panel' : 'panels'}` : 'a search'}{b.view.index && `, ${b.view.index}`}</span></span></label>
        {there.has(b.name) && <p class="small warn-text">It takes the place of what you have saved under this name.</p>}
        {lost.length > 0 && <details class="small" open={lost.length < 6}><summary>{lost.length} could not come over</summary><ul>{lost.map(n => <li key={n.panel + n.text}><b>{n.panel}</b>: {n.text}</li>)}</ul></details>}
        {other.length > 0 && <details class="small"><summary>{other.length} {other.length === 1 ? 'thing is' : 'things are'} different</summary><ul>{other.map(n => <li key={n.panel + n.text}>{n.panel && <><b>{n.panel}</b>: </>}{n.text}</li>)}</ul></details>}
      </li>
    )
  }
  return (
    <dialog ref={dialog} class="wide-form" onClose={onClose} onClick={e => { if (e.target === dialog.current) dialog.current!.close() }}>
      <form class="panel-form importer" onSubmit={e => { e.preventDefault(); if (chosen.length && ready && !nameless) finish() }}>
        <h1>Dashboards from Kibana</h1>
        {!found ? <>
          <p class="soft">In Kibana open "Stack Management", then "Saved Objects", choose your dashboards and press "Export", with "Include related objects". Here you choose the file it gives you. Nothing is written into the database.</p>
          <p><button type="button" class="primary" onClick={() => input.current!.click()}>Choose the file</button></p>
          <input ref={input} type="file" hidden accept=".ndjson,.json" onChange={e => { void take(e.currentTarget.files?.[0]); e.currentTarget.value = '' }} />
        </> : <>
          {asked.length > 0 && <fieldset><legend>Some data views are not in this file. Which indices are they?</legend>
            {asked.map(id => <label key={id}><span class="name id">{id}</span><input type="text" list="known-indices" placeholder="logs-*" spellcheck={false} autocapitalize="off" autocomplete="off" value={names[id] ?? ''} onInput={e => setNames({ ...names, [id]: e.currentTarget.value })} /></label>)}
            <datalist id="known-indices">{known.map(n => <option key={n} value={n} />)}</datalist></fieldset>}
          <ul class="brought">{all.map(line)}</ul>
        </>}
        {error && <p class="error" role="alert">{error}</p>}
        <div class="row">{found && <button class="primary" disabled={!chosen.length || !ready || nameless}>{nameless ? 'Name the indices first' : !ready ? 'Looking at the indices…' : chosen.length === 1 ? 'Save and open it' : `Save ${chosen.length}, open the first`}</button>}<button type="button" class="link" onClick={() => dialog.current!.close()}>Cancel</button></div>
      </form>
    </dialog>
  )
}
