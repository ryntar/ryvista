// What a person does when a new version is there. scripts/updates.py starts it and reads the titles.
(async () => {
  const wait = ms => new Promise(r => setTimeout(r, ms))
  const say = async text => { document.title = `check ${text}`; await wait(200) }
  const button = text => [...document.querySelectorAll('button')].find(b => b.innerText.trim().startsWith(text))
  const asked = async () => (await fetch('/api/updates')).json()
  // (the page gives itself a title when it is there, and would write over what is said before)
  while (!document.querySelector('form')) await wait(50)
  await wait(500)
  for (let i = 0; i < 300; i++) {
    const now = await asked()
    if (now.note) { await say(`note ${now.note}; button ${!!button('Restart to update')}`); return }
    if (now.ready && button('Restart to update')) {
      await say(`ready ${now.ready}`)
      if ('WHAT' === 'press') { button('Restart to update').click(); await wait(100); await say(`pressed ${button('Restarting')?.disabled}`); await wait(5000); await say(`still here: ${document.querySelector('.update-error')?.innerText}`) }
      if ('WHAT' === 'quit') await say('quit')
      return
    }
    await wait(100)
  }
  await say(`note nothing came; the page shows: ${document.body.innerText.slice(0, 300)}`)
})()
