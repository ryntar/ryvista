import type { ComponentChildren } from 'preact'
import { useCallback, useEffect, useState } from 'preact/hooks'
import { api, Refused, type Action, type IndexRow, type Managed } from './api.ts'
import { bytes } from './overview.tsx'
import { rolls, simple } from './policy.ts'
import { Ask, type Blank, type Question } from './question.tsx'
import { moment } from './time.ts'

const number = new Intl.NumberFormat('en')
const many = (n: number, one: string, more = `${one}s`) => `${number.format(n)} ${n === 1 ? one : more}`
const PARTS = [['indices', 'Indices'], ['streams', 'Data streams'], ['policies', 'How long data stays'], ['backups', 'Backups'], ['users', 'Users and roles']] as const
type Kind = (typeof PARTS)[number][0]
/** One more thing that can be done with a row. */
type Deed = [string, Question]
type Tools = { db: string; ask: (q: Question) => void; act: (a: Action) => Promise<unknown>; turn: number; onSignIn: () => void; system: boolean; again: () => void; loader: ComponentChildren }

/** Changes in the database, where they were switched on. */
export function Manage({ db, loader, onSignIn }: { db: string; loader: ComponentChildren; onSignIn: () => void }) {
  const [part, setPart] = useState<Kind>('indices')
  const [question, setQuestion] = useState<Question | null>(null)
  const [turn, setTurn] = useState(0)
  const [system, setSystem] = useState(false)
  const act = useCallback((a: Action) => api.manage(db, a), [db])
  const again = useCallback(() => setTurn(t => t + 1), [])
  const tools: Tools = { db, ask: setQuestion, act, turn, onSignIn, system, again, loader }
  const View = { indices: Indices, streams: Streams, policies: Policies, backups: Backups, users: Users }[part]
  return (
    <main class="overview">
      <div class="row tabs">{PARTS.map(([k, name]) => <button key={k} class="quiet" aria-pressed={k === part} onClick={() => setPart(k)}>{name}</button>)}
        <span class="space" /><label class="row small"><input type="checkbox" checked={system} onChange={e => setSystem(e.currentTarget.checked)} />Also those of the database itself</label><button class="quiet" onClick={again}>Refresh</button></div>
      <View key={part} {...tools} />
      {question && <Ask q={question} onClose={() => setQuestion(null)} onDone={() => { setQuestion(null); again() }} />}
    </main>
  )
}

/** What is asked for first, and again after every change. */
function useLoaded<T>({ turn, onSignIn }: Tools, load: () => Promise<T>, ...keys: unknown[]): [T | null, string, number] {
  const [got, setGot] = useState<T | null>(null)
  const [error, setError] = useState('')
  const [answers, setAnswers] = useState(0)
  useEffect(() => {
    let gone = false
    load().then(v => { if (!gone) { setGot(v); setError(''); setAnswers(n => n + 1) } }, e => {
      if (gone) return
      setAnswers(n => n + 1)
      if (e instanceof Refused && e.status === 401) onSignIn()
      else setError((e as Error).message)
    })
    return () => { gone = true }
  }, [turn, ...keys])
  return [got, error, answers]
}

/** What is shown is older than it looks. */
const Stale = ({ error }: { error: string }) => (error ? <p class="banner error" role="alert">{error} What you see is from before.</p> : null)

const Waiting = ({ error }: { error: string }) => (error ? <p class="banner error" role="alert">{error}</p> : <p class="soft">Loading…</p>)

function More({ name, deeds, ask }: { name: string; deeds: Deed[]; ask: (q: Question) => void }) {
  if (!deeds.length) return null
  return <select class="deeds" aria-label={`Change ${name}`} value="" onChange={e => { const d = deeds[Number(e.currentTarget.value)]; e.currentTarget.value = ''; if (d) ask(d[1]) }}><option value="">Change…</option>{deeds.map(([label], i) => <option key={label} value={i}>{label}</option>)}</select>
}

const Rows = ({ head, children, none }: { head: string[]; children: ComponentChildren[]; none: string }) => (children.length
  ? <div class="scroll"><table class="list"><thead><tr>{head.map(h => <th key={h}>{h}</th>)}<th /></tr></thead><tbody>{children}</tbody></table></div>
  : <p class="soft">{none}</p>)

const mine = (name: string) => !name.startsWith('.')
/** Of a closed index the database does not know this. */
const known = (n: string | null | undefined, as: (n: number) => string) => (n === null || n === undefined || n === '' ? '–' : as(Number(n)))

function Indices(t: Tools) {
  const [text, setText] = useState('')
  const [got, error] = useLoaded(t, async () => {
    // (a user may see the indices and not the rest: that is no reason to say that there is none)
    const refused: Record<string, string> = {}
    const part = <T,>(what: string) => api.managed<T>(t.db, what).catch(e => { refused[what] = (e as Error).message; return {} as T })
    const [rows, aliases, explain, policies] = await Promise.all([
      api.overview<IndexRow[]>(t.db, 'indices'), part<Managed['aliases']>('aliases'), part<Managed['explain']>('explain'), part<Managed['policies']>('policies')])
    const own = Object.entries(policies).filter(([, p]) => !p.policy._meta?.managed)
    return { rows, refused, aliases, explain: explain.indices ?? {}, policies: own.filter(([, p]) => !rolls(p)).map(([name]) => name), rolling: own.filter(([, p]) => rolls(p)).length }
  })
  if (!got) return <Waiting error={error} />
  const { act, ask } = t
  const found = got.rows.filter(r => (t.system ? true : mine(r.index)) && r.index.toLowerCase().includes(text.trim().toLowerCase())).sort((a, b) => (a.index < b.index ? -1 : 1))
  const others = got.rolling ? ` ${many(got.rolling, 'policy', 'policies')} that ${got.rolling === 1 ? 'begins' : 'begin'} a new index from time to time ${got.rolling === 1 ? 'is' : 'are'} only for data streams.` : ''
  const deeds = (r: IndexRow): Deed[] => {
    const index = r.index
    if (!mine(index) && !index.startsWith('.ds-')) return []
    const closed = r.status === 'close'
    const aliases = Object.keys(got.aliases[index]?.aliases ?? {})
    const policy = got.explain[index]?.policy
    return [
      ['Add another name', { title: `Another name for ${index}`, text: 'Searches find the index under this name too.', blanks: [{ key: 'alias', label: 'Name' }], button: 'Add', run: v => act({ do: 'add_alias', index, alias: v.text('alias') }) }],
      ...aliases.map((alias): Deed => [`Remove the name ${alias}`, { title: `Remove the name ${alias}?`, text: `The documents stay in ${index}. Programs that use this name no longer find them.`, button: 'Remove the name', run: () => act({ do: 'remove_alias', index, alias }) }]),
      ['Number of copies', { title: `Copies of ${index}`, text: 'How many copies there are besides the first one. They need other nodes: with one node it is 0.', blanks: [{ key: 'n', label: 'Copies', kind: 'number', value: r.rep ?? '0' }], button: 'Save', run: v => act({ do: 'replicas', index, replicas: v.number('n')! }) }],
      policy ? ['Take it off its policy', { title: `${index} without ${policy}?`, text: 'Nothing is deleted from it by itself any longer.', button: 'Take it off', run: () => act({ do: 'leave_policy', index }) }]
        : ['Delete it by a policy', got.policies.length
          ? { title: `When does ${index} go?`, text: `The policy also holds for what is in it already: when the index is old enough, it is deleted soon.${others}`, blanks: [{ key: 'policy', label: 'Policy', kind: 'select', options: got.policies.map(p => [p, p]) }], button: 'Apply', run: v => act({ do: 'apply_policy', index, policy: v.text('policy') }) }
          : { title: `When does ${index} go?`, text: got.refused.policies ? `The policies cannot be seen: ${got.refused.policies}` : `There is no policy for a single index yet. Make one under "How long data stays".${others}`, run: async () => {} }],
      closed ? ['Open', { title: `Open ${index}?`, button: 'Open', run: () => act({ do: 'open_index', index }) }]
        : ['Close', { title: `Close ${index}?`, text: 'It stays on the disk, but nothing can be read from it or written to it until it is opened again.', button: 'Close the index', run: () => act({ do: 'close_index', index }) }],
      ['Delete', { title: `Delete ${index}?`, text: `${closed ? 'It is closed, so nobody can say here how many documents are in it. Open it first to see that' : `${many(Number(r['docs.count'] ?? 0), 'document')}, ${bytes(Number(r['store.size'] ?? 0))}`}. They cannot be brought back, except from a backup.`, sure: index, button: 'Delete for good', run: () => act({ do: 'delete_index', index }) }],
    ]
  }
  return (
    <>
      <Stale error={error} />
      <div class="row"><input type="search" placeholder="Find an index" aria-label="Find an index" value={text} onInput={e => setText(e.currentTarget.value)} /><span class="space" />{t.loader}
        <button class="second" onClick={() => ask({ title: 'A new index', text: 'Its fields are made when the first documents come.', blanks: [{ key: 'index', label: 'Name, in small letters' }, { key: 'shards', label: 'Shards', kind: 'number', value: '1' }, { key: 'replicas', label: 'Copies on other nodes', kind: 'number', value: '0' }], button: 'Create', run: v => act({ do: 'create_index', index: v.text('index'), shards: v.number('shards')!, replicas: v.number('replicas')! }) })}>New index</button></div>
      {Object.entries({ 'other names': got.refused.aliases, policies: got.refused.explain }).map(([what, why]) => why && <p key={what} class="warn-text small">The {what} of the indices cannot be seen: {why}</p>)}
      <Rows head={['Index', 'State', 'Documents', 'On disk', 'Copies', 'Other names', 'Policy']} none="No index has this name.">{found.slice(0, 500).map(r => <tr key={r.index}>
        <td>{r.index}</td><td>{r.status === 'close' ? 'closed' : 'open'}</td><td>{known(r['docs.count'], number.format)}</td><td>{known(r['store.size'], bytes)}</td><td>{r.rep ?? '–'}</td>
        <td>{Object.keys(got.aliases[r.index]?.aliases ?? {}).join(', ') || (got.refused.aliases ? '?' : '–')}</td><td>{got.explain[r.index]?.policy ?? (got.refused.explain ? '?' : '–')}{got.explain[r.index]?.failed_step && <span class="error"> stopped at {got.explain[r.index]!.failed_step}</span>}</td>
        <td><More name={r.index} deeds={deeds(r)} ask={ask} /></td></tr>)}</Rows>
      {found.length > 500 && <p class="soft">{number.format(found.length - 500)} more: type a part of the name</p>}
    </>
  )
}

function Streams(t: Tools) {
  const [got, error] = useLoaded(t, () => api.managed<Managed['streams']>(t.db, 'streams'))
  if (!got) return <Waiting error={error} />
  const all = (got.data_streams ?? []).filter(s => t.system || mine(s.name))
  const { act, ask } = t
  const stays = (s: (typeof all)[number]) => (s.ilm_policy ? `by the policy ${s.ilm_policy}` : s.lifecycle?.data_retention ?? 'for ever')
  const stay = (stream: string, now = ''): Question => {
    const days = /^(\d+)d$/.exec(now)?.[1]
    return {
      title: `How long the data of ${stream} stays`, text: `Older data is deleted by the database itself.${now && !days ? ` Now it stays for ${now}.` : ''}`, button: 'Save',
      blanks: [{ key: 'days', label: 'Days', kind: 'number', optional: true, value: days ?? '' }, { key: 'ever', label: 'Keep everything for ever', kind: 'check', value: !now }],
      run: async v => {
        const days = v.number('days')
        if (v.on('ever') === (days !== null)) throw new Error(days === null ? 'Write for how many days, or choose to keep everything' : 'Either so many days, or everything for ever')
        await act({ do: 'keep_stream', stream, days })
      },
    }
  }
  const deeds = (s: (typeof all)[number]): Deed[] => (!mine(s.name) ? [] : [
    // (with a policy it is the policy that says so, and this would change nothing)
    ...(s.ilm_policy ? [] : [['How long its data stays', stay(s.name, s.lifecycle?.data_retention)] as Deed]),
    ['Delete', { title: `Delete ${s.name}?`, text: `The stream goes with ${many(s.indices?.length ?? 0, 'index', 'indices')} and all documents in it. They cannot be brought back, except from a backup.`, sure: s.name, button: 'Delete for good', run: () => act({ do: 'delete_stream', stream: s.name }) }],
  ])
  return <><Stale error={error} /><Rows head={['Data stream', 'Indices behind it', 'Data stays']} none="There are no data streams.">{all.map(s => <tr key={s.name}><td>{s.name}</td><td>{s.indices?.length ?? 0}</td><td>{stays(s)}</td><td><More name={s.name} deeds={deeds(s)} ask={ask} /></td></tr>)}</Rows></>
}

function Policies(t: Tools) {
  const [got, error] = useLoaded(t, () => api.managed<Managed['policies']>(t.db, 'policies'))
  if (!got) return <Waiting error={error} />
  const { act, ask } = t
  const form = (old?: string, now = { days: '30', age: '', gb: '' }): Question => ({
    title: old ? `Change ${old}` : 'How long data stays', button: old ? 'Save' : 'Create',
    text: 'Indices with this policy are deleted by the database itself after so many days. A rollover begins a new index in between, for data streams and names with one index that is written to.',
    blanks: [...(old ? [] : [{ key: 'policy', label: 'Name', placeholder: 'for example: 30-days' }]), { key: 'days', label: 'Delete after days', kind: 'number', value: now.days },
      { key: 'age', label: 'Begin a new index after days', kind: 'number', optional: true, value: now.age, placeholder: 'never' }, { key: 'gb', label: 'or when a shard has so many GB', kind: 'number', optional: true, value: now.gb, placeholder: 'never' }],
    run: v => act({ do: 'put_policy', policy: old ?? v.text('policy'), days: v.number('days')!, rollover_days: v.number('age'), rollover_gb: v.number('gb'), replace: !!old }),
  })
  const all = Object.entries(got).filter(([name, p]) => t.system || (mine(name) && !p.policy._meta?.managed))
  return (
    <>
      <Stale error={error} />
      <div class="row"><p class="soft">Without a policy data stays for ever, and the disk fills up.</p><span class="space" /><button class="second" onClick={() => ask(form())}>New policy</button></div>
      <Rows head={['Policy', 'Deletes after', 'New index after', 'Used by']} none="There are no policies yet.">{all.map(([name, p]) => {
        const s = simple(p)
        const used = [...(p.in_use_by?.data_streams ?? []), ...(p.in_use_by?.indices ?? []).filter(mine)]
        const own = mine(name) && !p.policy._meta?.managed
        const deeds: Deed[] = !own ? [] : [...(s ? [['Change', form(name, s)] as Deed] : []), ['Delete', { title: `Delete the policy ${name}?`, text: 'The data stays, and is no longer deleted by itself.', sure: name, button: 'Delete the policy', run: () => act({ do: 'delete_policy', policy: name }) }]]
        const roll = (p.policy.phases.hot?.actions as { rollover?: Record<string, string> } | undefined)?.rollover
        return <tr key={name}><td>{name}</td><td>{p.policy.phases.delete?.min_age ?? 'never'}</td><td>{roll ? Object.values(roll).join(' or ') : '–'}</td><td>{used.slice(0, 3).join(', ') || '–'}{used.length > 3 && ` and ${used.length - 3} more`}</td><td><More name={name} deeds={deeds} ask={ask} /></td></tr>
      })}</Rows>
    </>
  )
}

const inside = (s: { indices?: string[]; data_streams?: string[] }) => {
  const own = (s.indices ?? []).filter(mine)
  const parts = [own.length || !s.data_streams?.length ? many(own.length, 'index', 'indices') : '', s.data_streams?.length ? many(s.data_streams.length, 'data stream') : ''].filter(Boolean).join(' and ')
  return `${parts} ${own.length + (s.data_streams?.length ?? 0) === 1 ? 'is' : 'are'}${own.length && own.length <= 20 ? ` (${own.join(', ')})` : ''}`
}

function Backups(t: Tools) {
  const [chosen, setChosen] = useState('')
  const [places, error] = useLoaded(t, () => api.managed<Managed['repositories']>(t.db, 'repositories'))
  const names = Object.keys(places ?? {})
  const place = names.includes(chosen) ? chosen : (names[0] ?? '')
  const [got, wrong, answers] = useLoaded(t, async () => (place ? { place, all: (await api.managed<Managed['snapshots']>(t.db, `snapshots/${encodeURIComponent(place)}`)).snapshots ?? [] } : null), place)
  const running = got?.place === place && got.all.some(s => s.state === 'IN_PROGRESS')
  // one that is being written is looked at again until it is done
  useEffect(() => {
    if (!running) return
    const timer = setTimeout(t.again, 2000)
    return () => clearTimeout(timer)
  }, [running, answers])
  if (!places) return <Waiting error={error} />
  const { act, ask } = t
  const add: Question = {
    title: 'A place for backups', text: 'A folder on the server of the database, or one all its nodes share. The database has to allow it: path.repo in elasticsearch.yml, or --path-repo of Ryntar.', button: 'Add',
    blanks: [{ key: 'repository', label: 'Name', placeholder: 'backups' }, { key: 'location', label: 'Folder', placeholder: '/backups' }], run: v => act({ do: 'put_repository', repository: v.text('repository'), location: v.text('location') }),
  }
  const now = new Date().toISOString().slice(0, 16).replace(/[T:]/g, '-')
  const all = got?.place === place ? [...got.all].reverse() : null
  return (
    <>
      <Stale error={error || (all ? wrong : '')} />
      <div class="row">{names.length > 0 && <><select aria-label="Place" value={place} onChange={e => setChosen(e.currentTarget.value)}>{names.map(n => <option key={n}>{n}</option>)}</select>
        <span class="soft">{places[place]?.settings?.location ?? places[place]?.settings?.bucket ?? places[place]?.type}</span>
        <More name={place} ask={ask} deeds={[['Forget this place', { title: `Forget ${place}?`, text: 'The backups in it stay where they are, and can be found again when the place is added again.', button: 'Forget it', run: () => act({ do: 'forget_repository', repository: place }) }]]} /></>}
        <span class="space" /><button class="second" onClick={() => ask(add)}>Add a place</button>
        {place && <button class="primary" onClick={() => ask({ title: 'A backup now', text: 'It is made while the database goes on working. Only what is new since the last one is written.', button: 'Begin', blanks: [{ key: 'snapshot', label: 'Name', value: `backup-${now}` }, { key: 'indices', label: 'Indices, several with a comma', value: '*' }], run: v => act({ do: 'create_snapshot', repository: place, snapshot: v.text('snapshot'), indices: v.text('indices') }) })}>Back up now</button>}</div>
      {running && <p class="banner" role="status">A backup is being written. You can go on working.</p>}
      {!place ? <p class="soft">There is no place for backups yet. Without one, what is deleted is gone.</p> : !all ? <Waiting error={wrong} />
        : <Rows head={['Backup', 'State', 'Begun', 'Took', 'Indices']} none="There are no backups here yet.">{all.map(s => <tr key={s.snapshot}><td>{s.snapshot}</td>
          <td>{{ SUCCESS: 'complete', IN_PROGRESS: 'being written', PARTIAL: 'parts are missing', FAILED: 'failed' }[s.state] ?? s.state}</td><td>{s.start_time_in_millis ? moment(s.start_time_in_millis, 1000) : '–'}</td><td>{s.state === 'IN_PROGRESS' ? '–' : `${((s.duration_in_millis ?? 0) / 1000).toFixed(1)} s`}</td><td title={(s.indices ?? []).join('\n')}>{s.indices?.length ?? 0}</td>
          <td><More name={s.snapshot} ask={ask} deeds={s.state === 'IN_PROGRESS' ? [] : [
            ['Bring back', { title: `Bring back from ${s.snapshot}`, text: `${inside(s)} in this backup. What comes back stands beside what there is now, under new names. Nothing is written over.${s.data_streams?.length ? ` Its data streams (${s.data_streams.join(', ')}) come back with the time their data stays: the database may delete what is older than that again within minutes. To keep it, choose "Keep everything for ever" for the new stream under "Data streams" right after.` : ''}`, button: 'Bring back', blanks: [{ key: 'indices', label: 'Indices, several with a comma', value: '*' }, { key: 'before', label: 'New names begin with', value: 'restored-' }], run: v => act({ do: 'restore', repository: place, snapshot: s.snapshot, indices: v.text('indices'), before: v.text('before') }) }],
            ['Delete', { title: `Delete the backup ${s.snapshot}?`, text: 'The data in the database stays. This backup cannot be brought back.', sure: s.snapshot, button: 'Delete for good', run: () => act({ do: 'delete_snapshot', repository: place, snapshot: s.snapshot }) }],
          ]} /></td></tr>)}</Rows>}
    </>
  )
}

function Users(t: Tools) {
  const [got, error] = useLoaded(t, async () => {
    const [users, roles] = await Promise.all([api.managed<Managed['users']>(t.db, 'users'), api.managed<Managed['roles']>(t.db, 'roles')])
    return { users, roles }
  })
  if (!got) return /no handler found/.test(error) ? <p class="soft">This database has no users: its security is switched off, and everyone who reaches it may do everything.</p> : <Waiting error={error} />
  const { act, ask } = t
  const roles = Object.keys(got.roles).sort()
  const first = (now: string[]): Blank[] => roles.filter(r => t.system || now.includes(r) || !got.roles[r]!.metadata?._reserved || ['superuser', 'viewer', 'editor', 'monitoring_user'].includes(r)).map(r => ({ key: `role ${r}`, label: r === 'superuser' ? 'superuser: may do everything' : r, kind: 'check', value: now.includes(r) }))
  const chosen = (v: Parameters<Question['run']>[0]) => roles.filter(r => v.on(`role ${r}`))
  const users = Object.values(got.users).filter(u => t.system || !u.metadata?._reserved)
  const own = roles.filter(r => t.system || !got.roles[r]!.metadata?._reserved)
  return (
    <>
      <Stale error={error} />
      <div class="row"><h2>Users</h2><span class="space" /><button class="second" onClick={() => ask({ title: 'A new user', text: 'The roles say what a user may read and change.', button: 'Create', blanks: [{ key: 'user', label: 'Name' }, { key: 'password', label: 'Password, 6 letters at least', kind: 'password' }, ...first([])], run: v => act({ do: 'create_user', user: v.text('user'), password: v.text('password'), roles: chosen(v) }) })}>New user</button></div>
      <Rows head={['User', 'Roles', 'State']} none="There are only users of the database itself.">{users.map(u => <tr key={u.username}><td>{u.username}</td><td class="wrap">{u.roles.join(', ') || 'none'}</td><td>{u.enabled === false ? 'switched off' : 'may sign in'}</td>
        <td><More name={u.username} ask={ask} deeds={[
          ['New password', { title: `A new password for ${u.username}`, text: 'The old one no longer works from then on, also for programs that use it.', button: 'Change the password', blanks: [{ key: 'password', label: 'Password, 6 letters at least', kind: 'password' }], run: v => act({ do: 'password', user: u.username, password: v.text('password') }) }],
          ...(u.metadata?._reserved ? [] : [
            ['Roles', { title: `What ${u.username} may do`, button: 'Save', blanks: first(u.roles), run: v => act({ do: 'roles', user: u.username, roles: [...u.roles.filter(r => !roles.includes(r)), ...chosen(v)] }) }],
            u.enabled === false ? ['Switch on', { title: `May ${u.username} sign in again?`, button: 'Switch on', run: () => act({ do: 'turn_user', user: u.username, on: true }) }]
              : ['Switch off', { title: `Switch off ${u.username}?`, text: 'This user can no longer sign in, until it is switched on again.', button: 'Switch off', run: () => act({ do: 'turn_user', user: u.username, on: false }) }],
            ['Delete', { title: `Delete the user ${u.username}?`, sure: u.username, button: 'Delete for good', run: () => act({ do: 'delete_user', user: u.username }) }],
          ] as Deed[]),
        ]} /></td></tr>)}</Rows>
      <div class="row"><h2>Roles</h2><span class="space" /><button class="second" onClick={() => ask({ title: 'A new role', button: 'Create', blanks: [{ key: 'role', label: 'Name', placeholder: 'for example: shop-logs' }, { key: 'indices', label: 'Indices, several with a comma', placeholder: 'logs-shop*' }, { key: 'rights', label: 'Those who have it may', kind: 'select', options: [['read', 'read'], ['write', 'read and write'], ['all', 'do everything, also delete']] }], run: v => act({ do: 'create_role', role: v.text('role'), indices: v.text('indices').split(','), rights: v.text('rights') as 'read' }) })}>New role</button></div>
      <Rows head={['Role', 'Indices', 'May']} none="There are only roles of the database itself.">{own.map(r => { const role = got.roles[r]!; return <tr key={r}><td>{r}</td><td class="wrap">{role.indices?.map(i => i.names.join(', ')).join('; ') || '–'}</td><td class="wrap">{[...new Set(role.indices?.flatMap(i => i.privileges))].join(', ') || '–'}</td>
        <td>{!role.metadata?._reserved && <More name={r} ask={ask} deeds={[['Delete', { title: `Delete the role ${r}?`, text: 'Users who have it lose what it allows.', sure: r, button: 'Delete for good', run: () => act({ do: 'delete_role', role: r }) }]]} />}</td></tr> })}</Rows>
    </>
  )
}
