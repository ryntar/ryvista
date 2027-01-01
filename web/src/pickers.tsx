import type { ComponentChildren } from 'preact'
import { useEffect, useRef, useState } from 'preact/hooks'
import { api, Refused, type Indices } from './api.ts'
import type { Field } from './fields.ts'
import { bounds, PRESETS, rangeName, toInput, type Range } from './time.ts'

/** A button with a panel under it, which closes by itself. */
export function Popover(p: { label: ComponentChildren; title: string; plain?: boolean; children: (close: () => void) => ComponentChildren }) {
  const [open, setOpen] = useState(false)
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!open) return
    box.current!.querySelector<HTMLElement>('.panel input, .panel button')?.focus()
    const away = (e: Event) => { if (!box.current!.contains(e.target as Node)) setOpen(false) }
    const key = (e: KeyboardEvent) => { if (e.key === 'Escape') { setOpen(false); box.current!.querySelector<HTMLElement>('button')!.focus() } }
    addEventListener('pointerdown', away)
    addEventListener('keydown', key)
    return () => { removeEventListener('pointerdown', away); removeEventListener('keydown', key) }
  }, [open])
  return (
    <div class="popover" ref={box}>
      <button type="button" class={p.plain ? 'quiet' : 'field-button'} aria-expanded={open} title={p.title} onClick={() => setOpen(!open)}>{p.label}<span class="soft" aria-hidden="true">{p.plain ? ' ' : ''}▾</span></button>
      {open && <div class="panel">{p.children(() => setOpen(false))}</div>}
    </div>
  )
}

/** The indices of a database, to choose one from or to write a pattern. */
export function IndexList(p: { db: string; index: string; onIndex: (index: string) => void }) {
  const [list, setList] = useState<Indices | null>(null)
  const [error, setError] = useState('')
  const [text, setText] = useState('')
  useEffect(() => { api.indices(p.db).then(setList, e => setError((e as Refused).message)) }, [p.db])
  const typed = text.trim()
  const names = [
    ...(list?.data_streams ?? []).map(d => [d.name, 'data stream']),
    ...(list?.aliases ?? []).map(a => [a.name, 'alias']),
    ...(list?.indices ?? []).filter(i => !i.data_stream).map(i => [i.name, 'index']),
  ] as [string, string][]
  // a pattern in the field is tried out on the names there are
  const like = new RegExp(`^(${typed.split(',').map(t => (t.includes('*') ? t.trim().replace(/[.+?^${}()|[\]\\]/g, '\\$&').replaceAll('*', '.*') : `.*${t.trim().replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}.*`)).join('|')})$`, 'i')
  const found = names.filter(([n]) => like.test(n)).sort(([a], [b]) => Number(b === typed) - Number(a === typed))
  const custom = typed && !names.some(([n]) => n === typed)
  const pattern = typed.includes('*') || typed.includes(',')
  return (
    <form class="indices" onSubmit={e => { e.preventDefault(); const pick = custom && (pattern || !found.length) ? typed : found[0]?.[0]; if (pick) p.onIndex(pick) }}>
      <input type="search" placeholder="Find an index or write a pattern, logs-*" aria-label="Index or pattern" value={text} onInput={e => setText(e.currentTarget.value)} />
      {error && <p class="error">{error} You can still write the name of an index.</p>}
      {!list && !error && <p class="soft">Loading…</p>}
      <ul>
        {custom && (pattern || !found.length) && <li><button type="submit"><span class="name">{typed}</span><span class="soft">{pattern ? `pattern, ${found.length} here` : 'use this name'}</span></button></li>}
        {found.slice(0, 200).map(([name, kind]) => (
          <li key={kind + name}><button type="button" aria-current={name === p.index} onClick={() => p.onIndex(name)}><span class="name">{name}</span><span class="soft">{kind}</span></button></li>
        ))}
      </ul>
      {list && !names.length && <p class="soft">This database has no indices yet.</p>}
      {found.length > 200 && <p class="soft">{found.length - 200} more: type a part of the name</p>}
    </form>
  )
}

export function TimePicker(p: { range: Range; fields: Field[]; field: Field | null; onRange: (r: Range) => void; onField: (name: string) => void }) {
  const dates = p.fields.filter(f => f.type === 'date')
  return (
    <Popover title="Time" label={<span class="name">{p.field ? rangeName(p.range) : 'All documents'}</span>}>
      {close => (
        <div class="times">
          {p.field && <>
            <div class="presets">{PRESETS.map(([name, last]) => <button key={last} aria-pressed={'last' in p.range && p.range.last === last} onClick={() => { p.onRange({ last }); close() }}>{name}</button>)}</div>
            <Exact range={p.range} onRange={r => { p.onRange(r); close() }} />
          </>}
          <label>Time is in <select value={p.field?.name ?? '-'} onChange={e => p.onField(e.currentTarget.value)}>
            {dates.map(f => <option key={f.name} value={f.name}>{f.name}</option>)}
            <option value="-">no field, show all documents</option>
          </select></label>
        </div>
      )}
    </Popover>
  )
}

function Exact(p: { range: Range; onRange: (r: Range) => void }) {
  const now = bounds(p.range, Date.now())
  const [from, setFrom] = useState(toInput(now.from))
  const [to, setTo] = useState(toInput(now.to))
  const range = { from: Date.parse(from), to: Date.parse(to) }
  const good = range.from < range.to
  return (
    <form onSubmit={e => { e.preventDefault(); if (good) p.onRange(range) }}>
      <label>From <input type="datetime-local" step="1" value={from} onInput={e => setFrom(e.currentTarget.value)} /></label>
      <label>To <input type="datetime-local" step="1" value={to} onInput={e => setTo(e.currentTarget.value)} /></label>
      <button class="primary" disabled={!good}>{good ? 'Show this time' : 'The start must come first'}</button>
    </form>
  )
}

export function SignIn(p: { db: string; onDone: () => void }) {
  const [key, setKey] = useState(false)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const send = async (e: SubmitEvent) => {
    e.preventDefault()
    const form = new FormData(e.currentTarget as HTMLFormElement)
    const text = (name: string) => String(form.get(name) ?? '')
    setBusy(true)
    setError('')
    try {
      await api.login(key ? { db: p.db, api_key: text('api_key') } : { db: p.db, user: text('user'), password: text('password') })
      p.onDone()
    } catch (e) { setError((e as Refused).message) }
    setBusy(false)
  }
  return (
    <form class="sign-in card" onSubmit={send}>
      <h1>Sign in to {p.db}</h1>
      <p class="soft">Use your account of the database. You will see what it is allowed to see.</p>
      {key ? <label key="k">API key <input name="api_key" type="password" autocomplete="off" required /></label> : <>
        <label>Name <input name="user" autocomplete="username" required autofocus /></label>
        <label>Password <input name="password" type="password" autocomplete="current-password" required /></label>
      </>}
      {error && <p class="error" role="alert">{error}</p>}
      <button class="primary" disabled={busy}>{busy ? 'Signing in…' : 'Sign in'}</button>
      <button type="button" class="link" onClick={() => setKey(!key)}>{key ? 'Use a name and a password' : 'Use an API key'}</button>
    </form>
  )
}
