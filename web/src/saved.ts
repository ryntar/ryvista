import { api } from './api.ts'

/** Views people gave a name. A browser keeps them itself, the desktop program in a file of its own: nothing goes into the database. */
export type Saved = { name: string; view: string }
const KEY = 'ryvista.saved'
/** Those of the desktop program. Its page may be at another port the next time, and what a browser keeps belongs to one. */
let own: Saved[] | null = null

function here(): Saved[] {
  try {
    const all = JSON.parse(localStorage.getItem(KEY) ?? '[]') as Saved[]
    return Array.isArray(all) ? all.filter(s => typeof s?.name === 'string' && typeof s.view === 'string' && s.view.startsWith('#')) : []
  } catch { return [] }
}

/** `kept`: what is in the file of the program. Nothing: it never kept any, and takes those from before there was one. */
export function useFile(kept: Saved[] | null) {
  own = kept ?? here()
  if (!kept && own.length) void api.putSaved(own).catch(() => {})
}

export const saved = (): Saved[] => own ?? here()

async function put(all: Saved[]) {
  if (own) { await api.putSaved(all); own = all; return }
  try { localStorage.setItem(KEY, JSON.stringify(all)) } catch { throw new Error('This browser does not let pages keep anything') }
}

/** The same name takes the place of the one before. */
export const save = (...some: Saved[]) => put([...saved().filter(x => !some.some(s => s.name === x.name)), ...some].sort((a, b) => a.name.localeCompare(b.name)))
export const forget = (name: string) => put(saved().filter(x => x.name !== name))
