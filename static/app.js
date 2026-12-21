'use strict'
const { h, ref, createApp } = Vue
const { call, request, followTheme } = window.portBridge
const origin = new URL(location.href).origin
const page = ref({}),
  view = ref('loading'),
  busy = ref(false),
  error = ref(''),
  notice = ref('')
const editor = ref(null),
  settings = ref({}),
  deleting = ref(null),
  hashes = ref({}),
  basket = ref({})
const offset = ref(0),
  salesOffset = ref(0),
  checkout = ref(null),
  receipt = ref(null)
let key, timer
function heading(text) {
  return h('h2', { class: 'text-h6 q-my-sm' }, text)
}
function note(text) {
  return h('p', text)
}
function card(...children) {
  return h('section', { class: 'q-card q-pa-md q-mb-md' }, children)
}
const qr = (value) =>
  h('div', { class: 'qr' }, [
    h(QrcodeVue.default, { value, size: 220, level: 'M' }),
  ])
const button = (label, fn, kind = 'primary') =>
  h(
    'button',
    {
      type: 'button',
      class: kind,
      disabled: busy.value,
      onClick: () => run(fn),
    },
    label,
  )
const open = (url) => request({ action: 'navigation.open_new_tab', url })
const productLink = (id) => origin + '/ext/offlinepay/p/' + id
const receiptLink = (id) => origin + '/ext/offlinepay/r/' + id
const price = (item) => item.amount + ' ' + item.currency
function field(obj, name, label, type = 'text', options) {
  const props = {
    name,
    type,
    value: obj[name] ?? '',
    autocomplete: 'off',
    onInput: (event) => {
      const el = event.target
      obj[name] = type === 'number' ? el.valueAsNumber : el.value
    },
  }
  if (type === 'number') {
    props.min = 0
    props.step = 'any'
  }
  const el = options
    ? h(
        'select',
        props,
        options.map((v) => h('option', { value: v }, v)),
      )
    : h(type === 'textarea' ? 'textarea' : 'input', props)
  return h('label', [label, el])
}
async function run(fn) {
  if (busy.value) return
  busy.value = true
  error.value = ''
  notice.value = ''
  try {
    await fn()
  } catch (e) {
    error.value = e.message || 'Operation failed'
  } finally {
    busy.value = false
  }
}
function selectWallet(data) {
  page.value = data
  settings.value = {
    method: data.shop?.method || 'wordlist',
    words: data.shop?.words?.join('\n') || data.defaultWords,
  }
}
async function reload(wallet = page.value.wallet) {
  const params = new URLSearchParams({
    wallet,
    offset: offset.value,
    salesOffset: salesOffset.value,
  })
  selectWallet(await call('/dashboard?' + params))
}
async function manage(action, data) {
  const res = await call('/manage', 'POST', { ...data, action })
  editor.value = null
  deleting.value = null
  await reload()
  if (res.status) notice.value = 'Payment status · ' + res.status
}
// Encode each UTF-8 product URL as uppercase Bech32 LNURL for wallet QR scanners.
function lnurl(id) {
  const input = origin + '/api/v1/ext/offlinepay/lnurl/' + id
  const hrp = 'lnurl',
    alphabet = 'qpzry9x8gf2tvdw0s3jn54khce6mua7l'
  let value = 0,
    bits = 0
  const words = []
  for (const byte of new TextEncoder().encode(input)) {
    value = (value << 8) | byte
    bits += 8
    while (bits >= 5) {
      bits -= 5
      words.push((value >> bits) & 31)
    }
  }
  if (bits) words.push((value << (5 - bits)) & 31)
  const codes = Array.from(hrp, (c) => c.charCodeAt(0))
  const expanded = [...codes.map((c) => c >> 5), 0, ...codes.map((c) => c & 31)]
  let checksum = 1
  const generators = [
    0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3,
  ]
  for (const word of [...expanded, ...words, 0, 0, 0, 0, 0, 0]) {
    const top = checksum >>> 25
    checksum = ((checksum & 0x1ffffff) << 5) ^ word
    for (let i = 0; i < 5; i++) if ((top >> i) & 1) checksum ^= generators[i]
  }
  checksum ^= 1
  for (let i = 5; i >= 0; i--) words.push((checksum >>> (i * 5)) & 31)
  return (
    hrp +
    '1' +
    words.map((word) => alphabet[word]).join('')
  ).toUpperCase()
}
async function printProducts() {
  const sheet = document.createElement('div')
  for (const item of page.value.entries.filter((e) => e.active)) {
    const label = document.createElement('div')
    label.style.cssText =
      'display:inline-block;text-align:center;padding:16px;break-inside:avoid'
    const title = document.createElement('h3')
    title.textContent = item.title
    const code = document.createElement('img')
    code.width = 220
    code.src = document
      .getElementById(item.id)
      .querySelector('canvas')
      .toDataURL('image/png')
    const cost = document.createElement('p')
    cost.textContent = price(item)
    label.append(title, code, cost)
    sheet.append(label)
  }
  await request({ action: 'ui.print_document', html: sheet.outerHTML })
}
async function upload(file, data) {
  if (!file) return
  if (file.size > 3145728 || !['image/png', 'image/jpeg'].includes(file.type))
    throw new Error('Choose a JPEG or PNG up to 3 MiB')
  const image = await createImageBitmap(file)
  const canvas = document.createElement('canvas')
  const ratio = Math.min(1, 100 / image.width, 100 / image.height)
  canvas.width = Math.max(1, Math.floor(image.width * ratio))
  canvas.height = Math.max(1, Math.floor(image.height * ratio))
  const drawing = canvas.getContext('2d')
  drawing.fillStyle = '#fff'
  drawing.fillRect(0, 0, canvas.width, canvas.height)
  drawing.drawImage(image, 0, 0, canvas.width, canvas.height)
  image.close()
  for (const quality of [0.8, 0.6, 0.4, 0.2]) {
    const url = canvas.toDataURL('image/jpeg', quality)
    if (url.length <= 7100) {
      data.image = url
      return
    }
  }
  throw new Error('Use a smaller product photo')
}
function photo(item) {
  if (!item.image) return
  return item.image.startsWith('data:image/')
    ? h('img', { src: item.image, width: 64, alt: item.title })
    : button('View image', () => open(item.image), 'flat')
}
function productEditor(data) {
  return h('div', { class: 'overlay', role: 'dialog', 'aria-modal': true }, [
    card(
      heading(data.id ? 'Edit item' : 'Adding a new item'),
      field(data, 'title', 'Item name'),
      field(data, 'description', 'Brief description', 'textarea'),
      field(data, 'amount', 'Item price', 'number'),
      field(data, 'currency', 'Unit', 'select', [
        'SAT',
        ...(page.value.currencies || []),
      ]),
      !data.image?.startsWith('data:') &&
        field(data, 'image', 'HTTPS image link', 'url'),
      h('label', [
        'Small image',
        h('input', {
          type: 'file',
          accept: 'image/jpeg,image/png',
          onChange: (e) => run(() => upload(e.target.files[0], data)),
        }),
      ]),
      data.image && [
        photo(data),
        button(
          'Clear image',
          () => {
            data.image = ''
          },
          'flat',
        ),
      ],
      button(data.id ? 'Update item' : 'Add item', () =>
        manage(data.id ? 'edit' : 'create', {
          ...data,
          wallet: page.value.wallet,
          origin,
        }),
      ),
      button(
        'Cancel',
        () => {
          error.value = ''
          editor.value = null
        },
        'flat',
      ),
      error.value && h('p', { role: 'alert' }, error.value),
    ),
  ])
}
function itemRow(item) {
  return h('article', { key: item.id, id: item.id }, [
    h('div', { class: 'line' }, [
      photo(item),
      h('strong', item.title),
      h('span', price(item)),
    ]),
    note(item.description),
    button(
      item.active ? 'Pause' : 'Resume',
      () => manage('toggle', { id: item.id }),
      'flat',
    ),
    button(
      'Edit',
      () => {
        editor.value = { ...item }
      },
      'flat',
    ),
    button(
      'Delete',
      () => {
        deleting.value = item.id
      },
      'danger',
    ),
    deleting.value === item.id && [
      note('Remove this product? Past receipts will remain available.'),
      button(
        'Confirm deletion',
        () => manage('delete', { id: item.id }),
        'danger',
      ),
      button(
        'Cancel',
        () => {
          deleting.value = null
        },
        'flat',
      ),
    ],
    item.active && [
      button('Open shop', () => open(productLink(item.id)), 'flat'),
      h('details', [
        h('summary', 'LNURL Pay QR'),
        qr(lnurl(item.id)),
        h('code', lnurl(item.id)),
        note(productLink(item.id)),
      ]),
    ],
  ])
}
function confirmationSettings() {
  const s = settings.value
  const wallet = page.value.wallet
  return card(
    heading('Confirmation codes'),
    note('One sequence applies to all products in this wallet.'),
    h(
      'div',
      { class: 'tabs' },
      Object.entries({
        wordlist: 'Wordlist',
        totp: 'TOTP',
        none: 'Nothing',
      }).map(([method, label]) =>
        button(
          label,
          () => {
            s.method = method
            s.otp = ''
          },
          s.method === method ? 'primary' : 'flat',
        ),
      ),
    ),
    s.method === 'wordlist' && [
      field(s, 'words', 'One confirmation per line', 'textarea'),
      button('Update wordlist', async () => {
        await manage('settings', { ...s, wallet })
        notice.value = 'Wordlist updated and counter reset.'
      }),
      button('Reset', () => reload(), 'flat'),
    ],
    s.method === 'totp' && [
      note(
        'Use a dedicated test authenticator. The setup key is shown only during enrollment.',
      ),
      button('Generate setup QR', () => {
        const alphabet = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567'
        s.otp = Array.from(
          crypto.getRandomValues(new Uint8Array(32)),
          (x) => alphabet[x & 31],
        ).join('')
      }),
      s.otp && [
        qr(
          'otpauth://totp/OfflinePay:' +
            encodeURIComponent(
              page.value.wallets.find((w) => w.id === wallet).name,
            ) +
            '?secret=' +
            s.otp +
            '&issuer=OfflinePay',
        ),
        button('Set TOTP', async () => {
          await manage('settings', { ...s, wallet })
          notice.value = 'TOTP enabled.'
        }),
      ],
    ],
    s.method === 'none' && [
      note(
        'Receipts will show the paid amount without a code. Only use this with trusted buyers.',
      ),
      button('Disable confirmation codes', async () => {
        await manage('settings', { method: 'none', wallet })
        notice.value = 'Confirmation codes disabled.'
      }),
    ],
  )
}
function orderItems(order) {
  return (order.items || []).map((item) =>
    note(
      item.quantity +
        ' × ' +
        item.title +
        ' · ' +
        item.price +
        ' ' +
        item.currency,
    ),
  )
}
function saleRow(sale) {
  return h('article', { key: sale.id }, [
    h('strong', sale.status + ' · ' + sale.amount + ' sats'),
    note(new Date(sale.created * 1000).toLocaleString()),
    ...orderItems(sale),
    h('details', [
      h('summary', 'Order details'),
      note(sale.id),
      note(sale.hash),
      sale.request && note('Checkout reference · ' + sale.request),
      note(sale.code),
    ]),
    sale.status === 'issuing' &&
      field(hashes.value, sale.id, 'Payment hash from the wallet'),
    sale.status !== 'paid' &&
      button(
        'Reconcile',
        () => manage('reconcile', { id: sale.id, hash: hashes.value[sale.id] }),
        'flat',
      ),
  ])
}
function pager(cursor, total, fn) {
  return [
    cursor.value > 0 &&
      button(
        'Previous',
        () => {
          cursor.value -= 20
          return fn()
        },
        'flat',
      ),
    cursor.value + 20 < total &&
      button(
        'Next',
        () => {
          cursor.value += 20
          return fn()
        },
        'flat',
      ),
  ]
}
function owner() {
  const data = page.value
  if (!data.wallets.length)
    return note('Create a Lightning receiving wallet in LNbits to get started.')
  return h('div', { class: 'columns' }, [
    h('div', [
      card(
        heading('Items'),
        button('Add new item', () => {
          editor.value = { currency: 'SAT', amount: 100 }
        }),
        data.entries.some((e) => e.active) &&
          button('Print QR codes', printProducts, 'flat'),
        ...data.entries.map(itemRow),
        !data.entries.length && note('No items for sale yet'),
        ...pager(offset, data.itemsTotal, reload),
      ),
      card(
        heading('Wallet shop'),
        h('label', [
          'Using wallet',
          h(
            'select',
            {
              name: 'wallet',
              value: data.wallet,
              onChange: (event) =>
                run(() => {
                  offset.value = 0
                  salesOffset.value = 0
                  return reload(event.target.value)
                }),
            },
            data.wallets.map((w) => h('option', { value: w.id }, w.name)),
          ),
        ]),
      ),
      confirmationSettings(),
    ]),
    h('div', [
      card(
        heading('Sales'),
        button('Refresh', reload, 'flat'),
        !data.orders.length && note('No orders yet'),
        ...data.orders.map(saleRow),
        ...pager(salesOffset, data.ordersTotal, reload),
      ),
    ]),
    editor.value && productEditor(editor.value),
  ])
}
async function saveCheckout(value) {
  checkout.value = value
  try {
    await request({
      action: value ? 'storage.local.set' : 'storage.local.remove',
      key: 'checkout',
      value: JSON.stringify(value),
    })
  } catch {
    notice.value =
      'Browser storage unavailable. Save the private receipt link before paying.'
  }
}
async function poll() {
  clearTimeout(timer)
  const status = await call('/receipt/' + checkout.value.id)
  receipt.value = status
  if (status.status === 'pending') timer = setTimeout(() => run(poll), 3000)
}
async function order() {
  const recoverOnly = !!checkout.value
  if (!checkout.value) {
    const items = Object.entries(basket.value)
      .filter(([, n]) => n > 0)
      .map(([id, quantity]) => ({ id, quantity }))
    if (!items.length || items.length > 20)
      throw new Error('Choose 1–20 items.')
    if (
      items.some(({ quantity }) => !Number.isInteger(quantity) || quantity > 99)
    )
      throw new Error('Use whole quantities from 1 to 99.')
    await saveCheckout({ request: crypto.randomUUID(), items })
  }
  if (!checkout.value.id) {
    const response = await call('/submit/' + key, 'POST', {
      ...checkout.value,
      recoverOnly,
    })
    if (response.status === 'absent') {
      await saveCheckout(null)
      notice.value =
        'No matching invoice was found. Review the basket before checking out again.'
      return
    }
    await saveCheckout({ id: response.id })
  }
  await poll()
}
function sale() {
  const s = receipt.value
  return card(
    heading(s.status === 'paid' ? 'Paid' : 'Payment · ' + s.status),
    note(s.amount + ' sats'),
    ...orderItems(s),
    s.settled && note(new Date(s.settled * 1000).toLocaleString()),
    s.confirmation && h('h2', { class: 'confirmation' }, s.confirmation),
    s.status === 'pending' && [
      s.pr && [
        qr(s.pr.toUpperCase()),
        h('details', [h('summary', 'Lightning invoice'), h('code', s.pr)]),
      ],
      button('Check payment', poll),
    ],
    s.expired && note('Confirmation expired.'),
    s.status === 'issuing' && [
      note(
        'Invoice creation was interrupted. Ask the merchant to reconcile this order before paying.',
      ),
      button('Check order', poll),
    ],
    s.status === 'failed' &&
      note(
        'This payment failed. Check your wallet before making a new purchase.',
      ),
    note('Private receipt link'),
    h('code', receiptLink(checkout.value.id)),
    key &&
      ['paid', 'failed'].includes(s.status) &&
      button('New purchase', async () => {
        await loadProducts()
        await saveCheckout(null)
        receipt.value = null
      }),
  )
}
async function loadProducts() {
  page.value = await call(
    '/view/' + key + (offset.value ? '?offset=' + offset.value : ''),
  )
}
function shop() {
  const products = [
    page.value,
    ...(page.value.items || []).filter((item) => item.id !== key),
  ]
  return card(
    heading('Basket'),
    ...products.map((item) =>
      h('article', { key: item.id }, [
        h('div', { class: 'line' }, [
          photo(item),
          h('strong', item.title),
          h('span', price(item)),
        ]),
        note(item.description),
        h('label', [
          'Quantity',
          h('input', {
            name: item.id,
            type: 'number',
            min: 0,
            max: 99,
            disabled: !!checkout.value,
            step: 1,
            value: basket.value[item.id] || 0,
            onInput: (event) => {
              basket.value[item.id] = event.target.valueAsNumber
            },
          }),
        ]),
      ]),
    ),
    ...pager(offset, page.value.itemsTotal, loadProducts),
    checkout.value &&
      !checkout.value.id && [
        note('Checkout reference'),
        note(checkout.value.request),
      ],
    button(checkout.value ? 'Recover checkout' : 'Create invoice', order),
  )
}
createApp({
  render: () =>
    h('main', [
      heading('Offline Pay'),
      error.value &&
        !editor.value &&
        h('aside', { role: 'alert' }, error.value),
      notice.value && note(notice.value),
      view.value === 'loading'
        ? note('Connecting…')
        : view.value === 'owner'
          ? owner()
          : receipt.value
            ? sale()
            : checkout.value?.id
              ? button('Check payment', poll)
              : shop(),
    ]),
})
  .use(Quasar)
  .mount('#app')
run(async () => {
  const context = await followTheme()
  if (!context.public) {
    selectWallet(await call('/dashboard'))
    view.value = 'owner'
    return
  }
  key = context.routeParams?.id
  view.value = 'public'
  if (context.routeParams?.receipt) {
    checkout.value = { id: context.routeParams.receipt }
    await poll()
    return
  }
  basket.value[key] = 1
  try {
    const saved = await request({
      action: 'storage.local.get',
      key: 'checkout',
    })
    if (saved.value) {
      checkout.value = JSON.parse(saved.value)
      if (checkout.value?.items)
        basket.value = Object.fromEntries(
          checkout.value.items.map(({ id, quantity }) => [id, quantity]),
        )
    }
  } catch {
    notice.value = 'Save the receipt link before paying.'
  }
  if (checkout.value?.id) {
    await poll()
    return
  }
  await loadProducts()
})
