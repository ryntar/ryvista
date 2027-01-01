/** A message and its time. */
export type Line = { text: string; at: number | null }
export type Pattern = { text: string; count: number; example: string; times: number[] }

/** What changes from one message to the next. */
export const ANY = '*'
/** Words of a message that are looked at; the rest of a long one says little about its kind. */
const WORDS = 30
/** So many different words in one place are a name or a value, and fewer are different kinds of messages. */
const MANY = 4

// (a word as the database divides text into them: so what stays of it is found again)
const PART = /[\p{L}\p{N}_]+(?:[.'’:,][\p{L}\p{N}_]+)*/gu

/** A word without what is counted, measured or made up in it: "worker-3" is "worker-*", and "[10.0.0.1:80]" is "[*]". */
export const plain = (word: string) => word.replace(PART, p => (/\d/.test(p) ? ANY : p)).replace(/\*(?:[-:/.,+=@T]*\*)+/g, ANY)

/** Messages that say the same with other values, the most frequent first. */
export function patterns(lines: Line[]): Pattern[] {
  type Group = { words: string[]; lines: Line[] }
  let groups = new Map<string, Group>()
  const put = (to: Map<string, Group>, words: string[], all: Line[]) => {
    const key = words.join(' ')
    const g = to.get(key)
    if (g) for (const l of all) g.lines.push(l); else to.set(key, { words, lines: [...all] })
  }
  for (const l of lines) {
    const words = l.text.trim().split('\n', 1)[0]!.split(/\s+/).slice(0, WORDS + 1).map(plain)
    if (words.length > WORDS) words[WORDS] = ANY
    put(groups, words, [l])
  }
  const fixed = (words: string[]) => words.filter(w => w !== ANY).length
  // names and other words without digits: a place where everything else is the same, and this is different each time
  for (let at = 0; at < WORDS; at++) {
    const alike = new Map<string, Group[]>()
    for (const g of groups.values()) {
      if (g.words.length <= at || g.words.length < 2) continue
      const key = g.words.map((w, i) => (i === at ? '' : w)).join(' ')
      const all = alike.get(key)
      if (all) all.push(g); else alike.set(key, [g])
    }
    for (const all of alike.values()) {
      const words = all[0]!.words.map((w, i) => (i === at ? ANY : w))
      if (all.length < MANY || fixed(words) * 2 < words.length) continue
      for (const g of all) groups.delete(g.words.join(' '))
      put(groups, words, all.flatMap(g => g.lines))
    }
  }
  const out = new Map<string, Group>()
  for (const g of groups.values()) put(out, g.words.filter((w, i) => w !== ANY || g.words[i - 1] !== ANY), g.lines)
  groups = out
  return [...groups.values()].map(g => ({ text: g.words.join(' '), count: g.lines.length, example: g.lines[0]!.text, times: g.lines.flatMap(l => (l.at === null ? [] : [l.at])) }))
    .sort((a, b) => b.count - a.count || (a.text < b.text ? -1 : 1))
}

/** The field the messages are in, of the names there are. */
export function messageField(fields: { name: string; type: string }[]): string {
  const texts = fields.filter(f => /^(text|match_only_text|keyword|wildcard)$/.test(f.type)).map(f => f.name)
  const usual = ['message', 'msg', 'log', 'event.original', 'body', 'body.text', 'error.message', 'text']
  return usual.find(u => texts.includes(u)) ?? fields.find(f => /text$/.test(f.type) && f.type !== 'keyword')?.name ?? texts[0] ?? ''
}

/** How many of them were in each part of the time. */
export function spark(times: number[], from: number, to: number, parts: number): number[] {
  const out = Array<number>(parts).fill(0)
  for (const t of times) if (t >= from && t < to) out[Math.floor(((t - from) / (to - from)) * parts)]!++
  return out
}

type Drawn = { fields?: Record<string, unknown[]> }
export const linesOf = (hits: Drawn[], field: string, time: string): Line[] => hits.flatMap(h => {
  const text = h.fields?.[field]?.[0]
  const at = Number(h.fields?.[time]?.[0] ?? NaN)
  return typeof text === 'string' && text.trim() ? [{ text, at: Number.isNaN(at) ? null : at }] : []
})
