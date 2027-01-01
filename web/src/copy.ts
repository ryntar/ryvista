/** Copies a text, and says what came of it. Only pages of https and of this computer have a clipboard: elsewhere the text is selected and copied as by hand. */
export async function copy(text: string): Promise<string> {
  const good = 'Copied'
  try {
    if (navigator.clipboard) { await navigator.clipboard.writeText(text); return good }
  } catch { /* not allowed: the other way may be */ }
  const area = document.createElement('textarea')
  area.value = text
  area.className = 'hidden'
  // (beside an open dialog nothing can be selected)
  ;(document.querySelector('dialog[open]') ?? document.body).append(area)
  area.select()
  let done = false
  try { done = document.execCommand('copy') } catch { /* told below */ }
  area.remove()
  return done ? good : 'Could not copy: select the text'
}
