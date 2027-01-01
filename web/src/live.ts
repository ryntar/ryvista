export type Hit = { _index: string; _id: string; _source?: Record<string, unknown>; /** The computed ones. */ fields?: Record<string, unknown[]>; sort: unknown[]; /** The time, where it is not what the documents are sorted by. */ at?: unknown }
export type Name = { index: string; id: string }

const SECOND = 1000

/** How often the live view looks, and how far back it does: usually, and when very much is written. */
export const EVERY = 2 * SECOND
const BACK = 30 * SECOND
const BACK_BUSY = 10 * SECOND
const PAGES = 5
/** Clocks differ by some seconds. What is further ahead is shown when its time has come. */
const AHEAD = 30 * SECOND

/**
 * Follows the newest documents. A document is often written later than its time says, so each look goes back some
 * seconds, and what was already seen is left out by its name.
 */
export class Follower {
  /** Documents seen for the first time since the start. */
  count = 0
  /** True when more is written than can be followed: then `count` is too low. */
  behind = false
  private seen = new Map<string, number>()
  private back = BACK
  private last: number
  private limit: number

  /** What is not newer than this was there before, below the rows that were shown. */
  private before = -Infinity

  /** `more`: there are older documents than the known ones. */
  constructor(now: number, limit: number, known: Hit[] = [], more = false) {
    if (more && known.length) this.before = Math.min(...known.map(timeOf))
    this.last = now
    this.limit = limit
    for (const h of known) this.seen.set(nameOf(h), timeOf(h))
  }

  /**
   * One look. `ask` gives the names of the newest documents from one moment up to (without) another, `limit` at most.
   * `take` gets the new ones, newest first. Only when it is done with them they count as seen: after a failure of either
   * the next look finds them again.
   */
  async look(now: number, ask: (from: number, to: number) => Promise<Hit[]>, take: (fresh: Hit[]) => Promise<void>): Promise<void> {
    const fresh: Hit[] = []
    const seen = new Map<string, number>()
    let { back, behind } = this
    const from = this.last - this.back
    let to = now + AHEAD
    let page = 0
    for (;;) {
      const hits = await ask(from, to)
      for (const h of hits) {
        const name = nameOf(h)
        if (this.seen.has(name) || seen.has(name)) continue
        seen.set(name, timeOf(h))
        if (timeOf(h) > this.before) fresh.push(h)
      }
      page++
      const full = hits.length >= this.limit
      if (!full) {
        behind = false
        if (page === 1 && hits.length < this.limit / 4) back = BACK
        break
      }
      back = BACK_BUSY
      // (the last millisecond again: others of it may not have been on this page)
      const next = timeOf(hits[hits.length - 1]!) + 1
      if (page === PAGES || next === to) {
        behind = true
        break
      }
      to = next
    }
    await take(fresh)
    for (const [name, time] of seen) this.seen.set(name, time)
    this.back = back
    this.behind = behind
    this.before = -Infinity
    this.count += fresh.length
    this.last = now
    for (const [name, time] of this.seen) if (time < now - 2 * BACK) this.seen.delete(name)
  }
}

export const nameOf = (h: Hit) => `${h._index}/${h._id}`

export function timeOf(h: Hit): number {
  const t = h.at ?? h.sort[0]
  return typeof t === 'number' ? t : Date.parse(String(t).replace(/(\.\d{3})\d+/, '$1'))
}

/** Compares moments to the nanosecond, as the database does. */
function exact(h: Hit): string {
  const [whole = '', rest = ''] = String(h.at ?? h.sort[0]).replace('Z', '').split('.')
  return `${whole}.${rest.padEnd(9, '0')}`
}

/** What stands below a list. `below`: there is more than it shows. */
export function lastWords(rows: number, { below, following, full }: { below: boolean; following: boolean; full: boolean }): string {
  const n = new Intl.NumberFormat('en').format(rows)
  if (!below) return 'That is all'
  if (following) return `These are the newest ${n}. Switch Live off to read on.`
  return full ? `These are the first ${n}. Narrow the search to see others, or save all of them into a file.` : 'There are more. Search again to read on.'
}

/** Puts new rows among those there are, newest first, and keeps the newest `keep`. */
export function merge(rows: Hit[], fresh: Hit[], keep: number): Hit[] {
  const names = new Set(rows.map(nameOf))
  const all = [...fresh.filter(h => !names.has(nameOf(h))), ...rows].map(h => [exact(h), h] as const)
  return all.sort((a, b) => (a[0] < b[0] ? 1 : a[0] > b[0] ? -1 : 0)).slice(0, keep).map(x => x[1])
}
