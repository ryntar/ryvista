import { sent, type Computed } from './computed.ts'
import { bounds } from './time.ts'
import type { Field } from './fields.ts'
import type { Edges } from './geo.ts'
import { parse, write } from './json.ts'
import type { Hit, Name } from './live.ts'
import type { Saved } from './saved.ts'
import type { Filter, View } from './view.ts'

export type Info = { state: 'ready' | 'sign_in'; signed_in?: boolean; manage?: boolean; product?: string; version?: string; links?: Saved[] }
export type Setup = { version: string; databases: string[]; rows: number; ids: number; console: boolean; alerts: boolean; follows: boolean; own: Own[] | null; /** Nothing when there is no file for them, or not yet. */ saved: Saved[] | null; /** Files of the program that could not be read, each as a text. */ lost: string[] }
/** A database of the list people keep in the desktop program. Elsewhere there is no such list. */
/** New versions of the desktop program: whether it looks for them, the one that is ready, and why there is none. */
export type Updates = { on: boolean; ready: string | null; note: string | null }
export type Own = { name: string; url: string; ssh?: string; ca_cert?: string; manage?: boolean }
export type Indices = {
  indices?: { name: string; data_stream?: string }[]
  aliases?: { name: string }[]
  data_streams?: { name: string; timestamp_field?: string }[]
}
/** A field to sort by, as the database calls it. */
export type Sort = { field: string; type: string; nanos?: boolean; uneven?: boolean }
type Shards = { failed?: number; failures?: { reason?: { reason?: string } }[] }
export type Found = { pit_id?: string; timed_out?: boolean; _shards?: Shards; hits?: { hits?: Hit[] } }
/** Some documents drawn at random, with one field of each and its time. */
export type Some = { timed_out?: boolean; _shards?: Shards; hits?: { total?: { value: number }; hits?: { fields?: Record<string, unknown[]> }[] } }
export type Counts<A> = { timed_out?: boolean; _shards?: Shards; hits?: { total?: { value: number } }; aggregations?: A }
export type Bars = Counts<{ time: { buckets?: { key: number; doc_count: number }[] } }>
export type Top = Counts<{
  unique?: { value: number }; stats?: { count: number; min: number | null; max: number | null; avg: number | null }; percentiles?: { values: { key: number; value: number | null }[] }
  values: { buckets?: { key: string | number | bigint; key_as_string?: string; doc_count: number }[] }; with: { doc_count: number } }>

type Value = { value?: number | null; values?: { value: number | null }[] }
export type Point = { key: number; doc_count: number; m?: Value }
type Numbers = { doc_count: number; m?: Value; m1?: Value; m2?: Value; m3?: Value; m4?: Value; m5?: Value }
export type Cell = Numbers & { key?: string | number | bigint; key_as_string?: string }
export type Part = Numbers & { key: string | number | bigint; key_as_string?: string; time?: { buckets?: Point[] }; and?: { buckets?: Cell[] } }
/** What a panel asks for. */
export type Ask = {
  scope: Scope; metric: unknown; more?: unknown[]; over?: { interval_ms: number; time_zone: string; /** So much later than usual the bars begin. */ offset_ms?: number }; split?: { field: string; size: number }
  and?: { field: string; size: number } | { field: string; values: (string | number | boolean)[] }
}
export type Charted = Counts<{ m?: Value; time?: { buckets?: Point[] }; split?: { buckets?: Part[]; sum_other_doc_count?: number } }>
/** The number of a panel: null when there was nothing to measure. The first is `m`, the ones after it `m1`, `m2` … */
export function numberOf(b: Numbers, count: boolean, nth = 0): number | null {
  if (count) return b.doc_count
  const m = b[(nth ? `m${nth}` : 'm') as 'm']
  return m?.values ? (m.values[0]?.value ?? null) : (m?.value ?? null)
}

/** Circles of a map, or without a part of it the edges of all there is. */
export type Places = Counts<{
  bounds?: { bounds?: { top_left: { lat: number; lon: number }; bottom_right: { lat: number; lon: number } } }
  grid?: { buckets?: (Numbers & { key: string; at: { location: { lat: number; lon: number } } })[] }
}>
export type Metric = { op: string; field?: string; percent?: number }
/** Something that is watched. The limit is passed above it, or else below it. */
export type Alert = {
  name: string; on: boolean; db: string; index: string; query: string; filters: Filter[]; time_field: string; nanos: boolean; zone?: string; computed?: ReturnType<typeof sent>
  metric: Metric; /** Each value of this field for itself. */ by?: string; above: boolean; limit: number; last_ms: number; every_ms: number; send: string[]; view: string
}
export type Alerted = {
  alert: Alert
  status: { state: 'new' | 'quiet' | 'ringing' | 'failed'; value: number | null; checked: number; since: number; error: string; warning: string; partly: string; log: { at: number; text: string }[]; groups: { name: string; value: number; since: number }[] }
}
/** Where messages go. The page never gets a token or a password back. */
export type Target = { name: string } & (
  | { kind: 'telegram'; token: string; chat: string; server: string }
  | { kind: 'mail'; server: string; port: number; security: 'tls' | 'starttls' | 'none'; user: string; password: string; from: string; to: string }
  | { kind: 'web'; url: string; host?: string }
)
/** Files of this computer whose lines go into an index. */
export type Follow = { on: boolean; db: string; path: string; index: string; from_start: boolean; keep_days?: number }
export type Followed = {
  follow: Follow; status: { error: string; more: number; links: number; plain: number; old: number; reasons: string[]; last: number }
  files: { path: string; size: number; left: number; note: string }[]; count: number; size: number; left: number; written: number; failed: number; lost: boolean
}
export type FollowList = { follows: Followed[]; changeable: boolean }
/** What is at a path of this computer. */
export type Looked = { usual?: string[]; path?: string; up?: string | null; folders?: string[]; entries?: { name: string; size: number; changed: number }[]; more?: number; files?: number; bytes?: number; docs?: Record<string, unknown>[]; note?: string }
export type AlertList = { alerts: Alerted[]; targets: Target[]; changeable: boolean }

/** A table, as ES|QL gives it. */
export type Answer = { columns?: { name: string; type: string }[]; values?: unknown[][]; is_partial?: boolean; took?: number; said?: string }

export type IndexRow = { index: string; health?: string; status?: string; pri?: string; rep?: string; 'docs.count'?: string | null; 'store.size'?: string | null }
export type Health = { cluster_name: string; status: string; number_of_nodes: number; active_shards: number; unassigned_shards: number }
export type Node = { name: string; version?: string; 'heap.percent'?: string; 'disk.used_percent'?: string; cpu?: string; uptime?: string }

/** The changes the program knows. It makes the requests from them itself. */
export type Action =
  | { do: 'create_index'; index: string; shards: number; replicas?: number; fields?: [string, string][] } | { do: 'add_fields'; index: string; fields: [string, string][] } | { do: 'delete_index' | 'close_index' | 'open_index' | 'leave_policy'; index: string }
  | { do: 'replicas'; index: string; replicas: number } | { do: 'add_alias' | 'remove_alias'; index: string; alias: string } | { do: 'apply_policy'; index: string; policy: string }
  | { do: 'delete_stream'; stream: string } | { do: 'keep_stream'; stream: string; days: number | null }
  | { do: 'put_policy'; policy: string; days: number; rollover_days: number | null; rollover_gb: number | null; replace: boolean } | { do: 'delete_policy'; policy: string }
  | { do: 'put_repository'; repository: string; location: string } | { do: 'forget_repository'; repository: string }
  | { do: 'create_snapshot'; repository: string; snapshot: string; indices: string } | { do: 'delete_snapshot'; repository: string; snapshot: string }
  | { do: 'restore'; repository: string; snapshot: string; indices: string; before: string }
  | { do: 'create_user'; user: string; password: string; roles: string[] } | { do: 'password'; user: string; password: string } | { do: 'roles'; user: string; roles: string[] }
  | { do: 'turn_user'; user: string; on: boolean } | { do: 'delete_user'; user: string }
  | { do: 'create_role'; role: string; indices: string[]; rights: 'read' | 'write' | 'all' } | { do: 'delete_role'; role: string }
type Reserved = { _reserved?: boolean }
export type Managed = {
  aliases: Record<string, { aliases: Record<string, unknown> }>
  explain: { indices?: Record<string, { policy?: string; phase?: string; failed_step?: string }> }
  streams: { data_streams?: { name: string; ilm_policy?: string; lifecycle?: { data_retention?: string }; indices?: { index_name: string }[] }[] }
  policies: Record<string, { policy: { phases: Record<string, { min_age?: string; actions?: Record<string, unknown> } | undefined>; _meta?: { managed?: boolean } }; in_use_by?: { indices?: string[]; data_streams?: string[] } }>
  repositories: Record<string, { type: string; settings?: { location?: string; bucket?: string } }>
  snapshots: { snapshots?: { snapshot: string; state: string; indices?: string[]; data_streams?: string[]; start_time_in_millis?: number; duration_in_millis?: number }[] }
  users: Record<string, { username: string; roles: string[]; enabled?: boolean; metadata?: Reserved }>
  roles: Record<string, { indices?: { names: string[]; privileges: string[] }[]; metadata?: Reserved }>
}

export class Refused extends Error {
  readonly status: number
  /** The answer was longer than what is passed on. */
  readonly cut: boolean
  constructor(status: number, message: string, cut = false) {
    super(message)
    this.status = status
    this.cut = cut
  }
}

/** Every request goes through here: whatever happens on its way is said in words. */
async function send(path: string, init: RequestInit = {}): Promise<{ r: Response; text: string }> {
  const { signal } = init
  let r: Response
  try {
    r = await fetch(`/api/${path}`, { ...init, headers: { 'x-ryvista': '1', ...init.headers } })
  } catch (e) {
    if (signal?.aborted) throw e
    throw new Refused(0, 'Ryvista does not answer. Is it still running?')
  }
  const text = await r.text().catch(e => {
    if (signal?.aborted) throw e
    throw new Refused(0, 'The answer broke off. It may be longer than 32 MB: choose a shorter time or fewer rows.', true)
  })
  if (r.ok) return { r, text }
  let why: string | undefined
  // (a server between may answer with a page of its own)
  try { why = (JSON.parse(text) as { error?: string }).error } catch { /* told below */ }
  throw new Refused(r.status, why ?? `Error ${r.status}, and not from Ryvista itself: is there a server between that refuses this?`)
}

const posted = (body: unknown, signal?: AbortSignal): RequestInit => ({ method: 'POST', headers: { 'content-type': 'application/json' }, body: write(body), signal: signal ?? null })

/** `onHead`: told what stands beside the answer, when it is a good one. */
async function call<T>(path: string, body?: unknown, signal?: AbortSignal, keepalive = false, onHead?: (h: Headers) => void): Promise<T> {
  const { r, text } = await send(path, { ...(body === undefined ? { signal: signal ?? null } : posted(body, signal)), keepalive })
  let v: unknown
  try { v = parse(text) } catch { throw new Refused(r.status, `An answer that is no JSON (${r.status})`) }
  onHead?.(r.headers)
  return v as T
}

export const ZONE = Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC'
const at = (db: string, what: string) => `db/${encodeURIComponent(db)}/${what}`

/** `also`: more questions, each read for itself. */
/** `from`: null is since ever. */
export function scope(v: View & { also?: string[] }, time: Field | null, now: number, from?: number | null, to?: number) {
  const range = bounds(v.range, now)
  // (an index with nanoseconds has nothing from before 1970, and beside one the others cannot be put in order with it)
  const begin = from === undefined ? range.from : from ?? (time?.nanos ? 0 : null)
  return {
    index: v.index, query: v.query, ...(v.also?.length && { also: v.also }), zone: ZONE, filters: v.filters, ...(v.computed.length && { computed: sent(v.computed) }),
    ...(time && { time: { field: time.name, nanos: time.nanos, ...(begin !== null && { from: begin }), ...(from === undefined ? { to: range.to } : to === undefined ? {} : { to }) } }),
  }
}
export type Scope = ReturnType<typeof scope>

export const api = {
  setup: () => call<Setup>('state'),
  info: (db: string) => call<Info>(at(db, 'info')),
  login: (body: { db: string; user?: string; password?: string; api_key?: string }) => call('login', body),
  putDatabase: (d: Own & { old?: string }) => call('databases', d),
  /** `withAll`: also the alerts and log files that need it. Without this they are named, and nothing is removed. */
  removeDatabase: (name: string, withAll = false) => call('databases/remove', { name, with_all: withAll }),
  /** The desktop program puts a file into the folder for downloads, and says where. */
  async file(name: string, data: Blob) {
    return (JSON.parse((await send(`file/${encodeURIComponent(name)}`, { method: 'POST', body: data })).text) as { path: string }).path
  },
  updates: () => call<Updates>('updates'),
  wantUpdates: (on: boolean) => call<Updates>('updates', { on }),
  /** Answers only when the new version could not be put in place. */
  restart: () => call('updates/restart', {}),
  putSaved: (all: Saved[]) => call('saved', all),
  alerts: () => call<AlertList>('alerts'),
  putAlert: (old: string | undefined, alert: Alert) => call('alerts', { old, new: alert }),
  removeAlert: (name: string) => call('alerts/remove', { name }),
  follows: () => call<FollowList>('follow'),
  /** `deleteOlder`: documents that were kept so far may go, and someone was asked. */
  putFollow: (f: Follow, deleteOlder = false) => call('follow', { ...f, ...(deleteOlder && { delete_older: true }) }),
  /** How many documents of these files are older than so many days. */
  async olderThan(f: Follow, days: number, s?: AbortSignal) {
    return (await call<{ count: number }>('follow/older', { db: f.db, path: f.path, index: f.index, days }, s)).count
  },
  removeFollow: ({ db, path, index }: Follow) => call('follow/remove', { db, path, index }),
  followAgain: ({ db, path, index }: Follow) => call('follow/again', { db, path, index }),
  look: (path: string, s?: AbortSignal) => call<Looked>('follow/look', { path }, s),
  putTarget: (old: string | undefined, target: Target) => call('targets', { old, new: target }),
  tryTarget: (old: string | undefined, target: Target) => call('targets/try', { old, new: target }),
  removeTarget: (name: string) => call('targets/remove', { name }),
  logout: (db: string) => call('logout', { db }),
  indices: (db: string) => call<Indices>(at(db, 'indices')),
  fields: (db: string, index: string, s?: AbortSignal) => call<Parameters<typeof import('./fields.ts').readFields>[0]>(at(db, 'fields'), { index }, s),
  async search(db: string, body: { scope: Scope; size?: number; sort?: Sort; oldest_first?: boolean; cursor?: { pit: string; after: unknown[] } }, s?: AbortSignal) {
    const r = await call<Found>(at(db, 'search'), body, s)
    if (body.sort && body.scope.time) for (const h of r.hits?.hits ?? []) h.at = h.sort[1]
    return r
  },
  histogram: (db: string, scope: Scope, interval_ms: number, s?: AbortSignal) =>
    call<Bars>(at(db, 'histogram'), { scope, interval_ms, time_zone: ZONE }, s),
  values: (db: string, scope: Scope, field: string, s?: AbortSignal, size = 10, about: 'nothing' | 'values' | 'dates' | 'numbers' = 'nothing') =>
    call<Top>(at(db, 'values'), { scope, field, size, about }, s),
  spread: (db: string, scope: Scope, field: string, from: number, to: number, interval: number, s?: AbortSignal) =>
    call<Counts<{ spread: { buckets?: { key: number; doc_count: number }[] } }>>(at(db, 'spread'), { scope, field, from, to, interval }, s),
  chart: (db: string, body: Ask, s?: AbortSignal) => call<Charted>(at(db, 'chart'), body, s),
  places: (db: string, body: { scope: Scope; field: string; metric: Metric; part?: Edges & { zoom: number } }, s?: AbortSignal) => call<Places>(at(db, 'places'), body, s),
  /** With what the database says beside it: that it took only the first 1000 rows, for example. */
  async esql(db: string, query: string, time: NonNullable<Scope['time']> | undefined, s?: AbortSignal): Promise<Answer> {
    let said = ''
    const answer = await call<Answer>(at(db, 'esql'), { query, ...(time && { time }) }, s, false, h => { said = h.get('x-warning') ?? '' })
    return { ...answer, ...(said && { said }) }
  },
  managed: <T>(db: string, what: string) => call<T>(at(db, `manage/${what}`)),
  formats: (db: string, index: string) => call<import('./load.ts').Formats>(at(db, 'formats'), { index }),
  manage: (db: string, action: Action) => call(at(db, 'manage'), action),
  load: (db: string, index: string, docs: unknown[], last: boolean, s?: AbortSignal) => call<{ written: number; failed: number; reasons: string[]; note?: string }>(at(db, 'load'), { index, docs, last }, s),
  overview: <T>(db: string, part: 'health' | 'indices' | 'nodes', s?: AbortSignal) => call<T>(at(db, `overview/${part}`), undefined, s),
  async console(db: string, method: string, path: string, body: unknown, signal: AbortSignal) {
    const { r, text } = await send(at(db, 'console'), posted({ method, path, body }, signal))
    return { status: Number(r.headers.get('x-status')), text }
  },
  ids: (db: string, scope: Scope, s?: AbortSignal) => call<Found>(at(db, 'ids'), scope, s),
  /** Documents drawn at random, with one field: fewer of them when they are so long that the answer breaks off. */
  async drawn(db: string, scope: Scope, field: string, s?: AbortSignal): Promise<Some> {
    for (const size of [10_000, 1000, 100]) {
      try { return await call<Some>(at(db, 'drawn'), { scope, field, size }, s) } catch (e) { if (!(e instanceof Refused && e.cut) || size === 100) throw e }
    }
    throw new Error('not reached')
  },
  docs: (db: string, index: string, docs: Name[], computed: Computed[], s?: AbortSignal) => call<Found>(at(db, 'docs'), { index, docs, computed: sent(computed) }, s),
  /** What a field would be, in some of the newest documents. */
  computed: (db: string, scope: Scope, computed: Computed, s?: AbortSignal) => call<{ type: string; values: unknown[] }>(at(db, 'computed'), { scope, computed: sent([computed])[0] }, s),
  /** Also while the page is closing. Nobody waits for it. */
  close: (db: string, pit: string) => void call(at(db, 'close'), { pit }, undefined, true).catch(() => {}),
}

/** What was not complete in an answer that is otherwise good. */
export function warning(r: { timed_out?: boolean; _shards?: Shards }): string {
  if (r._shards?.failed) return `${r._shards.failed} of the shards did not answer, so this is incomplete: ${r._shards.failures?.[0]?.reason?.reason ?? 'no reason given'}`
  return r.timed_out ? 'The search was stopped after 20 seconds, so this is incomplete. Choose a shorter time.' : ''
}
