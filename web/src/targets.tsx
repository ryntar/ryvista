import { useEffect, useRef, useState } from 'preact/hooks'
import { api, type Target } from './api.ts'
import { beside } from './dialog.ts'
import { Sure } from './sure.tsx'

export const wayOf = (t: Target) => (t.kind === 'telegram' ? `Telegram, chat ${t.chat}` : t.kind === 'mail' ? `mail to ${t.to}` : `web address at ${t.host ?? '?'}`)

const NEW: { [K in Target['kind']]: Extract<Target, { kind: K }> } = {
  telegram: { kind: 'telegram', name: 'Telegram', token: '', chat: '', server: '' },
  mail: { kind: 'mail', name: 'Mail', server: '', port: 465, security: 'tls', user: '', password: '', from: '', to: '' },
  web: { kind: 'web', name: 'Web', url: '' },
}

export function TargetForm({ old, onDone, onClose }: { old?: Target; onDone: () => void; onClose: () => void }) {
  const [t, setT] = useState<Target>(old ?? NEW.telegram)
  const [note, setNote] = useState<{ text: string; bad: boolean } | null>(null)
  const [busy, setBusy] = useState(false)
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => dialog.current!.showModal(), [])
  const set = (x: object) => setT(now => ({ ...now, ...x }) as Target)
  const run = async (what: () => Promise<unknown>, then: () => void) => {
    setBusy(true)
    setNote(null)
    try { await what(); then() } catch (e) { setNote({ text: (e as Error).message, bad: true }) }
    setBusy(false)
  }
  const text = (label: string, key: string, more: object = {}) => (
    <label>{label} <input type="text" spellcheck={false} autocapitalize="off" autocomplete="off" value={(t as unknown as Record<string, string>)[key]} onInput={e => set({ [key]: e.currentTarget.value })} {...more} /></label>
  )
  // (spaces at the ends come with copying. In a password they may be meant)
  const done = () => Object.fromEntries(Object.entries(t).map(([k, v]) => [k, typeof v === 'string' && k !== 'password' ? v.trim() : v])) as Target
  const secret = old && old.kind === t.kind ? 'kept, write a new one to change it' : ''
  // (the program gives a password only to the server and the user it was written for)
  const other = old?.kind === 'mail' && t.kind === 'mail' && (t.server.trim() !== old.server || t.user.trim() !== old.user)
  return (
    <dialog ref={dialog} onClose={onClose} {...beside}>
      <form class="panel-form" onSubmit={e => { e.preventDefault(); void run(() => api.putTarget(old?.name, done()), onDone) }}>
        <h1>{old ? `Change ${old.name}` : 'Where messages go'}</h1>
        {!old && <label>Send to <select value={t.kind} onChange={e => { setT(NEW[e.currentTarget.value as Target['kind']]); setNote(null) }}><option value="telegram">Telegram</option><option value="mail">Mail</option><option value="web">A web address (Slack, Discord, Mattermost, your own)</option></select></label>}
        {t.kind === 'telegram' && <>
          <p class="soft small">In Telegram write to @BotFather, make a bot and copy its token. Then write something to your bot, or add it to a group. @userinfobot tells you the number of your own chat.</p>
          {text('Token of the bot', 'token', { type: 'password', required: !old, placeholder: secret || '123456:ABC…' })}
          {text('Number of the chat, or @name of a channel', 'chat', { required: true })}
          <details open={!!t.server}><summary>Your own server</summary>{text('Address of a Bot API server', 'server', { placeholder: 'https://api.telegram.org' })}</details>
        </>}
        {t.kind === 'mail' && <>
          {text('Mail server', 'server', { required: true, placeholder: 'smtp.example.com' })}
          <div class="row two">
            <select aria-label="Encryption" value={t.security} onChange={e => { const security = e.currentTarget.value; set({ security, port: { tls: 465, starttls: 587, none: 25 }[security] }) }}><option value="tls">TLS</option><option value="starttls">STARTTLS</option><option value="none">not encrypted</option></select>
            <input type="number" aria-label="Port" min={1} max={65535} required value={t.port} onInput={e => set({ port: Number(e.currentTarget.value) })} />
          </div>
          {text('User', 'user')}
          {text('Password, or an app password when the mailbox has two steps', 'password', { type: 'password', required: !!t.user.trim() && (!secret || other), placeholder: other ? 'write it again: the server or the user is another one' : secret })}
          {text('From', 'from', { required: true, placeholder: 'alerts@example.com' })}
          <label>To, several with a comma <input type="text" required spellcheck={false} value={t.to} onInput={e => set({ to: e.currentTarget.value })} /></label>
        </>}
        {t.kind === 'web' && text('Address', 'url', { required: !old, placeholder: secret || 'https://hooks.slack.com/services/…' })}
        <label>Name <input type="text" required maxLength={100} value={t.name} onInput={e => set({ name: e.currentTarget.value })} /></label>
        <p class="soft small">Ryvista keeps this on your computer, in a file only you can read.</p>
        {note && <p class={note.bad ? 'error' : 'soft'} role="status">{note.text}</p>}
        <div class="row">
          <button class="primary" disabled={busy}>{old ? 'Save' : 'Add'}</button>
          <button type="button" class="second" disabled={busy} onClick={() => run(() => api.tryTarget(old?.name, done()), () => setNote({ text: 'Sent. Has it arrived?', bad: false }))}>{busy ? 'Sending…' : 'Send a test'}</button><span class="space" />
          {old && <Sure label="Remove" ask="No alert tells it any longer." yes="Remove it" disabled={busy} onYes={() => void run(() => api.removeTarget(old.name), onDone)} />}
          <button type="button" class="link" onClick={() => dialog.current!.close()}>Cancel</button>
        </div>
      </form>
    </dialog>
  )
}
