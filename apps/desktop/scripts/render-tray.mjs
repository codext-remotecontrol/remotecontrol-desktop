import { chromium } from 'playwright'
import { readFileSync } from 'node:fs'
const [, , svgPath, out, size] = process.argv
const svg = readFileSync(svgPath, 'utf8')
const b = await chromium.launch({ channel: 'chrome' })
const s = Number(size)
const p = await b.newPage({ viewport: { width: s, height: s }, deviceScaleFactor: 1 })
await p.setContent(
  `<html><body style="margin:0;background:transparent">${svg.replace('<svg ', `<svg style="display:block;width:${s}px;height:${s}px" `)}</body></html>`,
)
await p.screenshot({ path: out, omitBackground: true })
await b.close()
