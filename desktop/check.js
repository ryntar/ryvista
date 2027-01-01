// What a person does in the window, step by step. scripts/desktop.py starts it and reads the titles.
(async () => {
  const wait = ms => new Promise(r => setTimeout(r, ms))
  const say = text => { document.title = `check ${text}` }
  const until = async (what, f) => {
    for (let i = 0; i < 100; i++) { const x = f(); if (x) return x; await wait(100) }
    throw new Error(`no ${what}; the page shows: ${document.body.innerText.slice(0, 300)}`)
  }
  const button = text => [...document.querySelectorAll('button')].find(b => b.innerText.trim().startsWith(text))
  const fill = (el, text) => { el.value = text; el.dispatchEvent(new Event('input', { bubbles: true })) }
  const stage = localStorage.getItem('check') ?? 'first'
  try {
    if (stage === 'first') {
      localStorage.setItem('check', 'again')
      fill(await until('form', () => document.querySelector('input[name=url]')), 'DATABASE')
      fill(document.querySelector('input[name=name]'), 'mine')
      button('Add').click()
      await until('list of indices', () => button('logs'))
      button('logs').click()
      await until('documents', () => document.querySelector('.docs tbody tr'))
      say(`rows ${document.querySelectorAll('.docs tbody tr').length} clipboard ${!!navigator.clipboard} secure ${isSecureContext}`)
      await wait(200)
      for (const kind of ['CSV', 'JSON']) {
        button('Save as a file').click()
        ;(await until('choice of files', () => button(kind))).click()
        await wait(100)
        await until('file', () => document.querySelector('.status').innerText.includes(`.${kind === 'CSV' ? 'csv' : 'ndjson'}`))
      }
      ;[...document.querySelectorAll('.status button')].find(b => b.innerText.trim() === 'Alert').click()
      fill(await until('form of the alert', () => document.querySelector('.panel-form input[type=number]')), '-1')
      fill([...document.querySelectorAll('.panel-form input[type=text]')].at(-1), 'check alert')
      await wait(50)
      button('Watch this').click()
      await until('alert that rings', () => document.querySelector('.is-ringing'))
      button('Log files').click()
      ;(await until('offer to follow', () => button('Follow a log file'))).click()
      fill(await until('form of the file', () => document.querySelector('.follow input[type=text]')), 'LOGFILE')
      await until('first lines', () => document.querySelector('.preview dl'))
      button('Follow this file').click()
      await until('lines of the file', () => document.querySelector('.alert-list')?.innerText.includes('2 documents'))
      button('Dashboard').click()
      ;(await until('suggestion', () => button('Suggest panels'))).click()
      await until('number', () => document.querySelector('.big'))
      say(`panels ${document.querySelectorAll('.panel-box').length}`)
      await wait(200)
      document.querySelector('[aria-label=Back]').click()
      await until('empty dashboard', () => button('Suggest panels'))
      document.querySelector('[aria-label=Forward]').click()
      await until('panels', () => document.querySelector('.panel-box'))
      // (the first page load of a new start has no view in its address)
      location.href = '/'
    } else {
      await until('dashboard as it was', () => document.querySelector('.panel-box'))
      button('Databases').click()
      await until('list of databases', () => document.querySelector('dialog .pick'))
      // (on a Mac the window goes, and the program stays and watches)
      if (/Mac/.test(navigator.userAgent)) { say('close'); await wait(700) }
      say('end')
    }
  } catch (e) { say(`failed: ${e.message}`) }
})()
