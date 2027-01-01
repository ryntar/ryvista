import { useEffect, useId, useRef, useState } from 'preact/hooks'
import { api, scope } from './api.ts'
import type { Field } from './fields.ts'
import { IndexList, Popover, TimePicker } from './pickers.tsx'
import { beginning, fieldsLike, quoted, wantedAt, type Wanted } from './suggest.ts'
import { words, type Filter, type View } from './view.ts'

export type Patch = Partial<View> | ((v: View) => Partial<View>)
export type Change = (p: Patch, replace?: boolean) => void

type Props = {
  view: View; change: Change; fields: Field[] | null; time: Field | null; busy: boolean
  /** The same search once more. */
  onAgain: () => void
  live?: { on: boolean; title: string; toggle: () => void }
  /** Filters that are shown elsewhere. */
  hidden?: (f: Filter) => boolean
}

/** What is looked at, for the search and for a dashboard: index, query, time and filters. */
export function AskBar(p: Props) {
  const { view, change } = p
  const [text, setText] = useState(view.query)
  useEffect(() => setText(view.query), [view.query])
  const shown = view.filters.filter(f => !p.hidden?.(f))
  const search = (query: string) => {
    if (query.trim() === view.query) p.onAgain()
    else change({ query: query.trim() })
  }
  return (
    <>
      <form class="ask" onSubmit={e => { e.preventDefault(); search(text) }}>
        <Popover title="Index" label={<span class="name">{view.index}</span>}>
          {close => <IndexList db={view.db} index={view.index} onIndex={index => { change({ index, filters: [], columns: [], sort: '', timeField: '', computed: [] }); close() }} />}
        </Popover>
        <QueryInput {...p} text={text} onText={setText} onSearch={search} />
        {p.fields && <TimePicker range={view.range} fields={p.fields} field={p.time} onRange={range => change({ range })} onField={f => change({ timeField: f })} />}
        <button class="primary">{p.busy ? 'Searching…' : 'Search'}</button>
        {p.live && <button type="button" class={`live-button ${p.live.on ? 'on' : ''}`} aria-pressed={p.live.on} title={p.live.title} onClick={p.live.toggle}><span class="dot" />Live</button>}
      </form>
      {shown.length > 0 && <ul class="chips">{shown.map(f => (
        <li key={JSON.stringify(f)} class={f.op === 'is_not' || f.op === 'missing' || f.op === 'unlike' ? 'not' : ''}>
          <span>{words(f)[0]}<b>{f.field}</b>{words(f)[1]}</span>
          <button class="quiet" aria-label="Remove this filter" onClick={() => change(v => ({ filters: v.filters.filter(x => x !== f) }))}>×</button>
        </li>))}
        <li class="plain"><button class="link" onClick={() => change(v => ({ filters: v.filters.filter(x => !shown.includes(x)) }))}>Remove all</button></li></ul>}
    </>
  )
}

type Choice = { label: string; note: string; insert: string }

function QueryInput(p: Props & { text: string; onText: (t: string) => void; onSearch: (t: string) => void }) {
  const input = useRef<HTMLInputElement>(null)
  const [choices, setChoices] = useState<Choice[]>([])
  const [at, setAt] = useState(-1)
  const wanted = useRef<Wanted | null>(null)
  const asking = useRef<{ timer: number; stop: AbortController } | null>(null)
  const id = useId()

  const leave = () => {
    if (asking.current) { clearTimeout(asking.current.timer); asking.current.stop.abort(); asking.current = null }
    setChoices([])
    setAt(-1)
  }
  useEffect(() => leave, [])

  const look = () => {
    leave()
    const el = input.current!
    const w = (wanted.current = p.fields && el.selectionStart === el.selectionEnd ? wantedAt(el.value, el.selectionStart ?? 0, p.fields) : null)
    if (!w) return
    if (w.kind === 'field') {
      setChoices(fieldsLike(p.fields!, w.text).map(f => ({ label: f.name, note: f.type, insert: `${f.name}:` })))
      return
    }
    const stop = new AbortController()
    const { field, text } = w
    const timer = setTimeout(async () => {
      // the most frequent values of what is looked at now, without the query that is being written
      const starts = text && /^(keyword|constant_keyword|wildcard|text|match_only_text)$/.test(field.type) ? beginning(field.exact!, text) : ''
      const top = await api.values(p.view.db, scope({ ...p.view, query: starts }, p.time, Date.now()), field.exact!, stop.signal).catch(() => null)
      if (stop.signal.aborted || !top) return
      const all = (top.aggregations?.values?.buckets ?? []).map(b => [String(b.key_as_string ?? b.key), b.doc_count] as const)
      setChoices(all.filter(([v]) => v.toLowerCase().startsWith(text.toLowerCase())).map(([v, n]) => ({ label: v || '(empty)', note: n.toLocaleString('en'), insert: quoted(v) })))
    }, 150) as unknown as number
    asking.current = { timer, stop }
  }

  const take = (c: Choice) => {
    const el = input.current!
    const w = wanted.current!
    const end = el.selectionStart ?? el.value.length
    const after = el.value.slice(end)
    const gap = w.kind === 'value' && !/^[\s)]/.test(after) ? ' ' : ''
    const before = el.value.slice(0, w.from) + c.insert + gap
    // (a quote the writer had opened is in `insert` already, its end is not needed twice)
    el.value = before + (c.insert.endsWith('"') ? after.replace(/^"/, '') : after)
    p.onText(el.value)
    el.setSelectionRange(before.length, before.length)
    el.focus()
    look()
  }

  const key = (e: KeyboardEvent) => {
    if (!choices.length) return
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault()
      const n = choices.length + 1
      setAt(((at + 1 + (e.key === 'ArrowDown' ? 1 : n - 1)) % n) - 1)
    } else if (e.key === 'Escape') { e.preventDefault(); leave() }
    else if (e.key === 'Tab' && !e.shiftKey && at >= 0 || e.key === 'Enter' && at >= 0) { e.preventDefault(); take(choices[at]!) }
  }

  return (
    <div class="query">
      <input
        ref={input} type="text" inputMode="search" enterKeyHint="search" spellcheck={false} autocomplete="off" autocapitalize="off" role="combobox" aria-label="Search" aria-autocomplete="list"
        aria-expanded={choices.length > 0} aria-controls={id} aria-activedescendant={at >= 0 ? `${id}-${at}` : undefined}
        placeholder="Search: timeout, level: error and status >= 500, &quot;card expired&quot;" value={p.text}
        onInput={e => { p.onText(e.currentTarget.value); look() }} onKeyDown={key} onBlur={leave} onClick={look}
      />
      {choices.length > 0 && <ul class="choices" id={id} role="listbox">{choices.map((c, i) => (
        // (pressing must not take the focus, or the list is gone before the click)
        <li key={c.label} id={`${id}-${i}`} role="option" aria-selected={i === at} onPointerDown={e => e.preventDefault()} onClick={() => take(c)}><span class="name">{c.label}</span><span class="soft">{c.note}</span></li>
      ))}</ul>}
    </div>
  )
}
