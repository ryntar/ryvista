import { useEffect, useMemo, useRef, useState } from 'preact/hooks'
import { beside } from './dialog.ts'
import type { Field } from './fields.ts'
import { Known, useFields } from './known.ts'
import { BEFORE, isPlace, KINDS, measurable, missing, MORE, nameOf, OPS, overTime, stacks, tidy, type Measure, type Op, type Panel } from './panels.ts'
import { IndexList, Popover } from './pickers.tsx'

type Props = {
  /** `timeless`: a person chose to look at all documents, without a time. */
  panel: Panel; isNew: boolean; fields: Field[]; time: boolean; timeless: boolean; db: string; index: string; known: Known
  onDone: (p: Panel) => void; onRemove: () => void; onClose: () => void
}

export function PanelForm(p: Props) {
  const [panel, setPanel] = useState(p.panel)
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => dialog.current!.showModal(), [])
  const index = panel.index || p.index
  const { fields: list, error } = useFields(p.known, index, p.fields, p.index)
  const fields = list ?? []
  const time = index === p.index ? p.time : !p.timeless && fields.some(f => f.type === 'date')
  const set = (x: Partial<Panel>) => setPanel(old => {
    const next = { ...old, ...x }
    if (x.kind === 'pie' && !stacks(next)) next.op = 'count'
    if ((x.op || x.kind) && !(next.op === 'formula' && old.op === 'formula') && !measurable(fields, next.op).some(f => f.name === next.field)) next.field = ''
    if (x.kind && (x.kind === 'map') !== (old.kind === 'map')) next.by = x.kind === 'map' ? (fields.find(isPlace)?.name ?? '') : ''
    if (x.kind) next.width = x.kind === 'number' ? 1 : next.width === 1 ? 2 : next.width
    return next
  })
  const values = useMemo(() => fields.filter(f => f.exact && f.type !== 'date'), [list])
  const wrong = error || (!list ? 'Loading the fields…' : missing(panel, time))
  const { kind } = panel
  const split = ['top', 'pie', 'heat', 'table', 'line'].includes(kind) || (kind === 'bars' && stacks(panel))
  const needed = split && !overTime(panel)
  const words = kind === 'text'
  return (
    <dialog ref={dialog} onClose={p.onClose} {...beside}>
      <form class="panel-form" onSubmit={e => { e.preventDefault(); if (!wrong) p.onDone(tidy(panel)) }}>
        <h1>{p.isNew ? 'Add a panel' : 'Edit the panel'}</h1>
        <label>Show as <select value={kind} onChange={e => set({ kind: e.currentTarget.value as Panel['kind'] })}>{KINDS.filter(([k]) => (time || kind === k || !(k === 'line' || k === 'bars')) && (k !== 'map' || kind === k || fields.some(isPlace))).map(([k, name]) => <option key={k} value={k}>{name}</option>)}</select></label>
        {words ? <label>Text <textarea rows={7} placeholder={'# A title\n**Bold**, *italic*, `code`, a list with - in front,\n[a link](https://example.com)'} value={panel.text} onInput={e => set({ text: e.currentTarget.value })} /></label> : <>
          <label>Measure <select value={panel.op} onChange={e => set({ op: e.currentTarget.value as Op })}>{OPS.filter(([o]) => kind !== 'pie' || o === 'count' || o === 'sum').map(([o, name]) => <option key={o} value={o}>{name}</option>)}</select></label>
          {panel.op === 'formula' ? <FormulaInput value={panel.field} onValue={field => set({ field })} /> : panel.op !== 'count' && <label>of the field <FieldSelect fields={measurable(fields, panel.op)} value={panel.field} none="Choose a field" onField={field => set({ field })} /></label>}
          {split && <label>{kind === 'heat' ? 'with a row for each value of' : needed ? 'for the values of' : 'for each value of'} <FieldSelect fields={values} value={panel.by} none={needed ? 'Choose a field' : 'nothing, one line for all'} onField={by => set({ by })} /></label>}
          {kind === 'map' && <label>at the places of <FieldSelect fields={fields.filter(isPlace)} value={panel.by} none="Choose a field" onField={by => set({ by })} /></label>}
          {kind === 'heat' && <label>and a column for each value of <FieldSelect fields={values.filter(f => f.name !== panel.by)} value={panel.and} none="the time" onField={and => set({ and })} /></label>}
          {kind === 'table' && <>
            <label>and, for each of them, of <FieldSelect fields={values.filter(f => f.name !== panel.by)} value={panel.and} none="no second field" onField={and => set({ and })} /></label>
            {panel.more.map((m, i) => <MoreRow key={i} measure={m} fields={fields} onMeasure={x => set({ more: x ? panel.more.map((y, j) => (j === i ? x : y)) : panel.more.filter((_, j) => j !== i) })} />)}
            {panel.more.length < MORE && <p><button type="button" class="link" onClick={() => set({ more: [...panel.more, { op: 'count', field: '' }] })}>One more number</button></p>}
          </>}
          {(kind === 'top' || kind === 'table') && <label>How many of them <select value={panel.rows} onChange={e => set({ rows: Number(e.currentTarget.value) as Panel['rows'] })}>{[5, 10, 25, 50].map(n => <option key={n} value={n}>{n}</option>)}</select></label>}
          {time && (kind === 'number' || (overTime(panel) && !(split && panel.by))) && <label>Compare with <select value={panel.before} onChange={e => set({ before: e.currentTarget.value as Panel['before'] })}>{BEFORE.map(([b, name]) => <option key={b} value={b}>{name}</option>)}</select></label>}
          <label>Only documents with <input type="text" spellcheck={false} placeholder="all, or for example level:error" value={panel.query} onInput={e => set({ query: e.currentTarget.value })} /></label>
          <div class="labelled"><span>of the index</span>
            <Popover title="Index of this panel" label={<span class="name">{panel.index || `${p.index}, as the dashboard`}</span>}>
              {close => <IndexList db={p.db} index={index} onIndex={i => { setPanel(old => ({ ...old, index: i === p.index ? '' : i })); close() }} />}
            </Popover>
          </div>
        </>}
        <label>Name <input type="text" placeholder={nameOf({ ...tidy(panel), title: '' }) || 'no name'} value={panel.title} onInput={e => set({ title: e.currentTarget.value })} /></label>
        <label>Width <select value={panel.width} onChange={e => set({ width: Number(e.currentTarget.value) as Panel['width'] })}><option value="1">A quarter</option><option value="2">Half</option><option value="4">All of it</option></select></label>
        <div class="row">
          <button class="primary" disabled={!!wrong}>{wrong || (p.isNew ? 'Add' : 'Done')}</button>
          <button type="button" class="link" onClick={() => dialog.current!.close()}>Cancel</button><span class="space" />
          {!p.isNew && <button type="button" class="link danger" onClick={p.onRemove}>Remove the panel</button>}
        </div>
      </form>
    </dialog>
  )
}

function MoreRow({ measure, fields, onMeasure }: { measure: Measure; fields: Field[]; onMeasure: (m: Measure | null) => void }) {
  return (
    <div class="row more">
      <select aria-label="Measure" value={measure.op} onChange={e => {
        const op = e.currentTarget.value as Op
        onMeasure({ op, field: measurable(fields, op).some(f => f.name === measure.field) ? measure.field : '' })
      }}>{OPS.map(([o, name]) => <option key={o} value={o}>{name}</option>)}</select>
      {measure.op === 'formula' ? <input type="text" aria-label="Formula" spellcheck={false} placeholder={FORMULA} value={measure.field} onInput={e => onMeasure({ ...measure, field: e.currentTarget.value })} /> : measure.op !== 'count' && <FieldSelect fields={measurable(fields, measure.op)} value={measure.field} none="Choose a field" onField={field => onMeasure({ ...measure, field })} />}
      <button type="button" class="quiet" aria-label="Remove this number" onClick={() => onMeasure(null)}>×</button>
    </div>
  )
}

const FORMULA = 'count(level: error) / count() * 100'
export const FormulaInput = ({ value, onValue }: { value: string; onValue: (v: string) => void }) => (
  <label>Formula <input type="text" spellcheck={false} autocapitalize="off" autocomplete="off" placeholder={FORMULA} value={value} onInput={e => onValue(e.currentTarget.value)} />
    <span class="soft small">count(level: error) / count() * 100 is the share of errors in percent. There are count, sum, avg, min, max, unique, median and percentile(took_ms, 95), each also only of some documents: sum(bytes, status: 200).</span></label>
)

export const FieldSelect = (p: { fields: Field[]; value: string; none: string; onField: (name: string) => void }) => (
  <select value={p.value} onChange={e => p.onField(e.currentTarget.value)}>
    <option value="">{p.none}</option>
    {p.value && !p.fields.some(f => f.name === p.value) && <option value={p.value}>{p.value}</option>}
    {p.fields.map(f => <option key={f.name} value={f.name}>{f.name}</option>)}
  </select>
)
