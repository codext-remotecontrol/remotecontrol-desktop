import { chromium } from 'playwright'
import { mkdirSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const out = resolve(process.env.OUT ?? resolve(here, '../../../docs/screenshots'))
const base = process.env.BASE ?? 'http://localhost:5180/'
const only = process.argv.slice(2)
// Captured from real sessions with the synthetic test host (examples/test_host.rs); only replaced when named.
const real = new Set(['session-connected', 'session-stats', 'session-files', 'session-remote-files', 'session-chat', 'session-disconnected'])
mkdirSync(out, { recursive: true })

const browser = await chromium.launch({ channel: process.env.PW_CHANNEL ?? 'chrome' })

async function shot(name, { url, width = 900, height = 600, wait = 900, run, transparent = false, scheme = 'light' }) {
  if (only.length ? !only.includes(name) : real.has(name)) return
  const ctx = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: 2, colorScheme: scheme })
  const page = await ctx.newPage()
  const errors = []
  page.on('pageerror', (e) => errors.push(e.message))
  page.on('console', (m) => m.type() === 'error' && !m.text().includes('404') && errors.push(m.text()))
  await page.goto(base + url)
  await page.waitForTimeout(wait)
  if (run) await run(page)
  await page.screenshot({ path: `${out}/${name}.png`, omitBackground: transparent })
  if (errors.length) console.warn(`${name}: ${errors.join(' | ')}`)
  console.log(`saved ${name}.png`)
  await ctx.close()
}

const revealOtp = async (page) => {
  await page.getByRole('button', { name: /Show password|Passwort anzeigen/ }).click()
  await page.mouse.move(5, 590)
  await page.waitForTimeout(300)
}

const revealToolbar = async (page) => {
  await page.mouse.move(640, 3)
  await page.waitForTimeout(150)
  await page.mouse.move(420, 30)
  await page.waitForTimeout(500)
}

const mock = (page) => `window.__rcMock`

await shot('main-light', { url: '?mock=instant,light', run: revealOtp })
await shot('connect-phone', {
  url: '?mock=instant,light',
  run: async (page) => {
    await page.getByRole('button', { name: 'Connect a phone' }).click()
    await page.waitForTimeout(500)
  },
})
await shot('main-dark', { url: '?mock=instant,dark', scheme: 'dark', run: revealOtp })
await shot('main-permissions', { url: '?mock=instant,light,permissions', run: revealOtp })
await shot('main-permissions-german', { url: '?mock=instant,light,permissions&lang=de', run: revealOtp })
await shot('main-update', { url: '?mock=instant,light,update', wait: 1500, run: revealOtp })
await shot('main-german', { url: '?mock=instant,light&lang=de', run: revealOtp })
await shot('main-empty', { url: '?mock=instant,light,empty', run: revealOtp })
await shot('main-history', { url: '?mock=instant,light&view=history', run: revealOtp })
await shot('main-groups', { url: '?mock=instant,light', run: revealOtp })
await shot('device-move-to-group', {
  url: '?mock=instant,light',
  run: async (page) => {
    await revealOtp(page)
    await page
      .locator('[data-device-row]', { hasText: 'Design MacBook' })
      .click({ button: 'right', position: { x: 260, y: 30 } })
    await page.getByRole('menuitem', { name: 'Move to group…' }).click()
    await page.waitForTimeout(500)
  },
})
await shot('connect-error', {
  url: '?mock=offline,light',
  wait: 1400,
  run: async (page) => {
    await page.locator('#partner-id').fill('318204576')
    await page.getByRole('button', { name: 'Connect', exact: true }).first().click()
    await page.waitForTimeout(500)
  },
})
await shot('device-menu', {
  url: '?mock=instant,light',
  run: async (page) => {
    await page.locator('[data-device-row]').first().click({ button: 'right' })
    await page.waitForTimeout(400)
  },
})
await shot('device-menu-wake', {
  url: '?mock=instant,light',
  run: async (page) => {
    await page.locator('[data-device-row]', { hasText: "Mom's Laptop" }).hover()
    await page.getByRole('button', { name: "More actions for Mom's Laptop" }).click()
    await page.waitForTimeout(400)
  },
})
for (const tab of ['general', 'security', 'connection', 'about']) {
  await shot(`settings-${tab}`, { url: `?mock=instant,light&settings=${tab}`, wait: 1000 })
}
await shot('settings-two-factor', { url: '?mock=instant,light,unattended,2fa&settings=security', wait: 1000 })
await shot('settings-approved-devices', {
  url: '?mock=instant,light,unattended,2fa&settings=security',
  height: 900,
  wait: 1000,
  run: async (page) => {
    await page.mouse.move(540, 500)
    await page.mouse.wheel(0, 480)
    await page.waitForTimeout(500)
  },
})
await shot('two-factor-setup', {
  url: '?mock=instant,light,unattended&settings=security',
  height: 720,
  wait: 1000,
  run: async (page) => {
    await page.getByRole('button', { name: 'Set up…' }).click()
    await page.waitForTimeout(500)
    await page.getByRole('textbox', { name: '6-digit code' }).fill('482')
    await page.waitForTimeout(200)
  },
})
await shot('settings-security-dark', { url: '?mock=instant,dark&settings=security', scheme: 'dark', wait: 1000 })

for (const [suffix, look, lang] of [
  ['', 'light', 'en'],
  ['-dark', 'dark', 'en'],
  ['-german', 'light', 'de'],
]) {
  const page = (query) => ({ url: `?mock=instant,${look},awake&lang=${lang}&settings=general${query}`, scheme: look })
  await shot(`settings-prevent-sleep${suffix}`, { ...page(''), wait: 1000 })
  await shot(`settings-prevent-sleep-battery${suffix}`, { ...page('&awake=low-battery'), wait: 1000 })
}
await shot('settings-prevent-sleep-prompt', {
  url: '?mock=instant,light&settings=general',
  wait: 1000,
  run: async (page) => {
    await page.getByRole('switch', { name: 'Prevent sleep' }).click()
    await page.waitForTimeout(300)
  },
})

// "Available before login": the setting, the suggestion in the main window and the way through the password dialog.
for (const [suffix, look, lang] of [
  ['', 'light', 'en'],
  ['-dark', 'dark', 'en'],
  ['-german', 'light', 'de'],
]) {
  const page = (flags, rest = '') => ({ url: `?mock=instant,${look},${flags}&lang=${lang}${rest}`, scheme: look })
  await shot(`settings-before-login-off${suffix}`, { ...page('filevault', '&settings=general'), wait: 1000 })
  await shot(`settings-before-login${suffix}`, { ...page('loginscreen,filevault', '&settings=general'), wait: 1000 })
  await shot(`main-before-login${suffix}`, { ...page('unattended'), run: revealOtp })
  await shot(`settings-before-login-password${suffix}`, {
    ...page('', '&settings=general'),
    wait: 1000,
    run: async (page) => {
      await page.getByRole('switch', { name: /Available before login|Schon vor der Anmeldung/ }).click()
      await page.waitForTimeout(500)
    },
  })
}
await shot('settings-before-login-waiting', {
  url: '?mock=instant,light,unattended&settings=general',
  wait: 1000,
  run: async (page) => {
    await page.getByRole('switch', { name: 'Available before login' }).click()
    await page.waitForTimeout(400)
  },
})
await shot('settings-before-login-unsupported', {
  url: '?mock=instant,light,loginscreen-unsupported&settings=general',
  wait: 1000,
})
await shot('settings-remove-password', {
  url: '?mock=instant,light,loginscreen&settings=security',
  wait: 1000,
  run: async (page) => {
    await page.getByRole('button', { name: 'Remove', exact: true }).click()
    await page.waitForTimeout(400)
  },
})

const session = { width: 1280, height: 800 }
await shot('session-connecting', { ...session, url: '?mock=instant#/session/demo-connecting', wait: 1200 })
await shot('session-awaiting-approval', { ...session, url: '?mock=instant#/session/demo-awaiting', wait: 1200 })
await shot('session-connected', { ...session, url: '?mock=instant#/session/demo', wait: 2600, run: revealToolbar })
await shot('session-stats', {
  ...session,
  url: '?mock=instant#/session/demo',
  wait: 2600,
  run: async (page) => {
    await revealToolbar(page)
    await page.getByRole('button', { name: 'Connection details' }).click()
    await page.waitForTimeout(400)
  },
})
await shot('session-files', {
  ...session,
  url: '?mock=instant#/session/demo',
  wait: 2400,
  run: async (page) => {
    await page.evaluate(`(() => {
      const s = ${mock()}.sessions.get('demo')
      s.command({ t: 'fetch-file', path: '/Users/anna/Documents/Contract Codext.pdf' })
      s.command({ t: 'send-files', paths: ['Product Video.mov', 'Brand Assets.zip', 'Notes.txt'] })
    })()`)
    await page.waitForTimeout(150)
    await revealToolbar(page)
    await page.getByRole('button', { name: 'Files' }).click()
    await page.waitForTimeout(900)
  },
})
await shot('session-remote-files', {
  ...session,
  url: '?mock=instant#/session/demo',
  wait: 2400,
  run: async (page) => {
    await revealToolbar(page)
    await page.getByRole('button', { name: 'Files' }).click()
    await page.waitForTimeout(300)
    await page.getByRole('button', { name: /Browse files/ }).click()
    await page.waitForTimeout(500)
    await page.getByRole('option', { name: /Documents/ }).dblclick()
    await page.waitForTimeout(500)
    await page.getByRole('option', { name: /Budget/ }).click()
    await page.waitForTimeout(200)
  },
})
await shot('session-chat', {
  ...session,
  url: '?mock=instant#/session/demo',
  wait: 2400,
  run: async (page) => {
    await revealToolbar(page)
    await page.getByRole('button', { name: 'Chat' }).click()
    await page.waitForTimeout(300)
    await page.getByRole('textbox', { name: 'Message' }).fill('Hi Anna, can you see my cursor?')
    await page.keyboard.press('Enter')
    await page.waitForTimeout(2000)
    await page.getByRole('textbox', { name: 'Message' }).fill('Great, I will update the driver now.')
    await page.keyboard.press('Enter')
    await page.waitForTimeout(400)
  },
})
await shot('session-keyboard', {
  ...session,
  url: '?mock=instant,&hostos=windows#/session/demo',
  wait: 2400,
  run: async (page) => {
    await revealToolbar(page)
    await page.getByRole('button', { name: 'Keyboard' }).click()
    await page.waitForTimeout(400)
  },
})
await shot('session-recording', {
  ...session,
  url: '?mock=instant#/session/demo',
  wait: 2400,
  run: async (page) => {
    await revealToolbar(page)
    await page.getByRole('button', { name: 'Start recording' }).click()
    await page.waitForFunction(`!!${mock()}.sessions.get('demo').recording`)
    await page.evaluate(`${mock()}.sessions.get('demo').recording.startedAt -= 42_000`)
    await page.mouse.move(300, 30)
    await page.waitForTimeout(1300)
    // The dot breathes; show it at full brightness.
    await page.evaluate(`document.getAnimations().forEach((a) => { a.currentTime = 1200; a.pause() })`)
  },
})
await shot('session-screenshot', {
  ...session,
  url: '?mock=instant#/session/demo',
  wait: 2400,
  run: async (page) => {
    await revealToolbar(page)
    await page.getByRole('button', { name: 'Take screenshot' }).click()
    await page.getByText('Screenshot saved').waitFor()
    await page.waitForTimeout(400)
  },
})
await shot('session-disconnected', {
  ...session,
  url: '?mock=instant#/session/demo',
  wait: 2400,
  run: async (page) => {
    await revealToolbar(page)
    await page.getByRole('button', { name: 'Disconnect' }).click()
    await page.mouse.move(640, 700)
    await page.waitForTimeout(700)
  },
})
await shot('session-actions', {
  ...session,
  url: '?mock=instant#/session/demo',
  wait: 2400,
  run: async (page) => {
    await revealToolbar(page)
    await page.getByRole('button', { name: 'Actions' }).click()
    await page.getByRole('menuitem', { name: 'Lock screen' }).hover()
    await page.waitForTimeout(400)
  },
})
await shot('session-restart-confirm', {
  ...session,
  url: '?mock=instant#/session/demo',
  wait: 2400,
  run: async (page) => {
    await revealToolbar(page)
    await page.getByRole('button', { name: 'Actions' }).click()
    await page.waitForTimeout(300)
    await page.getByRole('menuitem', { name: /Restart/ }).click()
    await page.waitForTimeout(500)
  },
})
await shot('session-restarting', {
  ...session,
  url: '?mock=instant#/session/demo',
  wait: 2400,
  run: async (page) => {
    await page.evaluate(`${mock()}.sessions.get('demo').command({ t: 'restart' })`)
    await page.mouse.move(640, 700)
    await page.waitForTimeout(1600)
  },
})
for (const [suffix, lang] of [
  ['', 'en'],
  ['-german', 'de'],
]) {
  await shot(`session-login-screen${suffix}`, {
    ...session,
    url: `?mock=instant,loginscreen-host&lang=${lang}#/session/demo`,
    wait: 2600,
    run: async (page) => {
      await page.mouse.move(640, 3)
      await page.waitForTimeout(300)
      await page.getByText(/^(Login screen|Anmeldebildschirm)$/).hover()
      await page.waitForTimeout(900)
    },
  })
  await shot(`session-switching${suffix}`, {
    ...session,
    url: `?mock=instant,loginscreen-host&lang=${lang}#/session/demo-switching`,
    wait: 3200,
  })
}
await shot('session-login-screen-actions', {
  ...session,
  url: '?mock=instant,loginscreen-host#/session/demo',
  wait: 2600,
  run: async (page) => {
    await revealToolbar(page)
    await page.getByRole('button', { name: 'Actions' }).click()
    await page.waitForTimeout(400)
  },
})
await shot('session-code', { ...session, url: '?mock=instant#/session/demo-code', wait: 1200 })
await shot('session-wrong-password', { ...session, url: '?mock=instant#/session/demo-wrong-password', wait: 1200 })
await shot('session-host-key-changed', { ...session, url: '?mock=instant#/session/demo-host-key-changed', wait: 1200 })
await shot('session-offline', { ...session, url: '?mock=instant#/session/demo-offline', wait: 1200 })
await shot('session-denied', { ...session, url: '?mock=instant#/session/demo-denied', wait: 1200 })
await shot('incoming-request', { width: 420, height: 340, url: '?mock=instant,light#/incoming/demo', wait: 1600 })
await shot('incoming-request-dark', {
  width: 420,
  height: 340,
  url: '?mock=instant,dark#/incoming/demo',
  scheme: 'dark',
  wait: 1600,
})
await shot('host-overlay', {
  width: 600,
  height: 64,
  url: '?mock=instant,host#/host-overlay',
  wait: 1200,
  transparent: true,
})
await shot('host-overlay-chat', {
  width: 600,
  height: 420,
  url: '?mock=instant,host#/host-overlay',
  wait: 2600,
  transparent: true,
  run: async (page) => {
    await page.getByRole('button', { name: 'Chat' }).click()
    await page.waitForTimeout(300)
    await page.getByRole('textbox', { name: 'Message' }).fill('Sure, go ahead and update it.')
    await page.keyboard.press('Enter')
    await page.waitForTimeout(500)
  },
})

await browser.close()
