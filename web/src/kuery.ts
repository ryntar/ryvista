/**
 * A question of Kibana, where its language is known, in words that mean the same here. Ryvista finds out the language from
 * the text, and has no switch: so what is ambiguous has to be written out.
 */
export type Asking = {
  /** In the language of Kibana, or nothing where it cannot be said in it. */
  ours: string | null
  /** In the language of the database. */
  lucene: string | null
}

/** Letters, and which of them are stars that stand for anything. */
type Word = { letters: string[]; stars: Set<number>; quoted: boolean; bare: string }
type Token = Word | '(' | ')' | '{' | '}' | ':' | '<' | '<=' | '>' | '>='
type Tree =
  | { is: 'and' | 'or'; all: Tree[] }
  | { is: 'not'; one: Tree }
  /** `field`: nothing within the values of another one, or for words that are looked for everywhere. */
  | { is: 'words'; field: Word | null; words: Word[] }
  | { is: 'than'; field: Word; how: string; value: Word }
  | { is: 'values' | 'nested'; field: Word; one: Tree }

function tokens(text: string): Token[] | null {
  const out: Token[] = []
  for (let i = 0; i < text.length;) {
    const c = text[i]!
    if (/\s/.test(c)) { i++; continue }
    if ('(){}:'.includes(c)) { out.push(c as Token); i++; continue }
    if (c === '<' || c === '>') { const equal = text[i + 1] === '='; out.push((equal ? `${c}=` : c) as Token); i += equal ? 2 : 1; continue }
    const w: Word = { letters: [], stars: new Set(), quoted: c === '"', bare: '' }
    const begin = i
    if (w.quoted) i++
    for (;; i++) {
      const c = text[i]
      if (c === undefined) { if (w.quoted) return null; break }
      if (w.quoted ? c === '"' : /[\s():<>"{}]/.test(c)) break
      if (c === '\\') { if (text[++i] === undefined) return null }
      else if (c === '*' && !w.quoted) w.stars.add(w.letters.length)
      w.letters.push(text[i]!)
    }
    if (w.quoted) i++
    else w.bare = text.slice(begin, i).toLowerCase()
    out.push(w)
  }
  return out
}

const isWord = (t: Token | undefined): t is Word => typeof t === 'object'

/** What a text asks for, or nothing when Kibana could not read it either. */
function read(text: string): Tree | null {
  const t = tokens(text)
  if (!t) return null
  let at = 0
  let deep = 0
  const fail = (): never => { throw new Error('no question') }
  const key = (word: string) => { const x = t[at]; return isWord(x) && x.bare === word }
  const eat = (x: string) => (t[at] === x || key(x)) && !!++at
  const inside = (f: () => Tree): Tree => { if (++deep > 40) fail(); const out = f(); deep--; return out }
  const several = (is: 'and' | 'or', part: () => Tree): Tree => {
    const all = [part()]
    while (eat(is)) all.push(part())
    return all.length > 1 ? { is, all } : all[0]!
  }
  const words = (): Word[] => {
    const out: Word[] = []
    for (let x = t[at]; isWord(x) && !['and', 'or', 'not'].includes(x.bare); x = t[++at]) {
      // (what is in quotes stands alone)
      if (out.length && (x.quoted || out[0]!.quoted)) fail()
      out.push(x)
    }
    return out.length ? out : fail()
  }
  const any = (one: () => Tree): Tree => inside(() => several('or', () => several('and', one)))
  const not = (one: () => Tree): Tree => (eat('not') ? inside(() => ({ is: 'not', one: not(one) })) : one())
  const value = (): Tree => not(() => {
    if (!eat('(')) return { is: 'words', field: null, words: words() }
    const v = any(value)
    return eat(')') ? v : fail()
  })
  const one = (): Tree => not(() => {
    if (eat('(')) { const q = any(one); return eat(')') ? q : fail() }
    const field = t[at]
    const next = t[at + 1]
    if (!isWord(field) || next === undefined || isWord(next) || '(){}'.includes(next)) return { is: 'words', field: null, words: words() }
    at += 2
    if (next !== ':') { const v = words(); return v.length === 1 ? { is: 'than', field, how: next, value: v[0]! } : fail() }
    if (eat('{')) { const q = any(one); return eat('}') ? { is: 'nested', field, one: q } : fail() }
    if (eat('(')) { const v = any(value); return eat(')') ? { is: 'values', field, one: v } : fail() }
    return { is: 'words', field, words: words() }
  })
  try {
    const q = any(one)
    return at === t.length ? q : null
  } catch { return null }
}

/** One word, with a sign before each letter that has a meaning in either language. */
function word(w: Word, lucene: boolean, name = false): string {
  const text = w.letters.join('')
  if (!name && (w.quoted || (!w.stars.size && /[<>\s]/.test(text)) || !text)) return `"${text.replace(/[\\"]/g, '\\$&')}"`
  if (/^(and|or|not)$/i.test(text)) return `\\${text}`
  return w.letters.map((c, i) => {
    if (w.stars.has(i)) return name && lucene ? '\\*' : '*'
    return /[\\():"<>{}[\]^~!&|=/*?\s]/.test(c) || (!i && /[-+,]/.test(c)) ? `\\${c}` : c
  }).join('')
}

const isStar = (w: Word) => w.letters.length === 1 && w.stars.size === 1

/** `alone`: nothing stands around it. Nothing: it cannot be said in this language. */
function say(t: Tree, lucene: boolean, alone = true): string | null {
  const [and, or, no] = lucene ? ['AND', 'OR', 'NOT'] : ['and', 'or', 'not']
  const around = (s: string) => (alone ? s : `(${s})`)
  switch (t.is) {
    case 'and': case 'or': {
      const all = t.all.map(x => say(x, lucene, false))
      return all.includes(null) ? null : around(all.join(` ${t.is === 'and' ? and : or} `))
    }
    case 'not': {
      const one = say(t.one, lucene, false)
      // (only before a field, or a bracket, a small `not` is more than a word)
      return one && `${no} ${/^[\p{L}_@][^\s"]*: /u.test(one) || one.startsWith('(') ? one : `(${one})`}`
    }
    case 'words': {
      const field = t.field ? `${word(t.field, lucene, true)}: ` : ''
      // (in Kibana one of several words is enough)
      const all = t.words.map(w => word(w, lucene))
      if (t.words.length > 1) return field || !alone ? `${field}(${all.join(` ${or} `)})` : all.join(` ${or} `)
      return t.field && isStar(t.field) && !isStar(t.words[0]!) ? null : `${field}${all[0]}`
    }
    case 'than': {
      if (t.value.stars.size || t.field.stars.size) return null
      const v = word(t.value, lucene)
      return lucene ? `${word(t.field, true, true)}:${t.how}${v}` : `${word(t.field, false, true)} ${t.how} ${v}`
    }
    case 'values': {
      const one = say(t.one, lucene, true)
      return one && `${word(t.field, lucene, true)}: (${one})`
    }
    case 'nested': {
      const one = lucene ? null : say(t.one, false, true)
      return one && `${word(t.field, false, true)}: { ${one} }`
    }
  }
}

/** A question in the language of Kibana. Nothing: it is none. */
export function fromKuery(text: string): Asking | null {
  if (/^[\s*]*$/.test(text)) return { ours: '', lucene: '' }
  const t = read(text)
  const out = t && { ours: say(t, false), lucene: say(t, true) }
  return out && (out.ours !== null || out.lucene !== null) ? out : null
}

/** One in the language of the database. Small `and`, `or` and `not` are words there, and no more than that. */
export function fromLucene(text: string): Asking {
  const q = text.trim()
  if (q === '*') return { ours: '', lucene: '' }
  const lucene = q.replace(/"(?:\\.|[^"\\])*"|\\.|(?<![^\s(:])(?:and|or|not)(?![^\s)])/gs, x => (/^(and|or|not)$/.test(x) ? `\\${x}` : x))
  return { ours: q ? null : '', lucene }
}

/** Several questions that are all meant. Nothing: they are in two languages, and none of them can say it all. */
export function together(asked: Asking[]): Asking | null {
  const all = asked.filter((a, i) => (a.ours ?? a.lucene) !== '' && asked.findIndex(b => b.ours === a.ours && b.lucene === a.lucene) === i)
  if (all.length < 2) return all[0] ?? { ours: '', lucene: '' }
  const join = (texts: (string | null)[], and: string) => (texts.includes(null) ? null : texts.map(t => `(${t})`).join(` ${and} `))
  const out = { ours: join(all.map(a => a.ours), 'and'), lucene: join(all.map(a => a.lucene), 'AND') }
  return out.ours === null && out.lucene === null ? null : out
}

export const textOf = (a: Asking) => a.ours ?? a.lucene ?? ''
