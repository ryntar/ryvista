import { show, valuesOf, wholeOf } from './fields.ts'
import { timeOf, type Hit } from './live.ts'

/** A cell. Text that a spreadsheet would run as a formula gets an apostrophe in front; a bare name as @timestamp runs nothing. */
export function cell(values: unknown[]): string {
  let text = values.map(show).join(', ')
  if (values.some(v => typeof v === 'string') && /^[=+\-@\t\r]/.test(text) && !/^@\w+$/.test(text)) text = `'${text}`
  return /[",\r\n]/.test(text) ? `"${text.replaceAll('"', '""')}"` : text
}

export function row(h: Hit, time: string, columns: string[]): string {
  const at = time ? [new Date(timeOf(h)).toISOString()] : []
  return [...at, ...columns.map(c => cell(valuesOf(wholeOf(h), c)))].join(',')
}

export const head = (time: string, columns: string[]) => [...(time ? [time] : []), ...columns].map(c => cell([c])).join(',')
