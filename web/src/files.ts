import { api } from './api.ts'

/** (thirty indices beside each other are longer than the name of a file may be) */
export const fileName = (index: string, end: string) => `${index.replace(/[^\w.-]+/g, '_').slice(0, 100).replace(/^[.]+|[-_.]+$/g, '') || 'documents'}.${end}`

/** Saves a file, and says where when that is known: the desktop program does it itself, a browser has its own way. */
export async function saveFile(desktop: boolean, name: string, data: Blob): Promise<string> {
  if (desktop) return ` in ${await api.file(name, data)}`
  const a = document.createElement('a')
  a.href = URL.createObjectURL(data)
  a.download = name
  a.click()
  setTimeout(() => URL.revokeObjectURL(a.href), 60_000)
  return ''
}
