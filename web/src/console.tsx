import { useEffect, useRef, useState } from 'preact/hooks'
import { api, Refused } from './api.ts'
import { parse, write } from './json.ts'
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

export function Console({ db, onSignIn }: { db: string; onSignIn: () => void }) {
  const [text, setText] = useState(() => { try { return localStorage.getItem(KEY) || EXAMPLE } catch { return EXAMPLE } })
  const [out, setOut] = useState<{ head: string; text: string; bad: boolean } | null>(null)
  const [busy, setBusy] = useState(false)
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

  return (
    <main class="console">
      <section>
        <div class="row"><button class="primary" onClick={send}>{busy ? 'Waiting…' : 'Send'}</button><span class="soft small">the request the cursor is in, Ctrl+Enter</span></div>
        <textarea ref={area} spellcheck={false} autocapitalize="off" aria-label="Requests" value={text} onInput={e => keep(e.currentTarget.value)}
          onKeyDown={e => { if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); void send() } }} />
      </section>
      <section aria-live="polite">
        <div class="row"><span class={`name ${out?.bad ? 'error' : 'soft'}`}>{out?.head ?? 'The answer will be here'}</span><span class="space" />{out && <button class="quiet" onClick={() => navigator.clipboard?.writeText(out.text).catch(() => {})}>Copy</button>}</div>
        <pre tabIndex={0} class={out?.bad && !out.head.includes('·') ? 'error' : ''}>{out?.text ?? ''}</pre>
      </section>
    </main>
  )
}
