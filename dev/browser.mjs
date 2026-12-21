import assert from 'node:assert/strict'
import { createRequire } from 'node:module'

const { chromium } = createRequire(
  process.env.LNBITS_CORE_PATH + '/package.json',
)('playwright')
const config = createRequire(import.meta.url)('../config.json')
const { BASE_URL: base, ADMIN_TOKEN: token, ENTRY_ID: id } = process.env
assert.equal(new URL(base).hostname, '127.0.0.1')
const browser = await chromium.launch()
const errors = []

async function visit(path, width, owner, exercise) {
  const context = await browser.newContext({
    viewport: { width, height: width === 390 ? 844 : 960 },
  })
  try {
    if (owner)
      await context.addCookies([
        { name: 'cookie_access_token', value: token, url: base },
        { name: 'is_lnbits_user_authorized', value: 'true', url: base },
      ])
    await context.route('**/*', (route) =>
      new URL(route.request().url()).origin === base
        ? route.continue()
        : route.abort(),
    )
    const page = await context.newPage()
    page.setDefaultTimeout(20000)
    await page.addInitScript(() => {
      if (window === window.top)
        localStorage.setItem('lnbits.disclaimerShown', 'true')
    })
    page.on('pageerror', (err) => errors.push(err.message))
    page.on('console', (msg) => {
      if (/content security policy|violates.*directive/i.test(msg.text()))
        errors.push(msg.text())
    })
    await page.goto(base + path + '?dark=' + (width === 390))
    const frame = page.frameLocator('iframe.wasm-extension-frame')
    await exercise(frame, width, page)
    await frame
      .locator('body')
      .evaluate(() => document.fonts.ready.then(() => true))
    assert.ok(
      await frame
        .locator('html')
        .evaluate((el) => el.scrollWidth <= el.clientWidth + 1),
      'Horizontal overflow at ' + width,
    )
    assert.equal(await frame.getByRole('alert').count(), 0)
    if (process.env.SCREENSHOTS)
      await page.screenshot({
        path: 'dist/' + (owner ? 'owner' : 'public') + '-' + width + '.png',
      })
  } finally {
    await context.close()
  }
}

async function management(frame, width, page) {
  await frame.locator('select[name=wallet]').selectOption(process.env.WALLET_ID)
  const product = frame
    .locator('article')
    .filter({ has: frame.getByText('Fixture', { exact: true }) })
  await product.getByRole('button', { name: 'Pause' }).click()
  await product.getByRole('button', { name: 'Resume' }).click()
  await product.getByText('LNURL Pay QR').click()
  const encoded = await product.locator('code').textContent()
  assert.match(encoded, /^LNURL1[A-Z0-9]+$/)
  assert.equal(encoded, process.env.EXPECTED_LNURL)
  await product.locator('canvas').waitFor()
  await frame.getByRole('button', { name: 'Print QR codes' }).click()
  await page.getByText('Print document?', { exact: true }).waitFor()
  await page.getByRole('button', { name: 'Cancel', exact: true }).click()
  await frame.getByRole('button', { name: 'Add new item' }).click()
  const dialog = frame.getByRole('dialog')
  await dialog.locator('[name=title]').fill('Coffee ' + width)
  await dialog.locator('[name=description]').fill('Fresh coffee')
  await dialog.locator('[name=amount]').fill('15')
  await dialog.getByRole('button', { name: 'Add item', exact: true }).click()
  await frame.getByText('Coffee ' + width, { exact: true }).waitFor()
  await frame.getByRole('button', { name: 'Wordlist', exact: true }).click()
  await frame.locator('textarea[name=words]').fill('apple\npear')
  await frame.getByRole('button', { name: 'Update wordlist' }).click()
  await frame.getByText('Wordlist updated and counter reset.').waitFor()
}

async function customer(frame, width, page) {
  await frame.getByText('Fixture', { exact: true }).waitFor()
  const product = frame
    .locator('article')
    .filter({ hasText: 'Coffee ' + width })
  await product.locator('input').fill('2')
  await frame.getByRole('button', { name: 'Create invoice' }).click()
  await frame.getByText('40 sats', { exact: true }).waitFor()
  await frame.locator('canvas').waitFor()
  const link = await frame.locator('code').last().textContent()
  assert.match(link, /\/ext\/offlinepay\/r\//)
  await page.reload()
  await frame.getByText('Payment · pending', { exact: true }).waitFor()
  assert.equal(await frame.locator('code').last().textContent(), link)
  await frame.getByRole('button', { name: 'Check payment' }).click()
  await frame.getByText('40 sats', { exact: true }).waitFor()
  const bolt11 = await frame.locator('details code').textContent()
  const payment = await fetch(base + '/api/v1/payments', {
    method: 'POST',
    redirect: 'error',
    headers: {
      'X-Api-Key': process.env.TEST_PAYER,
      'Content-Type': 'application/json',
    },
    body: JSON.stringify({ out: true, bolt11 }),
  })
  assert.ok(payment.ok)
  await frame.getByText('Paid', { exact: true }).waitFor()
  await frame.getByText('apple', { exact: true }).waitFor()
  assert.equal(new URL(link).origin, base)
  await page.goto(link)
  await frame.getByText('apple', { exact: true }).waitFor()
}
try {
  for (const width of [1440, 390]) {
    const prefix = '/ext/' + config.id
    await visit(prefix, width, true, management)
    if (config.ui_routes.some((route) => route.path.includes('/p/')))
      await visit(prefix + '/p/' + id, width, false, customer)
  }
  assert.deepEqual(errors, [])
  console.log('Verified desktop and mobile LNbits frames', config.id)
} finally {
  await browser.close()
}
