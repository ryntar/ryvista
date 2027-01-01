import { useCallback, useEffect, useState } from 'preact/hooks'
import { api, Refused, type Updates } from './api.ts'

/** What the desktop program knows of new versions. It calls when that has changed. */
export function useUpdates(desktop: boolean): [Updates | null, (u: Updates) => void] {
  const [now, setNow] = useState<Updates | null>(null)
  const ask = useCallback(() => { api.updates().then(setNow, () => { /* the next call brings it */ }) }, [])
  useEffect(() => {
    if (!desktop) return
    ask()
    addEventListener('ryvista-updates', ask)
    return () => removeEventListener('ryvista-updates', ask)
  }, [desktop])
  return [now, setNow]
}

const notes = (version: string) => `https://github.com/ryntar/ryvista/releases/tag/v${encodeURIComponent(version)}`

/** A new version is here: one press, and the window opens again with it, where it was. */
export function RestartButton({ version, onError }: { version: string; onError: (why: string) => void }) {
  const [busy, setBusy] = useState(false)
  const go = async () => {
    setBusy(true)
    onError('')
    // (no answer means that the program has ended, as it should)
    try { await api.restart() } catch (e) {
      if (e instanceof Refused && e.status === 0) return
      onError((e as Error).message)
      setBusy(false)
    }
  }
  return (
    <button class="primary update" disabled={busy} title={`Ryvista ${version} is here. The window closes and opens again at the same place. Databases with users ask you to sign in again.`} onClick={() => void go()}>{busy ? 'Restarting…' : 'Restart to update'}</button>
  )
}

/** Why the new version is not there after the press, and where people get it without the program. */
export function NotUpdated({ version, why, onClose }: { version: string; why: string; onClose: () => void }) {
  return <div class="banner lost row update-error" role="alert"><span>{why} <a href={notes(version)} target="_blank" rel="noreferrer">Load it yourself</a></span><span class="space" /><button class="link" onClick={onClose}>All right</button></div>
}

/** Under the list of databases: which version this is, and whether new ones come by themselves. */
export function UpdateSettings({ version, updates, onChange }: { version: string; updates: Updates; onChange: (u: Updates) => void }) {
  const [error, setError] = useState('')
  const put = (on: boolean) => { setError(''); api.wantUpdates(on).then(onChange, e => setError((e as Error).message)) }
  return (
    <div class="updates">
      <label class="check"><input type="checkbox" checked={updates.on} onChange={e => put(e.currentTarget.checked)} />Get new versions of Ryvista by itself</label>
      <p class="soft small">This is {version}. {updates.ready ? <>{updates.ready} is here: press "Restart to update" above. <a href={notes(updates.ready)} target="_blank" rel="noreferrer">What is new</a></> : updates.note ?? (updates.on ? 'It asks GitHub for a new one four times a day, and sends nothing about you or your databases.' : 'Nobody is asked for a new one.')}</p>
      {error && <p class="error" role="alert">{error}</p>}
    </div>
  )
}
