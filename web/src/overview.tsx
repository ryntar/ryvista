import { useEffect, useState } from 'preact/hooks'
import { api, Refused, type Health, type IndexRow, type Node } from './api.ts'

const number = new Intl.NumberFormat('en')
const UNITS = ['B', 'KB', 'MB', 'GB', 'TB', 'PB']
export function bytes(n: number): string {
  let i = 0
  while (n >= 1000 && i < UNITS.length - 1) { n /= 1024; i++ }
  return `${n >= 100 || i === 0 ? Math.round(n) : n.toFixed(1)} ${UNITS[i]}`
}

type Row = { name: string; health: string; closed: boolean; /** Nothing for a closed index: the database does not know it then. */ docs: number | null; size: number | null; shards: string }
type Order = 'name' | 'docs' | 'size'

/** How the database is, and what is in it. */
export function Overview({ db, onIndex, onSignIn }: { db: string; onIndex: (name: string) => void; onSignIn: () => void }) {
  const [health, setHealth] = useState<Health | string | null>(null)
  const [nodes, setNodes] = useState<Node[]>([])
  const [rows, setRows] = useState<Row[] | string | null>(null)
  const [text, setText] = useState('')
  const [hidden, setHidden] = useState(false)
  const [order, setOrder] = useState<Order>('size')
  const [turn, setTurn] = useState(0)
  useEffect(() => {
    const stop = new AbortController()
    // (a user may be allowed one of them and not the other)
    const failed = (set: (text: string) => void) => (e: unknown) => {
      if (stop.signal.aborted) return
      if (e instanceof Refused && e.status === 401) onSignIn()
      set((e as Error).message)
    }
    api.overview<Health>(db, 'health', stop.signal).then(setHealth, failed(setHealth))
    api.overview<Node[]>(db, 'nodes', stop.signal).then(setNodes, () => {})
    api.overview<IndexRow[]>(db, 'indices', stop.signal).then(all => setRows(all.map(r => ({
      name: r.index, health: r.health ?? '', closed: r.status === 'close', docs: count(r['docs.count']), size: count(r['store.size']), shards: `${r.pri ?? '?'} × ${1 + Number(r.rep ?? 0)}`,
    }))), failed(setRows))
    return () => stop.abort()
  }, [db, turn])

  const all = Array.isArray(rows) ? rows : []
  const found = all.filter(r => (hidden || !r.name.startsWith('.') || r.name.startsWith('.ds-')) && r.name.toLowerCase().includes(text.trim().toLowerCase()))
    .sort((a, b) => (order === 'name' ? (a.name < b.name ? -1 : 1) : (b[order] ?? -1) - (a[order] ?? -1)))
  const closed = all.some(r => r.docs === null)
  const note = closed && <span class="soft small"> without the closed ones</span>
  const head = (key: Order, name: string) => <th class={key === 'name' ? '' : 'num'} aria-sort={order === key ? (key === 'name' ? 'ascending' : 'descending') : undefined}><button onClick={() => setOrder(key)}>{name} <span aria-hidden="true">{order === key ? (key === 'name' ? '↑' : '↓') : ''}</span></button></th>
  return (
    <main class="overview">
      {typeof health === 'string' ? <p class="banner">{health}</p> : health && (
        <dl class="facts">
          <div><dt>{health.cluster_name}</dt><dd><Light health={health.status} /></dd></div>
          <div><dt>Indices</dt><dd>{Array.isArray(rows) ? number.format(rows.length) : '–'}</dd></div>
          <div><dt>Documents</dt><dd>{Array.isArray(rows) ? number.format(all.reduce((s, r) => s + (r.docs ?? 0), 0)) : '–'}{note}</dd></div>
          <div><dt>On disk, with copies</dt><dd>{Array.isArray(rows) ? bytes(all.reduce((s, r) => s + (r.size ?? 0), 0)) : '–'}{note}</dd></div>
          <div><dt>Shards without a place</dt><dd>{number.format(health.unassigned_shards)}</dd></div>
        </dl>
      )}
      {nodes.length > 0 && <div class="scroll"><table class="list">
        <thead><tr><th>Node</th><th>Version</th><th class="num">CPU</th><th class="num">Memory of the program</th><th class="num">Disk used</th><th class="num">Running for</th></tr></thead>
        <tbody>{nodes.map(n => <tr key={n.name}><td>{n.name}</td><td>{n.version ?? '–'}</td><td class="num">{part(n.cpu)}</td><td class="num">{part(n['heap.percent'])}</td><td class="num">{part(n['disk.used_percent'])}</td><td class="num">{n.uptime ?? '–'}</td></tr>)}</tbody>
      </table></div>}
      <div class="row">
        <input type="search" placeholder="Find an index" aria-label="Find an index" value={text} onInput={e => setText(e.currentTarget.value)} />
        <label class="row"><input type="checkbox" checked={hidden} onChange={e => setHidden(e.currentTarget.checked)} />Also indices of the system</label>
        <span class="space" /><button class="quiet" onClick={() => setTurn(t => t + 1)}>Refresh</button>
      </div>
      {typeof rows === 'string' ? <p class="banner error">{rows}</p> : !rows ? <p class="soft">Loading…</p> : (
        <div class="scroll"><table class="list">
          <thead><tr>{head('name', 'Index')}<th>State</th>{head('docs', 'Documents')}{head('size', 'On disk')}<th class="num">Shards × copies</th></tr></thead>
          <tbody>{found.slice(0, 1000).map(r => <tr key={r.name}>
            <td>{r.closed ? r.name : <button class="link" onClick={() => onIndex(r.name)}>{r.name}</button>}</td>
            <td>{r.closed ? 'closed' : <Light health={r.health} />}</td><td class="num">{r.docs === null ? '–' : number.format(r.docs)}</td><td class="num">{r.size === null ? '–' : bytes(r.size)}</td><td class="num">{r.shards}</td></tr>)}</tbody>
        </table></div>
      )}
      {found.length > 1000 && <p class="soft">{number.format(found.length - 1000)} more: type a part of the name</p>}
    </main>
  )
}

const count = (n: string | null | undefined) => (n === null || n === undefined || n === '' ? null : Number(n))
const part = (text?: string) => (text ? `${Math.round(Number(text))}%` : '–')
const WORDS: Record<string, string> = { green: 'healthy', yellow: 'copies missing', red: 'data missing' }
const Light = ({ health }: { health: string }) => <span class={`light ${health}`}>{WORDS[health] ?? (health || '–')}</span>
