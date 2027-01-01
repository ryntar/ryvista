import { useEffect, useRef, useState } from 'preact/hooks'
import { beside } from './dialog.ts'

type Value = string | boolean
export type Blank = { key: string; label: string; value?: Value; placeholder?: string; optional?: boolean } & (
  | { kind?: 'text' | 'password' | 'number' | 'check' } | { kind: 'select'; options: [string, string][] })
/** Something a person is asked before a change. */
export type Question = {
  title: string
  text?: string
  blanks?: Blank[]
  /** Without one it only says something. */
  button?: string
  /** What cannot be undone is done only after its name was typed. */
  sure?: string
  run: (v: { text: (key: string) => string; number: (key: string) => number | null; on: (key: string) => boolean }) => Promise<unknown>
}

export function Ask({ q, onDone, onClose }: { q: Question; onDone: () => void; onClose: () => void }) {
  const [given, setGiven] = useState<Record<string, Value>>(() => Object.fromEntries((q.blanks ?? []).map(b => [b.key, b.value ?? (b.kind === 'select' ? (b.options[0]?.[0] ?? '') : b.kind === 'check' ? false : '')])))
  const [name, setName] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => dialog.current!.showModal(), [])
  const set = (key: string, v: Value) => setGiven(now => ({ ...now, [key]: v }))
  const text = (key: string) => String(given[key] ?? '').trim()
  const send = async (e: Event) => {
    e.preventDefault()
    setBusy(true)
    setError('')
    try {
      // (a password may begin or end with a space)
      await q.run({ text: key => (q.blanks?.find(b => b.key === key)?.kind === 'password' ? String(given[key]) : text(key)), number: key => (text(key) === '' ? null : Number(text(key))), on: key => given[key] === true })
      onDone()
    } catch (e) { setError((e as Error).message); setBusy(false) }
  }
  return (
    <dialog ref={dialog} onClose={onClose} {...beside}>
      <form class="panel-form" onSubmit={send}>
        <h1>{q.title}</h1>
        {q.text && <p class="soft">{q.text}</p>}
        {q.blanks?.map(b => b.kind === 'check'
          ? <label key={b.key} class="check"><input type="checkbox" checked={given[b.key] === true} onChange={e => set(b.key, e.currentTarget.checked)} />{b.label}</label>
          : <label key={b.key}>{b.label} {b.kind === 'select'
            ? <select value={String(given[b.key])} onChange={e => set(b.key, e.currentTarget.value)}>{b.options.map(([v, name]) => <option key={v} value={v}>{name}</option>)}</select>
            : <input {...{ type: b.kind ?? 'text', ...(b.kind === 'number' && { min: 0, step: 1 }) } as { type: 'text' }} required={!b.optional} spellcheck={false} autocapitalize="off" autocomplete={b.kind === 'password' ? 'new-password' : 'off'}
                placeholder={b.placeholder ?? ''} value={String(given[b.key])} onInput={e => set(b.key, e.currentTarget.value)} />}</label>)}
        {q.sure && <label><span>Type <b>{q.sure}</b> to go on</span><input type="text" spellcheck={false} autocapitalize="off" autocomplete="off" value={name} onInput={e => setName(e.currentTarget.value)} /></label>}
        {error && <p class="error" role="alert">{error}</p>}
        <div class="row">{q.button && <button class={q.sure ? 'primary bad' : 'primary'} disabled={busy || (!!q.sure && name !== q.sure)}>{q.button}</button>}<button type="button" class="link" onClick={() => dialog.current!.close()}>{q.button ? 'Cancel' : 'Close'}</button></div>
      </form>
    </dialog>
  )
}
