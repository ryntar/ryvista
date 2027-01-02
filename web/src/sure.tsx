import { useEffect, useRef, useState } from 'preact/hooks'

/** What cannot be taken back is asked for once more, in the same place. */
export function Sure({ label, ask, yes, disabled, onYes }: { label: string; ask: string; yes: string; disabled?: boolean; onYes: () => void }) {
  const [open, setOpen] = useState(false)
  const keep = useRef<HTMLButtonElement>(null)
  const first = useRef<HTMLButtonElement>(null)
  const was = useRef(false)
  // (the button that had the focus is gone when it closes: without this a keyboard would begin at the top of the page again)
  useEffect(() => { if (open) keep.current!.focus(); else if (was.current) first.current?.focus(); was.current = open }, [open])
  if (!open) return <button ref={first} type="button" class="link danger" disabled={disabled} onClick={() => setOpen(true)}>{label}</button>
  return <span class="row sure" role="alert"><span>{ask}</span><button type="button" class="primary bad" disabled={disabled} onClick={() => { setOpen(false); onYes() }}>{yes}</button><button ref={keep} type="button" class="link" onClick={() => setOpen(false)}>Keep it</button></span>
}
