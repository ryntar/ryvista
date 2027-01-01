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

/** Every bar from `from` to `to`, also those without documents. `first` is the start of any bar the database gave. */
export function fill(counts: Map<number, number>, from: number, to: number, ms: number): { at: number; n: number }[] {
  const any = counts.keys().next().value ?? Math.floor(from / ms) * ms
  let at = any - Math.ceil((any - from) / ms) * ms
  const out: { at: number; n: number }[] = []
  for (; at < to && out.length < 2000; at += ms) out.push({ at, n: counts.get(at) ?? 0 })
  return out
}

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

/** For an axis: the day only where it begins. */
export function tick(ms: number, unit: number): string {
  const d = new Date(ms)
  if (unit >= 300 * DAY) return String(d.getFullYear())
  if (unit >= DAY || (d.getHours() === 0 && d.getMinutes() === 0 && d.getSeconds() === 0 && unit >= SECOND)) return `${d.getDate()} ${MONTHS[d.getMonth()]}`
  const text = `${two(d.getHours())}:${two(d.getMinutes())}`
  return unit >= MINUTE ? text : `${text}:${two(d.getSeconds())}`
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
