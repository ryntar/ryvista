import type { ComponentChildren } from 'preact'

/** Text with a little Markdown: headings, lists, **bold**, *italic*, `code` and links. Anything else stays as it is written. */
export function Text({ text }: { text: string }) {
  const out: ComponentChildren[] = []
  let list: ComponentChildren[] = []
  let lines: ComponentChildren[] = []
  const end = () => {
    if (list.length) out.push(<ul>{list}</ul>)
    if (lines.length) out.push(<p>{lines}</p>)
    list = []
    lines = []
  }
  for (const line of text.split('\n')) {
    const title = /^(#{1,3})\s+(.+)$/.exec(line)
    const item = /^\s*[-*]\s+(.+)$/.exec(line)
    if (title) { end(); const H = `h${title[1]!.length + 2}` as 'h3'; out.push(<H>{inline(title[2]!)}</H>) }
    else if (item) { if (lines.length) end(); list.push(<li>{inline(item[1]!)}</li>) }
    else if (!line.trim()) end()
    else { if (list.length) end(); if (lines.length) lines.push(<br />); lines.push(...inline(line)) }
  }
  end()
  return <div class="words">{out}</div>
}

const PARTS = /\*\*([^*]+)\*\*|\*([^*\s][^*]*)\*|`([^`]+)`|\[([^[\]]+)\]\((https?:\/\/[^\s)]+|#[^\s)]*)\)/g

function inline(text: string): ComponentChildren[] {
  const out: ComponentChildren[] = []
  let from = 0
  for (const m of text.matchAll(PARTS)) {
    out.push(text.slice(from, m.index))
    from = m.index + m[0].length
    // (a link within this page is another view: a dashboard can lead to the next one)
    out.push(m[1] ? <b>{m[1]}</b> : m[2] ? <i>{m[2]}</i> : m[3] ? <code>{m[3]}</code>
      : m[5]!.startsWith('#') ? <a href={m[5]}>{m[4]}</a> : <a href={m[5]} target="_blank" rel="noreferrer">{m[4]}</a>)
  }
  out.push(text.slice(from))
  return out
}
