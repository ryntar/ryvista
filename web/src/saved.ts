/** Views people gave a name. They stay in this browser: Ryvista writes nothing into the database. */
export type Saved = { name: string; view: string }
const KEY = 'ryvista.saved'

export function saved(): Saved[] {
  try {
    const all = JSON.parse(localStorage.getItem(KEY) ?? '[]') as Saved[]
    return Array.isArray(all) ? all.filter(s => typeof s?.name === 'string' && typeof s.view === 'string' && s.view.startsWith('#')) : []
  } catch { return [] }
}

function put(all: Saved[]): boolean {
  try { localStorage.setItem(KEY, JSON.stringify(all)); return true } catch { return false }
}

/** The same name takes the place of the one before. */
export const save = (s: Saved) => put([...saved().filter(x => x.name !== s.name), s].sort((a, b) => a.name.localeCompare(b.name)))
export const forget = (name: string) => put(saved().filter(x => x.name !== name))
