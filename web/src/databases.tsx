import type { ComponentChildren } from 'preact'
import { nameFor } from './dbname.ts'
import { useEffect, useRef, useState } from 'preact/hooks'
import { api, Refused, type Own } from './api.ts'
import { beside } from './dialog.ts'
import { Sure } from './sure.tsx'

type Done = (name: string) => void

/** The address, a name for it, and a certificate when it has its own. */
export function DatabaseForm({ old, own, onDone, onCancel }: { old?: Own; own: Own[]; onDone: Done; onCancel?: () => void }) {
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const [needed, setNeeded] = useState('')
  const remove = async (withAll: boolean) => {
    setBusy(true)
    setError('')
    try { await api.removeDatabase(old!.name, withAll); onDone('') } catch (e) {
      if (e instanceof Refused && e.status === 409) setNeeded(e.message)
      else setError((e as Error).message)
      setBusy(false)
    }
  }
  const run = async (what: Promise<unknown>, name: string) => {
    setBusy(true)
    setError('')
    try { await what; onDone(name) } catch (e) { setError((e as Error).message); setBusy(false) }
  }
  const send = (e: SubmitEvent) => {
    e.preventDefault()
    const form = new FormData(e.currentTarget as HTMLFormElement)
    const text = (name: string) => String(form.get(name) ?? '').trim()
    const url = text('url').includes('://') ? text('url') : `http://${text('url')}`
    const ssh = text('ssh')
    const name = text('name') || nameFor(url, ssh, own.filter(d => d !== old).map(d => d.name))
    void run(api.putDatabase({ ...(old && { old: old.name }), name, url, ssh, ca_cert: text('ca_cert'), manage: form.get('manage') === 'on' }), name)
  }
  return (
    <form class="sign-in" onSubmit={send}>
      <h1>{old ? `Change ${old.name}` : 'Add a database'}</h1>
      {!old && <p class="soft">Elasticsearch 7.10 or later, or Ryntar.</p>}
      <label>Address <input name="url" defaultValue={old?.url ?? 'http://localhost:9200'} spellcheck={false} autocapitalize="off" autocomplete="off" required autofocus /></label>
      <label>Name <input name="name" defaultValue={old?.name} placeholder="the server or the address, when left empty" maxLength={100} autocomplete="off" /></label>
      <details open={!!old?.ssh}><summary>It is reached through a server, by SSH</summary>
        <label>Server <input name="ssh" defaultValue={old?.ssh} placeholder="user@server" spellcheck={false} autocapitalize="off" autocomplete="off" /></label>
        <p class="soft small">The address above is then as that server sees it, often http://localhost:9200. Ryvista starts the ssh of this computer with your keys and settings. If you have never been on that server, open it once in a terminal.</p>
      </details>
      <details open={!!old?.ca_cert}><summary>Its certificate is your own</summary>
        <label>File of the certificate authority (PEM) <input name="ca_cert" defaultValue={old?.ca_cert} placeholder="/path/to/ca.pem" spellcheck={false} autocomplete="off" /></label>
      </details>
      <label class="check"><input type="checkbox" name="manage" defaultChecked={!!old?.manage} />I want to change things in it too: indices, backups, users. Without this Ryvista only reads.</label>
      <p class="soft small">When the database has users, you sign in next. Ryvista does not keep your password.</p>
      {error && <p class="error" role="alert">{error}</p>}
      {needed && <div role="alert"><p>{needed}.</p><p class="row"><button type="button" class="primary bad" disabled={busy} onClick={() => void remove(true)}>Remove all of it</button><button type="button" class="link" onClick={() => setNeeded('')}>Leave it as it is</button></p></div>}
      <div class="row">
        <button class="primary" disabled={busy}>{old ? 'Save' : 'Add'}</button>
        {onCancel && <button type="button" class="link" onClick={onCancel}>Cancel</button>}<span class="space" />
        {old && <Sure label="Remove from the list" ask="The database itself stays as it is." yes="Remove it here" disabled={busy} onYes={() => void remove(false)} />}
      </div>
    </form>
  )
}

/** The list of the desktop program. */
export function Databases({ own, onDone, below }: { own: Own[]; onDone: Done; below?: ComponentChildren }) {
  const [shown, setShown] = useState(false)
  return (
    <>
      <button class="quiet" onClick={() => setShown(true)}>Databases</button>
      {shown && <Dialog own={own} below={below} onClose={() => setShown(false)} onDone={name => { setShown(false); onDone(name) }} />}
    </>
  )
}

function Dialog({ own, onDone, onClose, below }: { own: Own[]; onDone: Done; onClose: () => void; below?: ComponentChildren }) {
  const dialog = useRef<HTMLDialogElement>(null)
  const [form, setForm] = useState<{ old?: Own } | null>(null)
  useEffect(() => dialog.current!.showModal(), [])
  return (
    <dialog ref={dialog} onClose={onClose} {...beside}>
      <div class="databases">
        {form ? <DatabaseForm {...form} own={own} onDone={onDone} onCancel={() => setForm(null)} /> : <>
          <h1>Databases</h1>
          <ul>{own.map(d => (
            <li key={d.name}>
              <button class="pick" onClick={() => onDone(d.name)}><b>{d.name}</b><span class="soft">{d.url}{d.ssh && ` through ${d.ssh.replace('ssh://', '')}`}</span></button>
              <button class="quiet" aria-label={`Change ${d.name}`} onClick={() => setForm({ old: d })}>Change</button>
            </li>))}</ul>
          <div class="row"><button class="primary" onClick={() => setForm({})}>Add a database</button><button class="link" onClick={() => dialog.current!.close()}>Close</button></div>
          {below}
        </>}
      </div>
    </dialog>
  )
}

const KEY = 'ryvista.last'
/** Where the window was when it was closed: it has no address one could open again. */
export const last = () => { try { return localStorage.getItem(KEY) ?? '' } catch { return '' } }
export const keepLast = () => { try { localStorage.setItem(KEY, location.hash) } catch { /* not kept then */ } }

/** What a browser has around the page. */
export function Steps() {
  useEffect(() => {
    const mac = /Mac/.test(navigator.userAgent)
    const key = (e: KeyboardEvent) => {
      const main = e.ctrlKey || e.metaKey
      // (where something is written these keys go from word to word, and on a Mac they never mean the page)
      const alt = e.altKey && !mac && !(e.target as Element).closest?.('input, textarea, select')
      if ((main && e.key === '[') || (alt && e.key === 'ArrowLeft')) history.back()
      else if ((main && e.key === ']') || (alt && e.key === 'ArrowRight')) history.forward()
      else if ((main && e.key === 'r') || e.key === 'F5') location.reload()
      else return
      e.preventDefault()
    }
    addEventListener('keydown', key)
    return () => removeEventListener('keydown', key)
  }, [])
  return <span class="steps"><button class="quiet" aria-label="Back" title="Back" onClick={() => history.back()}>‹</button><button class="quiet" aria-label="Forward" title="Forward" onClick={() => history.forward()}>›</button></span>
}
