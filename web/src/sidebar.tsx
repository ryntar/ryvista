import { useEffect, useState } from 'preact/hooks'
import { api, type Scope, type Top } from './api.ts'
import type { Field } from './fields.ts'
import type { Filter } from './view.ts'

const GLYPHS: Record<string, string> = { text: 'T', match_only_text: 'T', keyword: 'K', constant_keyword: 'K', wildcard: 'K', date: 'D', boolean: 'B', ip: 'IP', mixed: '?', geo_point: 'G', geo_shape: 'G' }
const glyph = (type: string) => GLYPHS[type] ?? (/long|int|short|byte|float|double/.test(type) ? '#' : '·')
const number = new Intl.NumberFormat('en')

type Props = { db: string; fields: Field[]; columns: string[]; scope: () => Scope; stamp: unknown; onFilter: (f: Filter) => void; onColumn: (name: string) => void }

export function Sidebar(p: Props) {
  const [text, setText] = useState('')
  const [open, setOpen] = useState('')
  const found = p.fields.filter(f => f.name.toLowerCase().includes(text.trim().toLowerCase()))
  return (
    <nav class="sidebar" aria-label="Fields">
      <input type="search" placeholder={`Find one of ${p.fields.length} fields`} aria-label="Find a field" value={text} onInput={e => setText(e.currentTarget.value)} />
      <ul>
        {found.slice(0, 300).map(f => (
          <li key={f.name} class={open === f.name ? 'opened' : ''}>
            <div class="field">
              <button class="quiet label" aria-expanded={open === f.name} onClick={() => setOpen(open === f.name ? '' : f.name)}>
                <span class="glyph" title={f.type}>{glyph(f.type)}</span><span class="name">{f.name}</span>
              </button>
              <button class="quiet" aria-pressed={p.columns.includes(f.name)} title={p.columns.includes(f.name) ? 'Remove the column' : 'Show as a column'} aria-label={`Column ${f.name}`} onClick={() => p.onColumn(f.name)}>{p.columns.includes(f.name) ? '✓' : '+'}</button>
            </div>
            {open === f.name && <Values {...p} field={f} />}
          </li>
        ))}
      </ul>
      {found.length > 300 && <p class="soft">{number.format(found.length - 300)} more: type a part of the name</p>}
    </nav>
  )
}

/** The most frequent values of a field among the documents found. */
function Values(p: Props & { field: Field }) {
  const [top, setTop] = useState<Top | null>(null)
  const [error, setError] = useState('')
  const { exact, name } = p.field
  useEffect(() => {
    if (!exact) return
    const stop = new AbortController()
    setError('')
    api.values(p.db, p.scope(), exact, stop.signal).then(setTop, e => stop.signal.aborted || setError(e.message))
    return () => stop.abort()
  }, [p.db, exact, p.stamp])

  const exists = (
    <p class="row small">
      <button class="link" onClick={() => p.onFilter({ op: 'exists', field: name })}>With this field</button>
      <button class="link" onClick={() => p.onFilter({ op: 'missing', field: name })}>Without it</button>
    </p>
  )
  if (!exact) return <div class="values"><p class="soft small">{p.field.type === 'mixed' ? 'This field has different types in these indices.' : 'The database cannot count the values of this field.'}</p>{exists}</div>
  if (error) return <div class="values"><p class="error small">{error}</p></div>
  if (!top) return <div class="values"><p class="soft small">Counting…</p></div>
  const all = top.hits?.total?.value ?? 0
  const has = top.aggregations?.with?.doc_count ?? 0
  return (
    <div class="values">
      <ol>
        {(top.aggregations?.values?.buckets ?? []).map(b => {
          const share = has ? b.doc_count / has : 0
          // (a boolean comes as 1 with "true" beside it)
          const value = p.field.type === 'boolean' ? b.key_as_string === 'true' : b.key
          const text = String(b.key_as_string ?? b.key)
          return (
            <li key={text} title={`${text}: ${number.format(b.doc_count)}`}>
              <div class="value"><span class="name">{text || '(empty)'}</span><span class="share">{share >= 0.01 ? `${Math.round(share * 100)}%` : '<1%'}</span>
                <button class="quiet" title="Only this value" aria-label={`Only ${name} ${text}`} onClick={() => p.onFilter({ op: 'is', field: exact, value })}>+</button>
                <button class="quiet" title="Without this value" aria-label={`Without ${name} ${text}`} onClick={() => p.onFilter({ op: 'is_not', field: exact, value })}>−</button>
              </div>
              <div class="track"><div style={{ width: `${Math.max(1, share * 100)}%` }} /></div>
            </li>
          )
        })}
      </ol>
      <p class="soft small">{has === all ? `In all ${number.format(all)} documents` : `In ${number.format(has)} of ${number.format(all)} documents`}</p>
      {exists}
    </div>
  )
}
