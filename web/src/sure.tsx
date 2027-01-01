import { useEffect, useRef, useState } from 'preact/hooks'

/** What cannot be taken back is asked for once more, in the same place. */
export function Sure({ label, ask, yes, disabled, onYes }: { label: string; ask: string; yes: string; disabled?: boolean; onYes: () => void }) {
  const [open, setOpen] = useState(false)
  const keep = useRef<HTMLButtonElement>(null)
  useEffect(() => { if (open) keep.current!.focus() }, [open])
  if (!open) return <button type="button" class="link danger" disabled={disabled} onClick={() => setOpen(true)}>{label}</button>
  return <span class="row sure" role="alert"><span>{ask}</span><button type="button" class="primary bad" disabled={disabled} onClick={() => { setOpen(false); onYes() }}>{yes}</button><button ref={keep} type="button" class="link" onClick={() => setOpen(false)}>Keep it</button></span>
}
