import { useEffect, useRef, useState } from 'preact/hooks'
import { api, type Scope, type Sort } from './api.ts'
import { head, row } from './csv.ts'
import type { Field } from './fields.ts'
import { write } from './json.ts'
import { Popover } from './pickers.tsx'

const PAGE = 500
/** The most documents of one file: they all have to fit into the memory of the browser. */
const MOST = 100_000

type Props = { db: string; scope: () => Scope; time: Field | null; columns: string[]; fields: Field[]; sort: Sort | undefined; oldestFirst: boolean; index: string; desktop: boolean }

function download(name: string, data: Blob): string {
  const a = document.createElement('a')
  a.href = URL.createObjectURL(data)
  a.download = name
  a.click()
  setTimeout(() => URL.revokeObjectURL(a.href), 60_000)
  return ''
}

/** Saves what was found as a file. */
export function Export(p: Props) {
  const [state, setState] = useState<{ done: number } | { text: string } | null>(null)
  const running = useRef<AbortController | null>(null)
  useEffect(() => () => running.current?.abort(), [])

  const run = async (kind: 'csv' | 'json') => {
    const stop = (running.current = new AbortController())
    const time = p.time?.name ?? ''
    const columns = (p.columns.length ? p.columns : p.fields.map(f => f.name)).filter(c => c !== time)
    // (the mark at the start tells Excel that the letters are UTF-8)
    const parts: string[] = kind === 'csv' ? [`\uFEFF${head(time, columns)}\r\n`] : []
    const scope = p.scope()
    let cursor: { pit: string; after: unknown[] } | undefined
    let done = 0
    setState({ done })
    try {
      for (;;) {
        const r = await api.search(p.db, { scope, size: PAGE, oldest_first: p.oldestFirst, ...(p.sort && { sort: p.sort }), ...(cursor && { cursor }) }, stop.signal)
        const hits = r.hits?.hits ?? []
        cursor = { pit: r.pit_id ?? cursor?.pit ?? '', after: hits.at(-1)?.sort ?? [] }
        if (r.timed_out || r._shards?.failed) throw new Error('The database gave only a part of the documents. Choose a shorter time.')
        parts.push(hits.map(h => (kind === 'csv' ? `${row(h, time, columns)}\r\n` : `${write({ _index: h._index, _id: h._id, _source: h._source })}\n`)).join(''))
        done += hits.length
        setState({ done })
        if (hits.length < PAGE || done >= MOST) break
      }
      const data = new Blob(parts, { type: kind === 'csv' ? 'text/csv' : 'application/x-ndjson' })
      const name = `${p.index.replace(/[^\w.-]+/g, '_').replace(/^[.]+|[-_.]+$/g, '') || 'documents'}.${kind === 'csv' ? 'csv' : 'ndjson'}`
      const place = p.desktop ? ` in ${await api.file(name, data)}` : download(name, data)
      setState({ text: `Saved ${done >= MOST ? `the first ${MOST.toLocaleString('en')} documents, the most one file may have,` : `${done.toLocaleString('en')} documents`}${place}` })
    } catch (e) {
      setState(stop.signal.aborted ? null : { text: (e as Error).message })
    }
    if (cursor?.pit) api.close(p.db, cursor.pit)
  }

  if (state && 'done' in state) return <span class="soft">{state.done.toLocaleString('en')} documents… <button class="link" onClick={() => running.current?.abort()}>Stop</button></span>
  return (
    <>
      {state && <span class="soft" role="status">{state.text}</span>}
      <Popover title="Save as a file" plain label="Save as a file">
        {close => (
          <div class="choose-file">
            <button onClick={() => { close(); void run('csv') }}><b>CSV</b><span class="soft">{p.columns.length ? `${p.time ? 'the time and ' : ''}the ${p.columns.length} columns of the table` : 'every field is a column'}, for a spreadsheet</span></button>
            <button onClick={() => { close(); void run('json') }}><b>JSON</b><span class="soft">whole documents, one on each line</span></button>
          </div>
        )}
      </Popover>
    </>
  )
}
