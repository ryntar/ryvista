import { useState } from 'preact/hooks'
import { Popover } from './pickers.tsx'
import { forget, save, saved, type Saved } from './saved.ts'

export function SavedMenu({ links, desktop, onImport }: { links: Saved[]; desktop: boolean; onImport: () => void }) {
  return <Popover title="Saved searches and dashboards" plain label="Saved">{close => <><List links={links} onPick={close} withForm desktop={desktop} /><p class="small"><button class="link" onClick={() => { close(); onImport() }}>Bring dashboards from Kibana</button></p></>}</Popover>
}

/** The views of the config file, and those of this browser. */
export function List({ links, onPick, withForm, desktop }: { links: Saved[]; onPick?: () => void; withForm?: boolean; desktop?: boolean }) {
  const [own, setOwn] = useState(saved)
  const [name, setName] = useState('')
  const [note, setNote] = useState('')
  const keep = (e: Event) => {
    e.preventDefault()
    if (!name.trim()) return
    if (save({ name: name.trim(), view: location.hash })) { setOwn(saved()); setName(''); setNote(desktop ? 'Saved' : 'Saved in this browser') } else setNote('This browser does not let pages keep anything')
  }
  // (the address of the desktop window is good for nobody else, its second part is)
  const copy = () => navigator.clipboard?.writeText(desktop ? location.hash : location.href).then(() => setNote('The link is copied'), () => setNote('Copy the address of the page'))
  const open = (text: string) => {
    const at = text.indexOf('#')
    if (at < 0) return
    location.hash = text.slice(at).trim()
    onPick?.()
  }
  const link = (s: Saved) => <a href={s.view} onClick={onPick}><span class="name">{s.name}</span><span class="soft">{new URLSearchParams(s.view.slice(1)).get('page') ?? 'search'}</span></a>
  return (
    <div class="saved">
      {withForm && <form class="row" onSubmit={keep}><input type="text" placeholder="Name for what you see now" aria-label="Name" value={name} onInput={e => setName(e.currentTarget.value)} /><button class="primary" disabled={!name.trim()}>Save</button></form>}
      {links.length > 0 && <><h3>For everyone here</h3><ul>{links.map(s => <li key={s.name}>{link(s)}</li>)}</ul></>}
      {own.length > 0 && <><h3>{desktop ? 'Yours' : 'In this browser'}</h3><ul>{own.map(s => <li key={s.name}>{link(s)}<button class="quiet" aria-label={`Forget ${s.name}`} title="Forget" onClick={() => { forget(s.name); setOwn(saved()) }}>×</button></li>)}</ul></>}
      {withForm && desktop && <input type="text" placeholder="Open a link: paste it here" aria-label="Open a link" onInput={e => open(e.currentTarget.value)} />}
      {withForm && <p class="soft small">{note ? <span role="status">{note}</span> : <button class="link" onClick={copy}>Copy a link to what you see now</button>}</p>}
    </div>
  )
}
