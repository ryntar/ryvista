import { parse } from './json.ts'

export type Request = { method: string; path: string; body: unknown; /** The lines it stands on, from 0. */ first: number; last: number }
const START = /^\s*(GET|POST|PUT|DELETE|HEAD|PATCH)\s+(\S.*)$/i

/** The request the cursor is in: its first line says what is asked, the lines up to the next one are its body. */
export function requestAt(text: string, line: number): Request | string {
  const lines = text.split('\n')
  let first = Math.min(line, lines.length - 1)
  while (first >= 0 && !START.test(lines[first]!)) first--
  if (first < 0) first = lines.findIndex(l => START.test(l))
  if (first < 0) return 'Begin with a line such as GET logs-*/_search'
  let end = lines.findIndex((l, i) => i > first && START.test(l))
  if (end < 0) end = lines.length
  const [, method, path] = START.exec(lines[first]!)!
  const rest = lines.slice(first + 1, end).filter(l => !/^\s*(#|\/\/)/.test(l)).join('\n').trim()
  let last = end - 1
  while (last > first && !lines[last]!.trim()) last--
  try {
    return { method: method!.toUpperCase(), path: path!.trim(), body: rest ? parse(rest) : null, first, last }
  } catch (e) {
    return `The body is not JSON yet: ${(e as Error).message}`
  }
}
