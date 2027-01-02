/** The time that is looked at: the last so many milliseconds, or from one moment to another. */
export type Range = { last: number } | { from: number; to: number }

const SECOND = 1000
const MINUTE = 60 * SECOND
const HOUR = 60 * MINUTE
const DAY = 24 * HOUR

const UNITS: [string, number][] = [['d', DAY], ['h', HOUR], ['m', MINUTE], ['s', SECOND]]

export const PRESETS: [string, number][] = [
  ['5 minutes', 5 * MINUTE], ['15 minutes', 15 * MINUTE], ['1 hour', HOUR], ['4 hours', 4 * HOUR], ['24 hours', DAY],
  ['7 days', 7 * DAY], ['30 days', 30 * DAY], ['1 year', 365 * DAY], ['5 years', 5 * 365 * DAY],
]

export function encodeRange(r: Range): string {
  if (!('last' in r)) return `${r.from}-${r.to}`
  const [unit, ms] = UNITS.find(([, ms]) => r.last % ms === 0) ?? ['s', SECOND]
  return `${Math.round(r.last / ms)}${unit}`
}

export function decodeRange(text: string): Range | null {
  const last = /^(\d{1,6})([dhms])$/.exec(text)
  if (last) {
    const ms = Number(last[1]) * UNITS.find(([u]) => u === last[2])![1]
    return ms > 0 ? { last: ms } : null
  }
  const fixed = /^(-?\d{1,15})-(-?\d{1,15})$/.exec(text)
  if (!fixed) return null
  const [from, to] = [Number(fixed[1]), Number(fixed[2])]
  return from < to ? { from, to } : null
}

export function bounds(r: Range, now: number): { from: number; to: number } {
  return 'last' in r ? { from: now - r.last, to: now } : r
}

const STEPS = [
  1, 5, 10, 50, 100, 500, SECOND, 2 * SECOND, 5 * SECOND, 10 * SECOND, 30 * SECOND, MINUTE, 2 * MINUTE, 5 * MINUTE, 10 * MINUTE,
  15 * MINUTE, 30 * MINUTE, HOUR, 2 * HOUR, 3 * HOUR, 6 * HOUR, 12 * HOUR, DAY, 2 * DAY, 7 * DAY, 14 * DAY, 30 * DAY, 90 * DAY, 365 * DAY,
  3650 * DAY,
]

/** The width of a bar that gives about `bars` of them. */
export function step(from: number, to: number, bars: number): number {
  const least = (to - from) / bars
  return STEPS.find(s => s >= least) ?? Math.ceil(least / (3650 * DAY)) * 3650 * DAY
}

export function stepName(ms: number): string {
  if (ms < SECOND) return `${ms} ms`
  const [name, unit] = [[' day', DAY], [' hour', HOUR], [' minute', MINUTE], [' second', SECOND]].find(([, u]) => ms % (u as number) === 0) as [string, number]
  const n = ms / unit
  return n === 1 ? name.trim() : `${n}${name}s`
}

/** How far the clocks of the reader are behind UTC at a moment: this changes with summer time. */
const behind = (at: number) => new Date(at).getTimezoneOffset() * MINUTE

/** When the clocks show this time (given as if it were UTC): the first of two moments, and the next one where they jump over it. */
function shown(local: number): number {
  const [before, after] = [local + behind(local - DAY), local + behind(local + DAY)]
  for (const at of [Math.min(before, after), Math.max(before, after)]) if (at - behind(at) === local) return at
  let at = after
  while (at < before && at - behind(at) < local) at += MINUTE
  return at
}

/** Where the bars begin, in the time of the reader as the database counts them: a day is from midnight to midnight, also when it has 23 hours. */
function grid(from: number, to: number, ms: number): number[] {
  const out: number[] = []
  const first = Math.floor((from - behind(from)) / ms) * ms
  // (clocks are changed by whole or half hours: shorter bars go on as they are)
  if ((HOUR / 2) % ms === 0) for (let at = first + behind(from); at < to && out.length < BARS; at += ms) out.push(at)
  else for (let local = first; out.length < BARS; local += ms) {
    const at = shown(local)
    if (at >= to) break
    // (an hour the clocks jumped over is no bar of its own, and a day neither)
    if (!out.length || at > out.at(-1)!) out.push(at)
  }
  return out
}

/** How long before a time the one is that it is compared with. In days they are those of the calendar: nine o'clock stays nine o'clock. */
export type Ago = { days: number } | { ms: number }
export function before(at: number, ago: Ago): number {
  if ('ms' in ago) return at - ago.ms
  const d = new Date(at)
  d.setDate(d.getDate() - ago.days)
  return d.getTime()
}
/** The same, where bars begin: a day there has always 24 hours. */
export const agoMs = (ago: Ago) => ('ms' in ago ? ago.ms : ago.days * DAY)

/** What stood at the same place in the time before, for each bar. */
export function beside<T extends { key: number }>(times: number[], old: T[], ms: number, ago: Ago): (T | undefined)[] {
  const sorted = [...old].sort((a, b) => a.key - b.key)
  let i = 0
  return times.map(t => {
    const then = before(t, ago)
    while (i < sorted.length && sorted[i]!.key <= then - ms / 2) i++
    const b = sorted[i]
    return b && b.key < then + ms / 2 ? b : undefined
  })
}

const BARS = 2000

/** Every bar from `from` to `to`, also those without documents. None that the database gave is ever left out, whatever this page thinks of the clocks. */
export function fill(counts: Map<number, number>, from: number, to: number, ms: number): { at: number; n: number }[] {
  const given = [...counts.keys()].sort((a, b) => a - b)
  let i = 0
  const empty = grid(from, to, ms).filter(at => {
    while (i < given.length && given[i]! <= at - ms / 2) i++
    return !(i < given.length && given[i]! < at + ms / 2)
  })
  return [...given, ...empty].sort((a, b) => a - b).map(at => ({ at, n: counts.get(at) ?? 0 }))
}

/** The end of a bar: where the next one begins, which is not always `ms` later. */
export const endOf = (times: number[], i: number, ms: number) => times[i + 1] ?? times[i]! + ms

const two = (n: number) => String(n).padStart(2, '0')
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']

/** A moment in the time zone of the reader: "1 Jan 09:56:29.250", with the year when it is another one. */
export function moment(ms: number, unit = 1, now = Date.now()): string {
  const d = new Date(ms)
  if (Number.isNaN(d.getTime())) return String(ms)
  const year = d.getFullYear() === new Date(now).getFullYear() ? '' : ` ${d.getFullYear()}`
  const day = `${d.getDate()} ${MONTHS[d.getMonth()]}${year}`
  if (unit >= DAY) return day
  const minutes = `${day} ${two(d.getHours())}:${two(d.getMinutes())}`
  if (unit >= MINUTE) return minutes
  const seconds = `${minutes}:${two(d.getSeconds())}`
  return unit >= SECOND ? seconds : `${seconds}.${String(d.getMilliseconds()).padStart(3, '0')}`
}

/** The day only where it begins. */
function tick(ms: number, unit: number): string {
  const d = new Date(ms)
  if (unit >= 300 * DAY) return String(d.getFullYear())
  if (unit >= DAY || (d.getHours() === 0 && d.getMinutes() === 0 && d.getSeconds() === 0 && unit >= SECOND)) return `${d.getDate()} ${MONTHS[d.getMonth()]}`
  const text = `${two(d.getHours())}:${two(d.getMinutes())}`
  return unit >= MINUTE ? text : `${text}:${two(d.getSeconds())}`
}

/**
 * What is written below bars of `unit`, by the number of the bar, with at least `every` bars from one to the next.
 * Bars shorter than a day are named at round hours, so that midnight, where the day is written, is always among them; over many days only at midnight.
 */
export function names(times: number[], unit: number, every: number): Map<number, string> {
  const out = new Map<number, string>()
  if (unit >= DAY) {
    times.forEach((t, i) => { if (i % every === 0) out.set(i, tick(t, unit)) })
    return out
  }
  const least = every * unit
  const apart = STEPS.find(s => s >= least && s < DAY && s % unit === 0) ?? Math.ceil(least / DAY) * DAY
  const part = (t: number) => Math.floor((t - behind(t)) / apart)
  times.forEach((t, i) => {
    if (i ? part(t) !== part(times[i - 1]!) : (t - behind(t)) % apart === 0) out.set(i, tick(t, apart >= DAY ? DAY : unit))
  })
  // (too few bars for a round one)
  if (!out.size && times.length) out.set(0, tick(times[0]!, unit))
  return out
}

/** Marks for an axis of moments: whole minutes, hours or days, from before the first moment to after the last. */
export function timeTicks(low: number, high: number): number[] {
  const ms = Math.max(SECOND, step(low, high, 4))
  return grid(low, high + ms + 1, ms)
}

/** What `<input type="datetime-local">` takes. */
export function toInput(ms: number): string {
  const d = new Date(ms)
  return `${String(d.getFullYear()).padStart(4, '0')}-${two(d.getMonth() + 1)}-${two(d.getDate())}T${two(d.getHours())}:${two(d.getMinutes())}:${two(d.getSeconds())}`
}

export function rangeName(r: Range): string {
  if (!('last' in r)) return `${moment(r.from, SECOND)} – ${moment(r.to, SECOND)}`
  return `Last ${PRESETS.find(([, ms]) => ms === r.last)?.[0] ?? stepName(r.last)}`
}
