import { useEffect, useRef, useState } from 'preact/hooks'
import { api, Refused } from './api.ts'
import { copy } from './copy.ts'
import { saveFile } from './files.ts'
import { parse, write } from './json.ts'
import { bytes } from './overview.tsx'
import { requestAt } from './requests.ts'

const KEY = 'ryvista.console'
const EXAMPLE = `# Put the cursor in a request and press Ctrl+Enter (on a Mac ⌘+Enter).
# Only requests that read are possible.

GET _cat/indices

GET logs-*/_search
{
  "size": 3,
  "query": { "match_all": {} }
}
`

/** So much of an answer is drawn. A page with all 32 MB in it stands still. */
const DRAWN = 1 << 20
const beginning = (text: string) => (text.length <= DRAWN ? text : text.slice(0, text.lastIndexOf('\n', DRAWN) + 1 || DRAWN))

export function Console({ db, desktop, onSignIn }: { db: string; desktop: boolean; onSignIn: () => void }) {
  const [text, setText] = useState(() => { try { return localStorage.getItem(KEY) || EXAMPLE } catch { return EXAMPLE } })
  const [out, setOut] = useState<{ head: string; text: string; bad: boolean } | null>(null)
  const [busy, setBusy] = useState(false)
  const [note, setNote] = useState('')
  const area = useRef<HTMLTextAreaElement>(null)
  const running = useRef<AbortController | null>(null)
  useEffect(() => () => running.current?.abort(), [])
  const keep = (t: string) => { setText(t); try { localStorage.setItem(KEY, t) } catch { /* private window */ } }

  const send = async () => {
    const el = area.current!
    const r = requestAt(el.value, el.value.slice(0, el.selectionStart).split('\n').length - 1)
    if (typeof r === 'string') { setOut({ head: '', text: r, bad: true }); return }
    running.current?.abort()
    const stop = (running.current = new AbortController())
    setBusy(true)
    setNote('')
    const start = performance.now()
    const head = `${r.method} ${r.path}`
    try {
      const a = await api.console(db, r.method, r.path, r.body, stop.signal)
      let text = a.text
      try { text = write(parse(text), 2) } catch { /* a table of _cat */ }
      setOut({ head: `${head} · ${a.status} · ${Math.round(performance.now() - start)} ms`, text, bad: a.status >= 400 })
    } catch (e) {
      if (stop.signal.aborted) return
      if (e instanceof Refused && e.status === 401) onSignIn()
      setOut({ head, text: (e as Error).message, bad: true })
    }
    setBusy(false)
  }

  const save = async () => {
    try { setNote(`Saved${await saveFile(desktop, `answer.${/^\s*[[{]/.test(out!.text) ? 'json' : 'txt'}`, new Blob([out!.text]))}`) } catch (e) { setNote((e as Error).message) }
  }
  const shown = beginning(out?.text ?? '')
  const rest = (out?.text.length ?? 0) - shown.length
  return (
    <main class="console">
      <section>
        <div class="row"><button class="primary" onClick={send}>{busy ? 'Waiting…' : 'Send'}</button>{busy && <button class="second" onClick={() => { running.current?.abort(); setBusy(false) }}>Stop</button>}<span class="soft small">the request the cursor is in, Ctrl+Enter</span></div>
        <textarea ref={area} spellcheck={false} autocapitalize="off" aria-label="Requests" value={text} onInput={e => keep(e.currentTarget.value)}
          onKeyDown={e => { if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); void send() } }} />
      </section>
      <section aria-live="polite">
        <div class="row"><span class={`name ${out?.bad ? 'error' : 'soft'}`}>{out?.head ?? 'The answer will be here'}</span><span class="space" />{note && <span class="soft small said" role="status" title={note}>{note}</span>}{out && <><button class="quiet" onClick={async () => setNote(await copy(out.text))}>Copy</button><button class="quiet" onClick={save}>Save</button></>}</div>
        <pre tabindex={0} class={out?.bad && !out.head.includes('·') ? 'error' : ''}>{shown}{rest > 0 && <b>{`… and ${bytes(rest)} more. Copy or save the answer to see all of it.`}</b>}</pre>
      </section>
    </main>
  )
}
