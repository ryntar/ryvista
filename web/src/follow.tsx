import { useCallback, useEffect, useRef, useState } from 'preact/hooks'
import { api, Refused, type Follow, type Followed, type FollowList, type Looked, type Own } from './api.ts'
import type { Change } from './ask.tsx'
import { beside } from './dialog.ts'
import { Sure } from './sure.tsx'
import { write } from './json.ts'
import { bytes } from './overview.tsx'
import { moment } from './time.ts'
import { START } from './view.ts'

const number = new Intl.NumberFormat('en')
const on = (n: number) => moment(n, 1000)
const count = (n: number, one: string) => `${number.format(n)} ${one}${n === 1 ? '' : 's'}`
const KEEP = [7, 30, 90, 365]
const lastPart = (path: string) => path.replace(/[\\/]+$/, '').split(/[\\/]/).at(-1) ?? ''
const join = (folder: string, name: string) => { const by = folder.includes('\\') ? '\\' : '/'; return folder.endsWith(by) ? folder + name : folder + by + name }

/** Files that do not go on. */
export const stuck = (l: FollowList | null) => l?.follows.filter(f => f.follow.on && f.status.error).length ?? 0

/** The name of an index for a file: "/var/log/shop.log" goes into "logs-shop". */
export function indexFor(path: string): string {
  // (two lines in a name would make a data stream of it in Elasticsearch)
  const name = lastPart(path).toLowerCase().replace(/\.(log|txt|json|jsonl|ndjson|out)$/, '').replace(/[^a-z0-9\p{Ll}]+/gu, '_').replace(/^_+|_+$/g, '')
  return name && name !== 'logs' && name !== 'log' ? `logs-${name}` : 'logs-files'
}

/** The log files that are followed, and how far each of them is. */
export function LogFiles({ list, db, own, databases, onChange, onAllowed, change }: { list: FollowList; db: string; own: Own[] | null; databases: string[]; onChange: () => void; onAllowed: () => void; change: Change }) {
  const [adding, setAdding] = useState(false)
  const [error, setError] = useState('')
  const run = (what: Promise<unknown>) => void what.then(() => { setError(''); onChange() }, e => setError((e as Error).message))
  const mac = /Mac/.test(navigator.userAgent)
  return (
    <main class="overview alerts">
      {error && <p class="banner error" role="alert">{error}</p>}
      {!list.follows.length ? <div class="empty"><h2>No log files yet</h2>
        <p class="soft">{list.changeable ? 'Choose a log file of this computer. What is in it, and every line that comes, can be searched a moment later.' : 'The files that are followed are set in the config file of Ryvista.'}</p>
        {list.changeable && <button class="primary" onClick={() => setAdding(true)}>Follow a log file</button>}</div>
      : <>
        <ul class="alert-list">{list.follows.map(f => <One key={[f.follow.db, f.follow.index, f.follow.path].join('\n')} {...f} changeable={list.changeable}
          onPut={(follow, deleteOlder) => run(api.putFollow(follow, deleteOlder))} onRemove={() => run(api.removeFollow(f.follow))} onAgain={() => run(api.followAgain(f.follow))}
          onOpen={() => change({ ...START, db: f.follow.db, index: f.follow.index, live: true, range: { last: 3_600_000 } })} />)}</ul>
        {list.changeable && <p class="row"><button class="second" onClick={() => setAdding(true)}>Follow another file</button></p>}</>}
      {list.changeable && <p class="soft small">Files are read while Ryvista is open{mac ? '. On this Mac it stays open when you close its window: quit it with ⌘Q' : ', also when its window is minimized'}. What is written while it is closed is read at the next start.</p>}
      {adding && <FollowForm db={db} own={own} databases={databases} onAllowed={onAllowed} onClose={() => setAdding(false)} onDone={() => { setAdding(false); onChange() }} />}
    </main>
  )
}

function One({ follow: f, status: s, files, count: n, size, left, written, failed, lost, changeable, onPut, onRemove, onAgain, onOpen }: Followed & { changeable: boolean; onPut: (f: Follow, deleteOlder?: boolean) => void; onRemove: () => void; onAgain: () => void; onOpen: () => void }) {
  const [open, setOpen] = useState(false)
  const [shorter, setShorter] = useState<number | undefined>()
  // (the last line waits for a moment: it may not be finished)
  const behind = left > 64 * 1024
  const [state, name] = !f.on ? ['off', 'Switched off'] : s.error ? ['failed', 'Waiting'] : behind ? ['new', 'Reading'] : n ? ['quiet', 'Following'] : ['new', 'No file yet']
  return (
    <li class={`alert is-${state}`}>
      <div class="row"><span class="state">{name}</span><h2>{f.path}</h2><span class="space" />
        {written > 0 && <button class="quiet" onClick={onOpen}>Show the documents</button>}
        {changeable && <button class="quiet" onClick={() => onPut({ ...f, on: !f.on })}>{f.on ? 'Switch off' : 'Switch on'}</button>}</div>
      <p class="soft">{n > 1 && `${count(n, 'file')}, `}into <b>{f.index}</b> in {f.db}. {f.keep_days ? `Documents are kept for ${count(f.keep_days, 'day')}.` : 'Documents are kept for ever.'}</p>
      {f.on && s.error ? <p class="error">{s.error}</p> : f.on && !n ? <p class="soft">There is no such file yet. It is read as soon as it is there.</p> : null}
      {f.on && behind && size > 0 && <progress max={size} value={size - left} aria-label="How much was read" />}
      <p><b>{count(written, 'document')}</b> <span class="soft">written{s.last > 0 && `, the last at ${on(s.last)}`}{behind && `, ${bytes(left)} to go`}</span></p>
      {lost && <p class="error">The file with how far Ryvista has read was broken, so only what comes from now on is read. {changeable ? 'To have the rest too, read them from the beginning again: lines that are there already are then there twice, and those are not deleted after some days.' : 'To have the rest too, follow them into a new index.'}</p>}
      {failed > 0 && <p class="error">{count(failed, 'line')} could not be written.</p>}
      {s.plain > 0 && <p class="soft small">{count(s.plain, 'line')} did not fit the fields of the index, and can be found as text only.</p>}
      {s.old > 0 && <p class="soft small">{count(s.old, 'line')} left out: older than {count(f.keep_days ?? 0, 'day')}.</p>}
      {(failed > 0 || s.plain > 0) && s.reasons.length > 0 && <details class="small"><summary>Why</summary><ul class="log">{s.reasons.map(r => <li key={r}>{r}</li>)}</ul></details>}
      {s.more > 0 && <p class="error">{count(s.more, 'older file')} more fit, and are not followed: these are too many.</p>}
      {s.links > 0 && <p class="error">{count(s.links, 'link')} left out: neither the owner of the file nor the user of Ryvista made {s.links === 1 ? 'it' : 'them'}.</p>}
      {files.filter(x => x.note).slice(0, 3).map(x => <p key={x.path} class="soft small">{lastPart(x.path)}: {x.note}</p>)}
      <p class="row small"><button class="link" aria-expanded={open} onClick={() => setOpen(!open)}>{open ? 'Less' : 'More'}</button><span class="space" />
        {open && changeable && <><button class="link" title="For an index that was deleted. What is there already stays as it is" onClick={onAgain}>Read from the beginning again</button><Sure label="Follow no longer" ask="What was read stays in the database." yes="Follow it no longer" onYes={onRemove} /></>}</p>
      {open && <>
        {changeable && <label class="row small keep">Keep documents <Keep value={shorter ?? f.keep_days} onValue={keep => { if (keep && keep < (f.keep_days ?? Infinity)) setShorter(keep); else { setShorter(undefined); if (keep !== f.keep_days) onPut(kept(f, keep)) } }} /></label>}
        {changeable && shorter && <Shorter follow={f} days={shorter} onYes={() => { onPut(kept(f, shorter), true); setShorter(undefined) }} onNo={() => setShorter(undefined)} />}
        <div class="scroll rows-box"><table class="list"><thead><tr><th>File</th><th class="num">Size</th><th class="num">To be read</th><th /></tr></thead>
          <tbody>{files.map(x => <tr key={x.path}><td class="wrap">{x.path}</td><td class="num">{bytes(x.size)}</td><td class="num">{x.left ? bytes(x.left) : '–'}</td><td class="soft wrap">{x.note}</td></tr>)}</tbody></table></div>
        {n > files.length && <p class="soft small">and {count(n - files.length, 'file')} more</p>}</>}
    </li>
  )
}

/** Says what would be lost before it is. */
function Shorter({ follow: f, days, onYes, onNo }: { follow: Follow; days: number; onYes: () => void; onNo: () => void }) {
  const [old, setOld] = useState<number | null>(null)
  useEffect(() => {
    const stop = new AbortController()
    setOld(null)
    api.olderThan(f, days, stop.signal).then(setOld, () => {})
    return () => stop.abort()
  }, [f.db, f.index, f.path, days])
  return (
    <div role="alert">
      <p>{old === null ? 'Documents' : count(old, 'document')} of these files in <b>{f.index}</b>{old === 1 ? ' is' : ' are'} older than {count(days, 'day')}{old === null && ', if there are any'}. {old === 0 ? 'Nothing is deleted now, and later each one when it is that old.' : 'They are deleted for good, and later each one when it is that old.'}</p>
      <p class="row"><button class={old === 0 ? 'primary' : 'primary bad'} onClick={onYes}>{old === 0 ? `Keep for ${count(days, 'day')}` : 'Delete them'}</button><button class="link" onClick={onNo}>Leave it as it is</button></p>
    </div>
  )
}

const kept = ({ keep_days: _, ...f }: Follow, days: number | undefined): Follow => (days ? { ...f, keep_days: days } : f)

const Keep = ({ value, onValue }: { value: number | undefined; onValue: (days: number | undefined) => void }) => (
  <select value={value ?? 0} onChange={e => onValue(Number(e.currentTarget.value) || undefined)}>
    <option value={0}>for ever</option>{[...new Set([...KEEP, ...(value ? [value] : [])])].sort((a, b) => a - b).map(d => <option key={d} value={d}>for {d} days</option>)}</select>
)

/** Which file, and where it goes. The files of this computer are shown by the program, as no page can see them. */
function FollowForm(p: { db: string; own: Own[] | null; databases: string[]; onAllowed: () => void; onDone: () => void; onClose: () => void }) {
  const [path, setPath] = useState('')
  const [db, setDb] = useState(p.db)
  const [index, setIndex] = useState<string | null>(null)
  const [keep, setKeep] = useState<number | undefined>()
  const [start, setStart] = useState(true)
  const [seen, setSeen] = useState<Looked | null>(null)
  const [wrong, setWrong] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => dialog.current!.showModal(), [])
  useEffect(() => {
    const stop = new AbortController()
    const timer = setTimeout(() => api.look(path, stop.signal).then(l => { setSeen(l); setWrong('') }, e => { if (!stop.signal.aborted) { setWrong((e as Error).message); setSeen(null) } }), path ? 200 : 0)
    return () => { clearTimeout(timer); stop.abort() }
  }, [path])
  const to = index ?? (path ? indexFor(path) : '')
  const mine = p.own?.find(d => d.name === db)
  const allowed = !!mine?.manage
  const files = seen?.path ? seen.files ?? 0 : 0
  const send = async (e: Event) => {
    e.preventDefault()
    setBusy(true)
    setError('')
    try {
      const f = kept({ on: true, db, path: path.trim(), index: to.trim(), from_start: start }, keep)
      if (!allowed && mine) {
        // (first whether it can be followed at all: else changes would be allowed for nothing)
        await api.putFollow({ ...f, on: false })
        await api.putDatabase({ ...mine, old: mine.name, manage: true })
        p.onAllowed()
      }
      await api.putFollow(f)
      p.onDone()
    } catch (e) { setError((e as Error).message); setBusy(false) }
  }
  return (
    <dialog ref={dialog} class="wide-form" onClose={p.onClose} {...beside}>
      <form class="panel-form follow" onSubmit={send}>
        <h1>Follow a log file</h1>
        <label>File or folder <input type="text" required autofocus spellcheck={false} autocapitalize="off" autocomplete="off" placeholder="/var/log/shop.log, or /var/log/*.log" value={path} onInput={e => setPath(e.currentTarget.value)} /></label>
        {wrong && <p class="soft small" role="status">{wrong}</p>}
        {seen?.usual && <ul class="files">{seen.usual.map(f => <li key={f}><button type="button" onClick={() => setPath(f)}><span class="name">{f}</span><span class="soft">folder</span></button></li>)}</ul>}
        {seen?.entries && <ul class="files">
          {seen.up && <li><button type="button" onClick={() => setPath(seen.up!)}><span class="name">↑ {lastPart(seen.up) || seen.up}</span><span class="soft">back</span></button></li>}
          {seen.entries.map(f => <li key={f.name}><button type="button" onClick={() => setPath(join(seen.path!, f.name))}><span class="name">{f.name}</span><span class="soft">{bytes(f.size)}, {on(f.changed)}</span></button></li>)}
          {seen.folders!.map(f => <li key={`${f}/`}><button type="button" onClick={() => setPath(join(seen.path!, f))}><span class="name">{f}</span><span class="soft">folder</span></button></li>)}
          {!!seen.more && <li class="soft small">and {number.format(seen.more)} more: write the path</li>}</ul>}
        {seen?.path && !seen.entries && <p class="small"><button type="button" class="link" onClick={() => setPath(seen.path!.slice(0, -lastPart(seen.path!).length) || '')}>Choose another file</button></p>}
        {seen?.path && <Preview seen={seen} />}
        {path && <>
          <div class="row two">
            {p.databases.length > 1 && <label>Into the database <select value={db} onChange={e => setDb(e.currentTarget.value)}>{p.databases.map(d => <option key={d}>{d}</option>)}</select></label>}
            <label>{p.databases.length > 1 ? 'and the index' : 'Into the index'} <input type="text" required spellcheck={false} autocapitalize="off" autocomplete="off" value={to} onInput={e => setIndex(e.currentTarget.value)} /></label>
            <label>Keep documents <Keep value={keep} onValue={setKeep} /></label>
          </div>
          <label class="check"><input type="checkbox" checked={start} onChange={e => setStart(e.currentTarget.checked)} />Also what is in the file already</label>
          {!allowed && <p class="soft small">So far Ryvista only reads {db}. To write the lines into it, this also allows changes there. You can switch them off under "Databases".</p>}
          <p class="soft small">The file itself is only read. When it gets another name or begins anew, Ryvista goes on with it, and no line is there twice.</p></>}
        {error && <p class="error" role="alert">{error}</p>}
        <div class="row"><button class="primary" disabled={busy || !path || !!wrong}>{files > 1 ? `Follow these ${number.format(files)} files` : seen?.entries ? 'Follow this folder' : path ? 'Follow this file' : 'Choose a file'}</button><button type="button" class="link" onClick={() => dialog.current!.close()}>Cancel</button></div>
      </form>
    </dialog>
  )
}

/** What the first lines would be. */
function Preview({ seen }: { seen: Looked }) {
  const docs = seen.docs ?? []
  const rows = (d: Record<string, unknown>) => Object.entries(d).sort(([a], [b]) => Number(b === '@timestamp') - Number(a === '@timestamp') || Number(a === 'message') - Number(b === 'message')).slice(0, 12)
  if (!seen.files) return seen.entries ? null : <p class="soft small">There is no such file yet. It is read as soon as it is there.</p>
  return (
    <div class="preview small">
      <p class="soft">{seen.entries ? `${count(seen.files, 'file')} here, and each that comes` : count(seen.files, 'file')}, {bytes(seen.bytes ?? 0)}{seen.note && `. ${seen.note}`}{docs.length > 0 && '. The first lines become:'}</p>
      {docs.map((d, i) => <dl key={i}>{rows(d).map(([k, v]) => <div key={k}><dt>{k}</dt><dd>{(typeof v === 'string' ? v : write(v)).slice(0, 300)}</dd></div>)}</dl>)}
    </div>
  )
}

/** The list, asked for again and again while the page is open. */
export function useFollows(shown: boolean, often: boolean): [FollowList | null, () => void] {
  const [list, setList] = useState<FollowList | null>(null)
  const ask = useCallback(() => { api.follows().then(setList, e => e instanceof Refused && e.status === 0 && setList(null)) }, [])
  useEffect(() => {
    if (!shown) return
    ask()
    const timer = setInterval(() => document.visibilityState === 'visible' && ask(), often ? 1500 : 15_000)
    return () => clearInterval(timer)
  }, [shown, often])
  return [list, ask]
}
