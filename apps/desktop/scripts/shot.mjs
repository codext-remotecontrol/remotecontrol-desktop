import { chromium } from 'playwright'

const [url, out, w = '900', h = '600', wait = '1200'] = process.argv.slice(2)
const browser = await chromium.launch({ channel: process.env.PW_CHANNEL ?? 'chrome' })
const page = await browser.newPage({ viewport: { width: Number(w), height: Number(h) }, deviceScaleFactor: 2 })
const logs = []
page.on('console', (m) => logs.push(`${m.type()}: ${m.text()}`))
page.on('pageerror', (e) => logs.push(`pageerror: ${e.message}`))
await page.goto(url)
await page.waitForTimeout(Number(wait))
await page.screenshot({ path: out })
console.log(logs.filter((l) => !l.includes('[vite]')).join('\n'))
await browser.close()
