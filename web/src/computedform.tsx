import { useEffect, useRef, useState } from 'preact/hooks'
import { api, ZONE, type Scope } from './api.ts'
import { used, type Computed } from './computed.ts'
import { show, type Field } from './fields.ts'

const EXAMPLES: [string, string][] = [
  ['took_ms / 1000', 'reckoning with + - * / and round(x, 2), floor, ceil, abs, min, max'],
  ['if(status >= 500, "bad", "good")', 'one or the other, by = != > >= < <= or contains(message, "card")'],
  ['between(message, "user ", " ")', 'a part of a text; also before(text, "?"), after(text, "#"), left(text, 3)'],
  ['number(after(message, "took "))', 'a number out of a text'],
  ['join(service, "/", level)', 'put together; also lower, upper, trim, length'],
  ['hour(@timestamp)', 'of a time: year, month, day, weekday (1 is Monday), hour, minute'],
  ['seconds(started, ended)', 'the time between two'],
  ['default(user, "nobody")', 'where a document does not have the field'],
]

type Props = { db: string; scope: () => Scope; fields: Field[]; old?: Computed; taken: string[]; onDone: (c: Computed) => void; onRemove: () => void; onClose: () => void }

/** A new field, made of the ones there are. What comes out is shown while it is written. */
export function ComputedForm(p: Props) {
  const [name, setName] = useState(p.old?.name ?? '')
  const [formula, setFormula] = useState(p.old?.formula ?? '')
  const [out, setOut] = useState<{ of: string; type: string; values: unknown[] } | null>(null)
  const [error, setError] = useState('')
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => dialog.current!.showModal(), [])
  const made = (): Computed => ({ name: name.trim(), formula: formula.trim(), from: used(formula, p.fields), zone: p.old?.zone ?? ZONE, type: out?.type ?? 'keyword' })
  useEffect(() => {
    setError('')
    if (!formula.trim()) { setOut(null); return }
    const stop = new AbortController()
    const timer = setTimeout(() => {
      // (the name does not matter yet)
      api.computed(p.db, p.scope(), { ...made(), name: 'x' }, stop.signal).then(r => setOut({ ...r, of: formula }), e => { if (!stop.signal.aborted) { setOut(null); setError((e as Error).message) } })
    }, 300)
    return () => { clearTimeout(timer); stop.abort() }
  }, [formula])
  const wrong = !name.trim() ? 'Give it a name' : !/^\p{L}[\p{L}\p{N}_]*$/u.test(name.trim()) ? 'The name has letters, digits and _ only' : p.taken.includes(name.trim()) ? 'There is a field of this name' : ''
  const values = [...new Set(out?.values.map(show))].slice(0, 5)
  return (
    <dialog ref={dialog} onClose={p.onClose} onClick={e => { if (e.target === dialog.current) dialog.current!.close() }}>
      <form class="panel-form" onSubmit={e => { e.preventDefault(); if (!wrong && out?.of === formula) p.onDone(made()) }}>
        <h1>{p.old ? p.old.name : 'A new field'}</h1>
        <p class="soft small">It is worked out from the other fields when it is looked at. Nothing in the database changes.</p>
        <label>Formula <textarea rows={2} spellcheck={false} autocapitalize="off" required placeholder="took_ms / 1000" value={formula} onInput={e => setFormula(e.currentTarget.value)} /></label>
        {error ? <p class="error" role="alert">{error}</p> : out && <p class="small" role="status">{values.length ? <><span class="soft">In the newest documents: </span>{values.map((v, i) => <><code key={v}>{v || '(empty)'}</code>{i < values.length - 1 && ' '}</>)}</> : <span class="warn-text">None of the newest documents gets a value from this.</span>}</p>}
        <label>Name <input type="text" required maxLength={100} spellcheck={false} autocapitalize="off" autocomplete="off" placeholder="seconds" value={name} onInput={e => setName(e.currentTarget.value)} /></label>
        <details class="small"><summary>What a formula can do</summary><dl class="examples">{EXAMPLES.map(([f, what]) => <><dt><code>{f}</code></dt><dd class="soft">{what}</dd></>)}</dl></details>
        <div class="row"><button class="primary" disabled={!!wrong || out?.of !== formula}>{formula.trim() && wrong ? wrong : p.old ? 'Save' : 'Add the field'}</button><button type="button" class="link" onClick={() => dialog.current!.close()}>Cancel</button><span class="space" />
          {p.old && <button type="button" class="link danger" onClick={p.onRemove}>Remove the field</button>}</div>
      </form>
    </dialog>
  )
}
