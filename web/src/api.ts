import { bounds } from './time.ts'
import type { Field } from './fields.ts'
import type { Hit, Name } from './live.ts'
import type { View } from './view.ts'

export type Info = { state: 'ready' | 'sign_in'; signed_in?: boolean; product?: string; version?: string }
export type Setup = { version: string; databases: string[]; rows: number; ids: number }
export type Indices = {
  indices?: { name: string; data_stream?: string }[]
  aliases?: { name: string }[]
  data_streams?: { name: string; timestamp_field?: string }[]
}
type Shards = { failed?: number; failures?: { reason?: { reason?: string } }[] }
export type Found = { pit_id?: string; timed_out?: boolean; _shards?: Shards; hits?: { hits?: Hit[] } }
export type Counts<A> = { timed_out?: boolean; _shards?: Shards; hits?: { total?: { value: number } }; aggregations?: A }
export type Bars = Counts<{ time: { buckets?: { key: number; doc_count: number }[] } }>
export type Top = Counts<{ values: { buckets?: { key: string | number; key_as_string?: string; doc_count: number }[] }; with: { doc_count: number } }>

export class Refused extends Error {
  readonly status: number
  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}

async function call<T>(path: string, body?: unknown, signal?: AbortSignal, keepalive = false): Promise<T> {
  let r: Response
  try {
    r = await fetch(`/api/${path}`, {
      method: body === undefined ? 'GET' : 'POST',
      headers: { 'x-ryvista': '1', ...(body === undefined ? {} : { 'content-type': 'application/json' }) },
      body: body === undefined ? null : JSON.stringify(body),
      signal: signal ?? null,
      keepalive,
    })
  } catch (e) {
    if (signal?.aborted) throw e
    throw new Refused(0, 'Ryvista does not answer. Is it still running?')
  }
  const text = await r.text().catch(e => {
    if (signal?.aborted) throw e
    throw new Refused(0, 'The answer broke off. It may be longer than 32 MB: choose a shorter time or fewer rows.')
  })
  let v: unknown
  try {
    v = JSON.parse(text)
  } catch {
    throw new Refused(r.status, `An answer that is no JSON (${r.status})`)
  }
  if (!r.ok) throw new Refused(r.status, (v as { error?: string }).error ?? `Error ${r.status}`)
  return v as T
}

const at = (db: string, what: string) => `db/${encodeURIComponent(db)}/${what}`

export function scope(v: View, time: Field | null, now: number, from?: number, to?: number) {
  const range = bounds(v.range, now)
  return {
    index: v.index, query: v.query, filters: v.filters,
    ...(time && { time: { field: time.name, nanos: time.nanos, from: from ?? range.from, ...(from === undefined ? { to: range.to } : to === undefined ? {} : { to }) } }),
  }
}
export type Scope = ReturnType<typeof scope>

export const api = {
  setup: () => call<Setup>('state'),
  info: (db: string) => call<Info>(at(db, 'info')),
  login: (body: { db: string; user?: string; password?: string; api_key?: string }) => call('login', body),
  logout: (db: string) => call('logout', { db }),
  indices: (db: string) => call<Indices>(at(db, 'indices')),
  fields: (db: string, index: string, s?: AbortSignal) => call<Parameters<typeof import('./fields.ts').readFields>[0]>(at(db, 'fields'), { index }, s),
  search: (db: string, body: { scope: Scope; size?: number; oldest_first?: boolean; cursor?: { pit: string; after: unknown[] } }, s?: AbortSignal) =>
    call<Found>(at(db, 'search'), body, s),
  histogram: (db: string, scope: Scope, interval_ms: number, s?: AbortSignal) =>
    call<Bars>(at(db, 'histogram'), { scope, interval_ms, time_zone: Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC' }, s),
  values: (db: string, scope: Scope, field: string, s?: AbortSignal) => call<Top>(at(db, 'values'), { scope, field }, s),
  ids: (db: string, scope: Scope, s?: AbortSignal) => call<Found>(at(db, 'ids'), scope, s),
  docs: (db: string, index: string, docs: Name[], s?: AbortSignal) => call<Found>(at(db, 'docs'), { index, docs }, s),
  /** Also while the page is closing. Nobody waits for it. */
  close: (db: string, pit: string) => void call(at(db, 'close'), { pit }, undefined, true).catch(() => {}),
}

/** What was not complete in an answer that is otherwise good. */
export function warning(r: { timed_out?: boolean; _shards?: Shards }): string {
  if (r._shards?.failed) return `${r._shards.failed} of the shards did not answer, so this is incomplete: ${r._shards.failures?.[0]?.reason?.reason ?? 'no reason given'}`
  return r.timed_out ? 'The search was stopped after 20 seconds, so this is incomplete. Choose a shorter time.' : ''
}
