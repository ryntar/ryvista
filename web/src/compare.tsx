import { useEffect, useRef, useState } from 'preact/hooks'
import { flatten, show, wholeOf } from './fields.ts'
import { nameOf, timeOf, type Hit } from './live.ts'
import { moment } from './time.ts'

/** Documents beside each other, field by field. */
export function Compare(p: { hits: Hit[]; time: boolean; onRemove: (h: Hit) => void; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [all, setAll] = useState(false)
  useEffect(() => dialog.current!.showModal(), [])
  const docs = p.hits.map(h => new Map([...flatten(wholeOf(h))].map(([k, v]) => [k, v.map(show).join(', ')])))
  const names = [...new Set(docs.flatMap(d => [...d.keys()]))].sort()
  const differs = (name: string) => docs.some(d => d.get(name) !== docs[0]!.get(name))
  const shown = all ? names : names.filter(differs)
  return (
    <dialog ref={dialog} class="wide" onClose={p.onClose} onClick={e => { if (e.target === dialog.current) dialog.current!.close() }}>
      <div class="compare">
        <div class="row"><h1>{p.hits.length} documents</h1><span class="space" />
          <label class="row small"><input type="checkbox" checked={all} onChange={e => setAll(e.currentTarget.checked)} />Also the {names.length - names.filter(differs).length} fields that are the same</label>
          <button class="second" onClick={() => dialog.current!.close()}>Close</button></div>
        <div class="scroll"><table class="list">
          <thead><tr><th>Field</th>{p.hits.map(h => <th key={nameOf(h)} title={nameOf(h)}>{p.time ? moment(timeOf(h)) : h._id}{p.hits.length > 2 && <button class="quiet x" aria-label="Leave this document out" onClick={() => p.onRemove(h)}>×</button>}</th>)}</tr></thead>
          <tbody>{shown.map(name => (
            <tr key={name} class={differs(name) ? 'differs' : ''}><th scope="row">{name}</th>{docs.map((d, i) => <td key={i}>{d.has(name) ? d.get(name) || '(empty)' : <span class="soft">none</span>}</td>)}</tr>))}
          </tbody>
        </table></div>
        {!shown.length && <p class="soft">All fields are the same.</p>}
      </div>
    </dialog>
  )
}
