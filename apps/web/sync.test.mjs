import { expect, test } from 'bun:test'
import { Database } from 'bun:sqlite'
import { Sync } from './sync.mjs'

const origin = 'http://127.0.0.1:8790'
const digest = value => new Bun.CryptoHasher('sha256').update(value).digest('hex')
const random = () => Buffer.from(crypto.getRandomValues(new Uint8Array(32))).toString('base64url')
// The relay lets one address connect and pair 20 times a minute, fewer than all of these tests need.
const address = () => `10.0.${Math.floor(Math.random() * 250)}.${Math.floor(Math.random() * 250)}`
const path = '/design/design_test'
const data = obj => `data: ${JSON.stringify(obj)}\n\n`
const rename = (name, id) => Buffer.from(JSON.stringify({ id, edit: { kind: 'rename', name }, files: [] }) + '\n')

// Run the relay's synchronous queries against SQLite with controlled acceptance and expiry times.
// Tests that need only this are named `store: …`. CI runs those; the rest talk to a running Worker.
function syncOver(db) {
  db.exec('PRAGMA foreign_keys = ON')
  return new Sync({
    transactionSync: work => db.transaction(work)(),
    sql: { exec(query, ...params) {
      if (query.trimStart().startsWith('CREATE TABLE')) return db.exec(query)
      const statement = db.query(query)
      const rows = statement.all(...params)
      const cursor = rows.values()
      return { columnNames: statement.columnNames, next: () => cursor.next(), toArray: () => rows, [Symbol.iterator]: () => cursor }
    } },
  })
}

test('store: upgrading existing tags keeps older copy writes working and blocks revoked roster inserts', () => {
  const db = new Database(':memory:')
  try {
    db.exec(`CREATE TABLE copies(path TEXT PRIMARY KEY, type TEXT, size INTEGER, expires INTEGER, epoch TEXT, turn INTEGER, tag TEXT);
      INSERT INTO copies VALUES ('/library','application/json',0,1,'desktop',0,'v1')`)
    // Run the real schema migration, then the positional inserts used by the earlier Worker.
    syncOver(db)
    expect(db.query('SELECT tag FROM copy_tags').get().tag).toBe('v1')
    db.exec(`DELETE FROM copies;
      INSERT INTO copies VALUES ('/library','application/json',0,1,'desktop',0);
      INSERT INTO ended VALUES ('revoked',1);
      INSERT INTO sessions VALUES ('revoked','browser',2) ON CONFLICT(browser)
        DO UPDATE SET hash = excluded.hash, expires = min(expires,excluded.expires)`)
    expect(db.query('SELECT * FROM copy_tags').all()).toEqual([])
    expect(db.query('SELECT * FROM sessions').all()).toEqual([])
  } finally { db.close() }
})

test('store: a refused replacement keeps the library, designs, tags and delivered overlays together', () => {
  const db = new Database(':memory:')
  try {
    const sync = syncOver(db)
    const session = { browser: 'one', expires: Date.now() + 600000 }
    db.run("INSERT INTO sessions VALUES ('current','one',?)", session.expires)
    const copy = '/design/d/live'
    const library = { designs: [{ id: 'd' }, { id: 'other' }, { id: 'full' }] }
    const document = { id: 'd', nodes: {}, name: 'Before' }
    sync.remember('/library', library, session, 'desktop', 'list')
    sync.remember(copy, { document, turn: 1 }, session, 'desktop', 'design')
    sync.remember('/design/other/live', { document: { id: 'other', nodes: {} } }, session, 'desktop', 'other')
    const body = rename('After', 'rename')
    expect(sync.enqueue(session, 'edit', 'd', body)).toBe(202)
    expect(sync.enqueue(session, 'visibility', 'd', Buffer.from('true'))).toBe(202)
    sync.complete(sync.next(), 200)
    sync.complete(sync.next(), 200)
    const through = sync.delivered()
    // Account for the rest of the 64 MiB cache without allocating its contents.
    db.run("INSERT INTO copies SELECT '/design/full/live','application/json',67108864-sum(size),?,'desktop',1 FROM copies", session.expires)
    const larger = { document: { ...document, name: 'After', text: 'extra' }, turn: 2 }
    const list = { designs: [{ id: 'd' }, { id: 'full' }], padding: 'x'.repeat(1000) }
    sync.remember(copy, larger, session, 'desktop', 'larger', through)
    sync.remember('/library', list, session, 'desktop', 'larger-list', through)
    // A following delta must not be applied to the older document that still fits.
    const stream = sync.capture(copy, 'text/event-stream', 'current', 'desktop', null, through)
    stream.push(Buffer.from(data(larger)))
    stream.push(Buffer.from(data({ turn: 3, change: { rest: { id: 'd', name: 'X' } } })))
    expect(sync.tag('/library')).toBe('list')
    expect(sync.tag('/design/other/live')).toBe('other')
    expect(sync.tag(copy)).toBe('design')
    expect(sync.state(copy).document).toEqual(document)
    expect(sync.overlay('d')).toEqual([body.toString('base64')])
    expect(sync.library().public).toEqual(['d'])
    db.run("DELETE FROM copies WHERE path = '/design/full/live'")
    sync.remember(copy, { ...larger, padding: 'x'.repeat(4194304) }, session, 'desktop', 'too-large', through)
    expect(sync.tag(copy)).toBe('design')
    expect(sync.overlay('d')).toHaveLength(1)
    sync.remember(copy, larger, session, 'desktop', 'larger', through)
    sync.remember('/library', list, session, 'desktop', 'larger-list', through)
    expect(sync.state(copy).document.name).toBe('After')
    expect(sync.tag('/design/other/live')).toBeNull()
    expect(sync.delivered()).toBe(0)
  } finally { db.close() }
})

test('store: a delayed live stream cannot retire an edit acknowledged after the request', () => {
  const db = new Database(':memory:')
  try {
    const sync = syncOver(db)
    const session = { browser: 'one', expires: Date.now() + 600000 }
    db.run("INSERT INTO sessions VALUES ('current','one',?)", session.expires)
    const copy = path + '/live'
    sync.remember('/library', JSON.parse(list(1)), session, 'desktop')
    sync.remember(copy, JSON.parse(live('Before')), session, 'desktop')
    const first = rename('First', 'first'), second = rename('Second', 'second')
    for (const body of [first, second]) expect(sync.enqueue(session, 'edit', 'design_test', body)).toBe(202)
    sync.complete(sync.next(), 200)
    const stream = sync.capture(copy, 'text/event-stream', 'current', 'desktop', null, sync.delivered())
    sync.complete(sync.next(), 200)
    stream.push(Buffer.from(data({ ...JSON.parse(live('First')), turn: 2 })))
    expect(sync.state(copy).document.name).toBe('First')
    expect(sync.overlay('design_test')).toEqual([second.toString('base64')])
    stream.push(Buffer.alloc(4194305))
    expect(sync.state(copy).document.name).toBe('First')
  } finally { db.close() }
})

test('store: recovery reserves bytes and row capacity across pairings without evicting accepted work', () => {
  const db = new Database(':memory:')
  try {
    const sync = syncOver(db)
    const now = Date.now()
    const session = { browser: 'new', expires: now + 600000 }
    db.run("INSERT INTO sessions VALUES ('current','new',?)", session.expires)
    sync.remember('/library', { designs: [{ id: 'd' }] }, session, 'epoch')
    const offer = () => sync.enqueue(session, 'visibility', 'd', Buffer.from('true'))
    const insert = db.query("INSERT INTO edits (design,id,browser,accepted,size,action,status) VALUES ('d', ?, ?, ?, ?, 'edit', 409)")
    const deadline = now + 60000
    // Four previous pairings each filled their 8 MiB journal and signed out.
    for (let i = 0; i < 8; i++) insert.run(String(i), 'old' + (i >> 1), deadline - 30 * 86400000, 4 * 1024 * 1024)
    db.exec('INSERT INTO logout_edits SELECT seq FROM edits')
    expect(offer()).toBe(507)
    expect(sync.recoveryRows().length).toBe(8)
    sync.expire(deadline)
    expect(offer()).toBe(202)
    // Pending edits also need space if they fail, including when attachments are tiny.
    db.transaction(() => {
      for (let i = 0; i < 4095; i++) insert.run(String(i), 'prior' + (i >> 10), now, 1)
    })()
    db.exec('INSERT INTO logout_edits SELECT seq FROM edits WHERE status = 409')
    expect(sync.batches(sync.recoveryRows())).toHaveLength(32)
    expect(offer()).toBe(507)
    expect(sync.next().browser).toBe('new')
  } finally { db.close() }
})

test('store: a later refusal cannot change the contents or size of an advertised recovery file', () => {
  const db = new Database(':memory:')
  try {
    const sync = syncOver(db)
    const size = 2 * 1024 * 1024
    for (const [seq, design] of [[1, 'a'], [2, 'b'], [3, 'a']]) {
      db.run("INSERT INTO edits (design,id,browser,accepted,size,action) VALUES (?, ?, 'one', ?, ?, 'edit')",
        design, String(seq), Date.now(), size)
    }
    sync.complete(sync.next(), 410)
    const files = sync.batches(sync.recoveryRows())
    expect(files.map(f => [f.first, f.last])).toEqual([[1, 1], [3, 3]])
    expect(sync.batches(sync.recoveryRows('a'))).toEqual([{ first: 1, last: 3, bytes: 2 * size, count: 2 }])
    sync.complete(sync.next(), 409)
    for (const file of files) {
      const rows = sync.recoveryRows(null, file.first, file.last)
      expect(sync.batches(rows)).toEqual([file])
      expect(rows.map(row => row.design)).toEqual(['a'])
    }
    expect(sync.recoveryRows().map(row => row.design)).toEqual(['a', 'b', 'a'])
  } finally { db.close() }
})

test('store: an accepted batch survives expiry during download and later ranges do not shift', async () => {
  const db = new Database(':memory:')
  try {
    const sync = syncOver(db)
    const now = Date.now()
    db.run("INSERT INTO sessions VALUES ('current','new',?)", now + 600000)
    for (const [seq, design, accepted] of [[1, 'a', now], [2, 'b', now - 30 * 86400000 + 60000], [3, 'c', now]]) {
      db.run("INSERT INTO edits (design,id,browser,accepted,size,action,status) VALUES (?, 'id', 'old', ?, 1, 'edit', 410)", design, accepted)
      sync.write('edit:' + seq, Uint8Array.of(seq))
    }
    const batch = sync.recovery('current', null, sync.recoveryRows(null, 1, 2), true)
    const legacy = sync.recovery('current', null, sync.recoveryRows(), false)
    sync.expire(now + 60000)
    const expected = (design, byte) => ({ design, edits: [Buffer.from([byte]).toString('base64')] })
    expect(await new Response(batch).json()).toEqual([expected('a', 1), expected('b', 2)])
    expect(await new Response(legacy).json()).toEqual([expected('a', 1), expected('c', 3)])
    expect(sync.recoveryRows(null, 2, 2)).toEqual([])
    expect(sync.recoveryRows(null, 3, 3)[0].design).toBe('c')
  } finally { db.close() }
})

function library() {
  const secret = random()
  const token = random()
  const device = digest(secret)
  const code = Array.from(crypto.getRandomValues(new Uint8Array(8)), n => 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789'[n % 32]).join('')
  const browser = { id: 'browser_1', hash: digest(token), expiresAt: Date.now() + 604800000, sync: true }
  const ip = address()
  const saved = []
  const kits = []
  const desktop = { gzip: false, wait: 0 }
  const headers = { Authorization: `Bearer ${device}.${token}`, 'X-Sheet-Sync': '1' }
  const get = (url, extra = {}) => fetch(origin + url, { headers: { ...headers, ...extra } })
  const post = (route, body, auth = headers) => fetch(origin + route, { method: 'POST', headers: auth, body })
  const edit = body => post(path + '/edit', body)
  const pair = async () => {
    const response = await fetch(origin + '/pair', { method: 'POST', headers: { 'CF-Connecting-IP': ip }, body: JSON.stringify({ code, name: 'Test' }) })
    expect(response.status).toBe(200)
    const result = await response.json()
    expect(result.sync).toBe(browser.sync)
    expect(result.expiresAt).toBe(browser.expiresAt)
    expect(result.token === `${device}.${token}`).toBeTrue()
  }
  async function connect(browsers = [browser], answer = () => 200, mirror = false) {
    const ws = new WebSocket(origin.replace('http:', 'ws:') + '/connect', { headers: { Authorization: `Bearer ${secret}`, 'CF-Connecting-IP': ip } })
    ws.binaryType = 'arraybuffer'
    const requests = new Map()
    const send = object => ws.send(JSON.stringify(object))
    const write = (id, body) => {
      const buffer = Buffer.alloc(4 + Buffer.byteLength(body))
      buffer.writeUInt32BE(id)
      buffer.set(Buffer.from(body), 4)
      ws.send(buffer)
    }
    await new Promise((resolve, reject) => {
      ws.onerror = () => reject(new Error('Test desktop could not connect'))
      ws.onopen = () => {
        send({ sync: 1, browsers, mirrorVersion: mirror ? 1 : undefined })
        send({ register: digest(code) })
      }
      ws.onmessage = ({ data: frame }) => {
        if (typeof frame !== 'string') {
          const bytes = Buffer.from(frame)
          requests.get(bytes.readUInt32BE()).body.push(bytes.subarray(4))
          return
        }
        const message = JSON.parse(frame)
        const { id } = message
        if (message.mirror) {
          send({ copy: '/library', data: { designs: [{ id: 'design_test', name: 'Never opened' }], public: [], accent: 'blue', language: 'ko' } })
          send({ copy: path + '/live', data: { document: { id: 'design_test', name: 'Never opened', nodes: {} }, turn: 19 } })
          write(0, JSON.stringify({ asset: 'hero', type: 'image/png' }) + '\nhero pixels')
          return
        }
        if (message.registered) return resolve()
        if (message.path) return requests.set(id, { ...message, body: [] })
        if (!message.ready) return
        const req = requests.get(id)
        requests.delete(id)
        if (req.replay) {
          saved.push({ ...req, body: Buffer.concat(req.body) })
          const status = answer(req)
          if (!status) {
            resolve()
            return ws.close()
          }
          send({ id, status, mime: 'application/json' })
        } else if (req.path === '/pair') {
          send({ id, status: 200, mime: 'application/json' })
          write(id, JSON.stringify({ token, browserId: browser.id, sync: browser.sync, expiresAt: browser.expiresAt }))
        } else if (req.path === '/library') {
          const body = data({ designs: [{ id: 'design_test', name: 'Draft' }], public: [], accent: 'blue', language: 'ja', kits })
          const gzip = desktop.gzip && req.gzip
          const answer = () => {
            if (desktop.fail) return send({ id, failed: true })
            if (desktop.status) {
              send({ id, status: desktop.status })
              return send({ id, done: true })
            }
            send({ id, status: 200, mime: 'text/event-stream', gzip })
            write(id, gzip ? Bun.gzipSync(body) : body)
            send({ id, done: true })
          }
          if (desktop.wait) setTimeout(answer, desktop.wait)
          else answer()
          return
        } else if (req.path === path + '/live') {
          send({ id, status: 200, mime: 'text/event-stream' })
          const text = data({ turn: 1, document: { id: 'design_test', name: 'Draft', nodes: { a: { id: 'a' } } }, guests: ['private'], git: {} })
          write(id, text.slice(0, 15))
          write(id, text.slice(15) + ':\n\n' + data({ turn: 2, change: { nodes: [{ id: 'b', text: 'é' }], gone: ['a'] } }))
        } else if (req.path === '/kit/acme') {
          send({ id, status: 200, mime: 'application/octet-stream' })
          write(id, 'packed kit')
        } else if (req.path === '/image') {
          send({ id, status: 200, mime: 'image/png' })
          write(id, 'test picture')
        } else {
          send({ id, status: 403 })
        }
        send({ id, done: true })
      }
    })
    return () => new Promise(resolve => {
      if (ws.readyState === WebSocket.CLOSED) return resolve()
      ws.onclose = resolve
      ws.close()
    })
  }
  async function prepare() {
    const down = await connect()
    await pair()
    await (await get('/library')).text()
    await (await get(path + '/live')).text()
    await (await get('/image', { 'X-Sheet-Image': 'asset_test' })).text()
    await down()
  }
  return { secret, ip, device, browser, headers, pair, get, post, edit, connect, saved, kits, desktop, prepare }
}

async function snapshot(response) {
  expect(response.status).toBe(200)
  expect(response.headers.get('X-Sheet-Sync')).toBe('cloud')
  const reader = response.body.getReader()
  let text = ''
  try {
    while (!text.includes('\n\n')) {
      const { value, done } = await reader.read()
      if (done) throw Error('Missing snapshot')
      text += Buffer.from(value).toString()
    }
    return JSON.parse(text.split('\n\n')[0].slice(6))
  } finally { await reader.cancel() }
}

test('desktop closed: scoped snapshots, binary edits, ordered replay and clean return to live mode', async () => {
  const app = library()
  await app.prepare()
  const list = await snapshot(await app.get('/library'))
  expect(list.designs[0].name).toBe('Draft')
  expect(list.language).toBe('ja')
  expect(await (await app.get('/image', { 'X-Sheet-Image': 'asset_test' })).text()).toBe('test picture')
  expect((await app.get(path + '/live', { Authorization: `Bearer ${app.device}.${random()}` })).status).not.toBe(200)
  expect((await app.get(`/public/${app.device}/design_test/live`)).status).not.toBe(200)
  const first = rename('Offline', 'edit_first')
  const head = { id: 'edit_second', edit: { kind: 'addAsset', asset: { id: 'asset_new', name: 'Icon', mediaType: 'image/png' } }, files: [3] }
  const second = Buffer.concat([Buffer.from(JSON.stringify(head) + '\n'), Buffer.from([0, 1, 255])])
  for (const body of [first, first, second]) expect((await app.edit(body)).status).toBe(202)
  expect((await app.edit(rename('Different', 'edit_first'))).status).toBe(409)
  expect((await app.edit('malformed')).status).toBe(400)
  const state = await snapshot(await app.get(path + '/live'))
  expect(state.document.nodes).toEqual({ b: { id: 'b', text: 'é' } })
  expect(state.guests).toBeUndefined()
  expect(state.git).toBeUndefined()
  expect(state.cloudEdits).toEqual([first.toString('base64'), second.toString('base64')])
  const preview = await app.get(path + '/live', { 'X-Sheet-Stream': 'once' })
  expect(preview.headers.get('X-Sheet-Sync')).toBe('cloud')
  expect(await preview.text()).toBe(data(state))
  const down = await app.connect()
  try {
    await Bun.sleep(100)
    expect(app.saved.map(s => s.body)).toEqual([first, second])
    expect(app.saved.every(s => !s.auth && s.replay.browserId === app.browser.id && s.replay.acceptedAt <= Date.now())).toBeTrue()
    const live = await app.get(path + '/live')
    expect(live.headers.has('X-Sheet-Sync')).toBeFalse()
    await live.text()
  } finally { await down() }
  expect((await snapshot(await app.get(path + '/live'))).cloudEdits).toEqual([])
})

test('compressed answers keep a readable cloud copy, which stands in for a slow desktop until it answers', async () => {
  const app = library()
  app.desktop.gzip = true
  const down = await app.connect()
  try {
    await app.pair()
    const packed = await app.get('/library')
    expect(packed.headers.get('Content-Encoding')).toBe('gzip')
    expect(await packed.text()).toContain('"name":"Draft"')
    await Bun.sleep(100)
    app.desktop.wait = 5000
    const copy = await app.get('/library')
    expect(copy.headers.get('X-Sheet-Sync')).toBe('cloud')
    // The copy ends once the desktop is back, so the browser asks again.
    expect(await copy.text()).toContain('"name":"Draft"')
    // It ends too when the desktop gives up on the request.
    app.desktop.fail = true
    const failed = await app.get('/library')
    expect(failed.headers.get('X-Sheet-Sync')).toBe('cloud')
    await failed.text()
    // A refusal that comes late still ends access to the copies.
    app.desktop.fail = false
    app.desktop.status = 403
    await (await app.get('/library')).text()
    app.desktop.wait = 0
    expect((await app.get('/library')).status).toBe(403)
  } finally { await down() }
  expect((await app.get('/library')).status).toBe(503)
}, 30000)

test('added kits stay with the desktop closed, until they are removed', async () => {
  const app = library()
  app.kits.push({ id: 'acme', at: 1 })
  const open = await app.connect()
  await app.pair()
  await (await app.get('/library')).text()
  expect(await (await app.get('/kit/acme')).text()).toBe('packed kit')
  await open()
  expect((await snapshot(await app.get('/library'))).kits).toEqual([{ id: 'acme', at: 1 }])
  expect(await (await app.get('/kit/acme')).text()).toBe('packed kit')
  for (const route of ['/kits', '/kit/acme/delete']) expect((await app.post(route)).status).toBe(503)
  app.kits.pop()
  const down = await app.connect()
  await (await app.get('/library')).text()
  await down()
  expect((await app.get('/kit/acme')).status).toBe(404)
})

test('a dropped acknowledgement retries the original id; a refusal is recoverable and blocks dependent writes', async () => {
  const app = library()
  await app.prepare()
  const first = rename('Keep', 'edit_retry')
  for (const body of [first, rename('Later', 'edit_later')]) expect((await app.edit(body)).status).toBe(202)
  const lost = await app.connect(undefined, () => null)
  await Bun.sleep(100)
  await lost()
  const close = await app.connect(undefined, () => 409)
  try {
    await Bun.sleep(100)
    expect(app.saved.map(s => s.body)).toEqual([first, first])
    const live = await app.get(path + '/live')
    expect(live.headers.get('X-Sheet-Conflict')).toBe('1')
    await live.text()
    const recovered = await (await app.get(path + '/recovery')).json()
    expect(recovered.edits.length).toBe(2)
  } finally { await close() }
  expect((await app.edit(rename('Dependent', 'edit_dependent'))).status).toBe(503)
})

test('a removed pairing cannot retrieve snapshots or replay pending edits', async () => {
  const app = library()
  await app.prepare()
  expect((await app.edit(rename('Not applied', 'edit_cancel'))).status).toBe(202)
  const down = await app.connect([])
  await down()
  expect(app.saved.length).toBe(0)
  expect((await app.get('/library')).status).not.toBe(200)
  expect((await app.get(path + '/recovery')).status).toBe(403)
})

test('a relay-only pairing cannot opt itself in through request headers', async () => {
  const app = library()
  app.browser.sync = false
  await app.prepare()
  expect((await app.get('/library')).status).toBe(503)
  expect((await app.edit(rename('No copy', 'edit_disabled'))).status).toBe(503)
  expect((await app.get(path + '/recovery')).status).toBe(403)
  expect((await app.get('/recovery')).status).toBe(403)
})

test('a relay-only browser still logs out through its online desktop', async () => {
  const app = library()
  app.browser.sync = false
  const asked = []
  const desktop = await mirroring(app, ({ id }, send) => {
    send({ id, status: 200 })
    send({ id, done: true })
  }, asked)
  try {
    const response = await app.post('/logout', null, { Authorization: app.headers.Authorization })
    expect(response.status).toBe(200)
    expect(asked.map(call => call.path)).toEqual(['/logout'])
  } finally { await desktop.close() }
})

test('expiry ends browser access but not previously accepted writes', async () => {
  const app = library()
  app.browser.expiresAt = Date.now() + 1500
  await app.prepare()
  expect((await app.edit(rename('Before expiry', 'edit_valid'))).status).toBe(202)
  await Bun.sleep(app.browser.expiresAt - Date.now() + 80)
  expect((await app.get('/library')).status).not.toBe(200)
  expect((await app.edit(rename('Expired', 'edit_late'))).status).not.toBe(202)
  const close = await app.connect()
  await close()
  expect(app.saved.length).toBe(1)
})

test('the desktop mirrors unseen designs and their assets even without a browser stream', async () => {
  const app = library()
  const close = await app.connect(undefined, undefined, true)
  await close()
  const list = await snapshot(await app.get('/library'))
  expect(list.language).toBe('ko')
  expect((await snapshot(await app.get(path + '/live'))).document.name).toBe('Never opened')
  expect(await (await app.get('/image', { 'X-Sheet-Image': encodeURIComponent('/api/asset/hero') })).text()).toBe('hero pixels')
})

test('create, edit, share and delete work with the desktop closed and replay in order', async () => {
  const app = library()
  await app.prepare()
  const created = '/design/design_new'
  const make = JSON.stringify({ id: 'design_new', name: 'Created from web' })
  for (let i = 0; i < 2; i++) expect((await app.post('/designs', make)).status).toBe(202)
  expect((await snapshot(await app.get(created + '/live'))).document.name).toBe('Created from web')
  expect((await app.post(created + '/edit', rename('Updated', 'edit_rename'))).status).toBe(202)
  expect((await app.post(created + '/visibility', 'true')).status).toBe(202)
  const list = await snapshot(await app.get('/library'))
  expect(list.designs.find(d => d.id === 'design_new').name).toBe('Updated')
  expect(list.public).toEqual(['design_new'])
  expect((await app.post(path + '/delete', '')).status).toBe(202)
  expect((await app.get(path + '/live')).status).toBe(410)
  expect((await snapshot(await app.get('/library'))).designs.map(d => d.id)).toEqual(['design_new'])
  const replayed = Promise.withResolvers()
  const close = await app.connect(undefined, req => {
    if (req.path === path + '/delete') replayed.resolve()
    return 200
  })
  try { await replayed.promise } finally { await close() }
  expect(app.saved.map(s => s.path)).toEqual(['/designs', created + '/edit', created + '/visibility', path + '/delete'])
  expect(app.saved.map(s => s.replay.seq)).toEqual([1, 2, 3, 4])
})

test('an over-limit edit is not acknowledged or added to the journal', async () => {
  const app = library()
  await app.prepare()
  expect((await app.edit(Buffer.alloc(4 * 1024 * 1024 + 1))).status).toBe(507)
  expect((await snapshot(await app.get(path + '/live'))).cloudEdits).toEqual([])
})

test('cloud previews include unsent changes and invalid names never reach the journal', async () => {
  const app = library()
  await app.prepare()
  for (const name of [' ', 'a\nb', 'x'.repeat(201)]) {
    expect((await app.post('/designs', JSON.stringify({ id: 'design_invalid', name }))).status).toBe(400)
    expect((await app.edit(rename(name, 'edit_invalid'))).status).toBe(400)
  }
  const edit = rename('New title', 'edit_title')
  expect((await app.edit(edit)).status).toBe(202)
  const preview = await app.get(path + '/thumbnail')
  expect(preview.status).toBe(203)
  const state = await preview.json()
  expect(state.document.nodes.b.text).toBe('é')
  expect(state.cloudEdits).toEqual([edit.toString('base64')])
})

/** A desktop that sends copies in parts, as the current app does. */
async function mirroring(app, answer, asked = []) {
  const secret = app.secret
  const ws = new WebSocket(origin.replace('http:', 'ws:') + '/connect', { headers: { Authorization: `Bearer ${secret}`, 'CF-Connecting-IP': app.ip } })
  ws.binaryType = 'arraybuffer'
  const heard = []
  const waiting = []
  const send = object => ws.send(JSON.stringify(object))
  const until = async match => {
    for (;;) {
      const at = heard.findIndex(match)
      if (at >= 0) return heard.splice(at, 1)[0]
      await new Promise(resolve => waiting.push(resolve))
    }
  }
  ws.onmessage = ({ data }) => {
    if (typeof data !== 'string') return
    const message = JSON.parse(data)
    if (message.path) asked.push(message)
    if (message.ready) answer?.(message, send, ws)
    heard.push(message)
    for (const wake of waiting.splice(0)) wake()
  }
  await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = reject })
  send({ sync: 1, browsers: app.browsers ?? [app.browser], mirrorVersion: 1, parts: 1, receipts: app.receipts ?? 1, logOut: 1 })
  /** One copy, 64 KB at a time, each part taken before the next. */
  const copy = async (head, body) => {
    const bytes = Buffer.from(body)
    for (let at = 0; at === 0 || at < bytes.length; at += 65536) {
      ws.send(Buffer.concat([Buffer.alloc(4), Buffer.from(JSON.stringify({ ...head, at, size: bytes.length }) + '\n'), bytes.subarray(at, at + 65536)]))
      await until(message => message.ack)
    }
  }
  const close = () => new Promise(resolve => { ws.onclose = resolve; ws.close() })
  return { send, until, copy, close }
}

const live = (name, nodes = {}) => JSON.stringify({ document: { id: 'design_test', name, nodes }, turn: 1 })
const list = revision => JSON.stringify({ designs: [{ id: 'design_test', name: 'Mirrored', revision }], public: [], accent: 'blue', language: 'en' })

test('the desktop is told what the cloud holds and sends large copies in parts', async () => {
  const app = library()
  await app.prepare()
  const desktop = await mirroring(app)
  const first = await desktop.until(message => message.mirror)
  expect(first.parts).toBe(true)
  expect(first.room).toBeGreaterThan(1024 * 1024)
  expect(first.have['/library']).toBeUndefined()
  const hero = Buffer.alloc(200000, 7)
  await desktop.copy({ copy: '/library', tag: 'list-1' }, list(3))
  await desktop.copy({ copy: path + '/live', tag: 'doc-1' }, live('Mirrored', { a: { id: 'a', text: 'x'.repeat(100000) } }))
  await desktop.copy({ asset: 'hero', type: 'image/png', tag: 'hero' }, hero)
  await desktop.copy({ copy: path + '/thumbnail', type: 'image/png', tag: '3.abc' }, 'thumb')

  expect(first.settlements).toBeTrue()
  desktop.send({ shown: ['hero'], settlement: 127, complete: true })
  const { stored, room, settlement } = await desktop.until(message => message.stored)
  expect(settlement).toBe(127)
  expect(stored).toEqual({ 'asset:hero': 'hero' })
  expect(room).toBeLessThan(first.room - hero.length)

  // The computer is on and answers nothing, so these can only be the cloud's own.
  const [picture, thumbnail] = await Promise.all([
    app.get('/image', { 'X-Sheet-Image': 'asset:hero' }),
    app.get(path + '/thumbnail', { 'X-Sheet-Revision': '3' }),
  ])
  expect(Buffer.from(await picture.arrayBuffer()).equals(hero)).toBeTrue()
  expect(thumbnail.headers.get('X-Sheet-Revision')).toBe('3')
  expect(await thumbnail.text()).toBe('thumb')
  expect((await (await app.get('/copy/library')).json()).designs[0].name).toBe('Mirrored')
  const copy = await (await app.get('/copy' + path)).json()
  expect(copy.document.nodes.a.text.length).toBe(100000)
  expect(copy.cloudEdits).toEqual([])
  expect((await app.get('/copy/design/other')).status).toBe(404)
  expect((await app.get('/copy/library', { 'X-Sheet-Sync': '0' })).status).toBe(404)
  await desktop.close()

  const again = await mirroring(app)
  const { have } = await again.until(message => message.mirror)
  expect(have['/library']).toBe('list-1')
  expect(have[path + '/live']).toBe('doc-1')
  expect(have['asset:hero']).toBe('hero')
  expect(have[path + '/thumbnail']).toBe('3.abc')
  await again.close()
})

test('only an explicitly complete inventory may discard pictures', async () => {
  const app = library()
  const desktop = await mirroring(app)
  try {
    await desktop.until(message => message.mirror)
    await desktop.copy({ copy: '/library', tag: 'l' }, list(1))
    await desktop.copy({ copy: path + '/live', tag: 'd' }, live('Mirrored'))
    await desktop.copy({ asset: 'hero', type: 'image/png', tag: 'v1' }, 'pixels')
    for (const inventory of [{ complete: false }, { shown: [] }, { complete: false, shown: [] }]) {
      desktop.send({ ...inventory, settlement: 123 })
      const answer = await desktop.until(message => message.settlement === 123)
      expect(answer.stored).toEqual({ 'asset:hero': 'v1' })
    }
    desktop.send({ complete: true, shown: [], settlement: 124 })
    expect((await desktop.until(message => message.settlement === 124)).stored).toEqual({})
  } finally { await desktop.close() }
})

test('a replay receipt retires only delivered edits covered by the matching copy', async () => {
  const app = library()
  const copy = path + '/live'
  const first = await mirroring(app)
  await first.until(message => message.mirror)
  await first.copy({ copy: '/library', tag: 'list' }, list(1))
  await first.copy({ copy, tag: 'doc' }, live('Mirrored'))
  await first.close()
  const a = rename('Mirrored', 'already_applied'), b = rename('Mirrored', 'later')
  for (const edit of [a, b]) expect((await app.edit(edit)).status).toBe(202)
  expect((await app.post(path + '/visibility', 'false')).status).toBe(202)
  const lost = await mirroring(app)
  await lost.until(message => message.ready)
  await lost.close()
  const desktop = await mirroring(app, ({ id }, send) => {
    send({ id, status: 200 })
    send({ id, done: true })
  })
  try {
    const { have, receipts } = await desktop.until(message => message.mirror)
    expect(have[copy]).toBe('doc')
    expect(receipts).toEqual({ [copy]: 2, '/library': 3 })
    const edits = async () => {
      desktop.send({ complete: false, settlement: 1 })
      await desktop.until(message => message.stored)
      return (await (await app.get('/copy' + path)).json()).cloudEdits
    }
    desktop.send({ copy, tag: 'old', through: 2 })
    expect(await edits()).toEqual([a.toString('base64'), b.toString('base64')])
    desktop.send({ copy, tag: 'doc', through: 1 })
    expect(await edits()).toEqual([b.toString('base64')])
    desktop.send({ copy, tag: 'doc', through: receipts[copy] })
    desktop.send({ copy: '/library', tag: 'list', through: receipts['/library'] })
    expect(await edits()).toEqual([])
  } finally { await desktop.close() }
  const again = await mirroring(app)
  expect((await again.until(message => message.mirror)).receipts).toEqual({})
  await again.close()
})

test('full copies and matching turns retire only the replay sequences they cover', async () => {
  const app = library()
  await app.prepare()
  const copy = path + '/live'
  const first = rename('First', 'first'), second = rename('Second', 'second')
  for (const body of [first, second]) expect((await app.edit(body)).status).toBe(202)
  expect((await app.post(path + '/visibility', 'true')).status).toBe(202)
  const desktop = await mirroring(app, ({ id }, send) => {
    send({ id, status: 200 })
    send({ id, done: true })
  })
  try {
    const { receipts } = await desktop.until(message => message.mirror)
    // The initial copies were captured from streams and have no tags.
    expect(receipts).toEqual({ [copy]: 2, '/library': 3 })
    const current = async () => (await (await app.get('/copy' + path)).json()).cloudEdits
    const visible = async () => (await (await app.get('/copy/library')).json()).public
    for (let i = 0; i < 2; i++) {
      await desktop.copy({ copy, tag: 'first', through: 1 }, live('First'))
      expect(await current()).toEqual([second.toString('base64')])
    }
    await desktop.copy({ copy: '/library', tag: 'list', through: 2 }, list(2))
    expect(await visible()).toEqual(['design_test'])
    await desktop.copy({ copy, tag: 'second', through: 2 }, JSON.stringify({ ...JSON.parse(live('Second')), turn: 2 }))
    await desktop.copy({ copy: '/library', tag: 'new-list', through: 3 }, list(3))
    expect(await current()).toEqual([])
    expect(await visible()).toEqual([])
  } finally { await desktop.close() }
})

test('an older desktop is asked to resend just the copies needed to retire delivered work', async () => {
  const app = library()
  app.receipts = 0
  const first = await mirroring(app)
  await first.until(message => message.mirror)
  await first.copy({ copy: '/library', tag: 'list' }, list(1))
  await first.copy({ copy: path + '/live', tag: 'doc' }, live('Mirrored'))
  await first.copy({ copy: path + '/thumbnail', tag: '1.t' }, 'thumbnail')
  await first.close()
  expect((await app.edit(rename('Mirrored', 'duplicate'))).status).toBe(202)
  const desktop = await mirroring(app, ({ id }, send) => {
    send({ id, status: 200 })
    send({ id, done: true })
  })
  try {
    const { have } = await desktop.until(message => message.mirror)
    expect(have).toEqual({ [path + '/thumbnail']: '1.t' })
    await desktop.copy({ copy: path + '/live', tag: 'doc' }, live('Mirrored'))
    expect((await (await app.get('/copy' + path)).json()).cloudEdits).toEqual([])
  } finally { await desktop.close() }
})

test('logging out works at once with the desktop closed, after its queued edits', async () => {
  const app = library()
  await app.prepare()
  expect((await app.edit(rename('Last words', 'edit_out'))).status).toBe(202)
  expect((await app.post('/logout')).status).toBe(200)
  expect((await app.get('/library')).status).toBe(403)
  expect((await app.get('/copy/library')).status).toBe(403)
  expect((await app.get('/library', { 'X-Sheet-Sync': '0' })).status).toBe(403)
  let replayed = false
  const desktop = await mirroring(app, ({ id }, send) => {
    replayed = true
    send({ id, status: 200, mime: 'application/json' })
    send({ id, done: true })
  })
  const { ended } = await desktop.until(message => message.ended)
  expect(ended).toEqual([app.browser.hash])
  expect(replayed).toBe(true)
  // Until the desktop drops it from its list, the token stays dead.
  expect((await app.get('/library')).status).toBe(403)
  await desktop.close()
})

test('logging out with the desktop open tells it straight away', async () => {
  const app = library()
  await app.prepare()
  const desktop = await mirroring(app)
  await desktop.until(message => message.mirror)
  expect((await app.post('/logout')).status).toBe(200)
  expect((await desktop.until(message => message.ended)).ended).toEqual([app.browser.hash])
  expect((await app.get('/copy/library')).status).toBe(403)
  await desktop.close()
})

test('a refused replay survives logout, roster removal and pairing another browser', async () => {
  const app = library()
  await app.prepare()
  const head = { id: 'edit_kept', edit: { kind: 'addAsset', asset: { id: 'cover', name: 'Cover', mediaType: 'image/png' } }, files: [3] }
  const edit = Buffer.concat([Buffer.from(JSON.stringify(head) + '\n'), Buffer.from([0, 1, 255])])
  expect((await app.edit(edit)).status).toBe(202)
  expect((await app.post('/logout')).status).toBe(200)
  const desktop = await mirroring(app, ({ id }, send) => {
    send({ id, status: 410 })
    send({ id, done: true })
  })
  expect((await desktop.until(message => message.ended)).ended).toEqual([app.browser.hash])
  desktop.send({ sync: 1, browsers: [], pendingRemoval: app.browser.id })
  await desktop.until(message => message.removed)
  await desktop.close()
  const token = random()
  const down = await app.connect([{ ...app.browser, id: 'another', hash: digest(token) }])
  try {
    const recovery = path + '/recovery'
    const auth = { Authorization: `Bearer ${app.device}.${token}` }
    expect((await app.get(recovery)).status).toBe(403)
    expect((await app.get('/recovery')).status).toBe(403)
    expect((await app.get('/recovery/batches')).status).toBe(403)
    expect((await app.get('/recovery/1-1')).status).toBe(403)
    expect((await app.get('/recovery', { ...auth, 'X-Sheet-Sync': '0' })).status).toBe(403)
    // A 410 closes the editor. Home still offers the bytes without any design or library copy.
    expect((await app.get('/copy' + path, auth)).status).toBe(404)
    const home = await app.get('/recovery', auth)
    expect(await home.json()).toEqual([{ design: 'design_test', edits: [edit.toString('base64')] }])
    const response = await app.get(recovery, auth)
    expect((await response.json()).edits).toEqual([edit.toString('base64')])
    for (const url of ['/recovery', recovery]) {
      expect(await (await app.get(url + '/batches', auth)).json()).toEqual([{ first: 1, last: 1, count: 1, bytes: edit.length }])
      const file = await (await app.get(url + '/1-1', auth)).json()
      expect((url === recovery ? file : file[0]).edits).toEqual([edit.toString('base64')])
      expect((await app.get(url + '/2-2', auth)).status).toBe(204)
      expect((await app.get(url + '/2-1', auth)).status).toBe(400)
    }
  } finally { await down() }
})

test('a cloud logout without a sync header retires refusals before the desktop removes the browser', async () => {
  const app = library()
  await app.prepare()
  expect((await app.get('/recovery')).status).toBe(204)
  const first = rename('First', 'original')
  const create = JSON.stringify({ id: 'design_other', name: 'Other' })
  expect((await app.edit(first)).status).toBe(202)
  expect((await app.post(path + '/delete')).status).toBe(202)
  expect((await app.post('/designs', create)).status).toBe(202)
  const token = random()
  const other = { ...app.browser, id: 'other', hash: digest(token) }
  const auth = { Authorization: `Bearer ${app.device}.${token}`, 'X-Sheet-Sync': '1' }
  app.browsers = [app.browser, other]
  const asked = []
  const desktop = await mirroring(app, ({ id }, send, ws) => {
    const request = asked.find(call => call.id === id)
    if (request.path === path + '/live') {
      send({ id, status: 200, mime: 'text/event-stream' })
      const event = Buffer.from('....:\n\n')
      event.writeUInt32BE(id)
      return ws.send(event)
    }
    send({ id, status: request.replay ? 409 : 200 })
    send({ id, done: true })
  }, asked)
  try {
    await desktop.until(message => message.mirror)
    expect((await (await app.get('/copy' + path, auth)).json()).cloudConflict).toBeTrue()
    const open = await app.get(path + '/live', auth)
    expect(open.headers.get('X-Sheet-Conflict')).toBe('1')
    const streamId = asked.at(-1).id
    const noSync = { Authorization: app.headers.Authorization }
    expect((await app.post('/logout', null, noSync)).status).toBe(200)
    expect(asked.some(call => call.path === '/logout')).toBeFalse()
    await desktop.until(message => message.id === streamId && message.cancel)
    expect(await open.text()).toBe(':\n\n')
    const reconnected = await app.get(path + '/live', auth)
    expect(reconnected.headers.has('X-Sheet-Conflict')).toBeFalse()
    desktop.send({ id: asked.at(-1).id, done: true })
    await reconnected.text()
    expect((await desktop.until(message => message.ended)).ended).toEqual([app.browser.hash])
    expect((await app.get('/recovery')).status).toBe(403)
    desktop.send({ sync: 1, browsers: [other], pendingRemoval: app.browser.id })
    await desktop.until(message => message.removed)
  } finally { await desktop.close() }
  expect((await snapshot(await app.get(path + '/live', auth))).cloudConflict).toBeFalse()
  // The retired ids and attachments stay downloadable even when another browser reuses the ids.
  expect((await app.post(path + '/edit', rename('Retry', 'original'), auth)).status).toBe(202)
  expect((await app.post(path + '/delete', null, auth)).status).toBe(202)
  expect((await app.post('/designs', create, auth)).status).toBe(202)
  expect(await (await app.get('/recovery', auth)).json()).toEqual([
    { design: 'design_other', edits: [Buffer.from(create).toString('base64')] },
    { design: 'design_test', edits: [first.toString('base64'), ''] },
  ])
})

test('a full journal still counts pending logout edits, then frees their space on refusal', async () => {
  const app = library()
  await app.prepare()
  const token = random()
  const other = { ...app.browser, id: 'other', hash: digest(token) }
  const auth = { Authorization: `Bearer ${app.device}.${token}`, 'X-Sheet-Sync': '1' }
  const down = await app.connect([app.browser, other])
  await down()
  const payload = Buffer.alloc(4 * 1024 * 1024 - 256, 7)
  for (const id of ['one', 'two']) {
    const head = { id, edit: { kind: 'addAsset' }, files: [payload.length] }
    expect((await app.edit(Buffer.concat([Buffer.from(JSON.stringify(head) + '\n'), payload]))).status).toBe(202)
  }
  expect((await app.post('/logout')).status).toBe(200)
  const next = Buffer.concat([Buffer.from('{"id":"three","edit":{"kind":"addAsset"},"files":[1024]}\n'), Buffer.alloc(1024)])
  expect((await app.post(path + '/edit', next, auth)).status).toBe(507)
  app.browsers = [app.browser, other]
  const desktop = await mirroring(app, ({ id }, send) => {
    send({ id, status: 409 })
    send({ id, done: true })
  })
  await desktop.until(message => message.ended)
  await desktop.close()
  expect((await app.post(path + '/edit', next, auth)).status).toBe(202)
  const batches = await (await app.get('/recovery/batches', auth)).json()
  expect(batches.map(b => [b.first, b.last])).toEqual([[1, 1], [2, 2]])
  expect((await app.get('/recovery/1-2', auth)).status).toBe(413)
  for (const { first, last } of batches.reverse()) {
    const recovery = await (await app.get(`/recovery/${first}-${last}`, auth)).json()
    expect(recovery[0].edits).toHaveLength(1)
    expect(Buffer.from(recovery[0].edits[0], 'base64').subarray(-payload.length).equals(payload)).toBeTrue()
  }
})

test('an older desktop lets a logged out browser back in no more than a new one does', async () => {
  const app = library()
  await app.prepare()
  expect((await app.post('/logout')).status).toBe(200)
  const down = await app.connect()
  expect((await app.get('/library')).status).toBe(403)
  await down()
})

test('a stored picture is confirmed by an open desktop, and a replaced one is fetched', async () => {
  const app = library()
  await app.prepare()
  let current = 'v1'
  const asked = []
  const desktop = await mirroring(app, ({ id }, send, ws) => {
    const same = asked.at(-1).have === current
    if (same) send({ id, status: 304, mime: 'image/png' })
    else {
      send({ id, status: 200, mime: 'image/png', version: current })
      const body = Buffer.from('....new pixels')
      body.writeUInt32BE(id)
      ws.send(body)
    }
    send({ id, done: true })
  }, asked)
  await desktop.until(message => message.mirror)
  await desktop.copy({ asset: 'hero', type: 'image/png', tag: 'v1' }, 'old pixels')
  const get = async () => (await app.get('/image', { 'X-Sheet-Image': 'asset:hero' })).text()
  expect(await get()).toBe('old pixels')
  expect(asked.at(-1).have).toBe('v1')
  current = 'v2'
  expect(await get()).toBe('new pixels')
  // The answer took the old one's place, with its version.
  expect(await get()).toBe('new pixels')
  expect(asked.at(-1).have).toBe('v2')
  await desktop.close()
  expect(await get()).toBe('new pixels')
})

test('with the desktop closed, a thumbnail of another revision gives way to the design itself', async () => {
  const app = library()
  await app.prepare()
  const desktop = await mirroring(app)
  await desktop.until(message => message.mirror)
  await desktop.copy({ copy: path + '/live', tag: 'doc' }, live('Newer'))
  await desktop.copy({ copy: path + '/thumbnail', type: 'image/png', tag: '3.abc' }, 'thumb')
  await desktop.close()
  expect((await app.get(path + '/thumbnail', { 'X-Sheet-Revision': '3' })).status).toBe(200)
  const newer = await app.get(path + '/thumbnail', { 'X-Sheet-Revision': '4' })
  expect(newer.status).toBe(203)
  expect((await newer.json()).document.name).toBe('Newer')
})

test('an online thumbnail validates the pictures too, even at the same revision', async () => {
  const app = library()
  const asked = []
  let version = '3.first'
  const desktop = await mirroring(app, ({ id }, send, ws) => {
    if (asked.at(-1).have === version) send({ id, status: 304 })
    else {
      send({ id, status: 200, mime: 'image/png', version, revision: 3 })
      const body = Buffer.from('....new thumbnail')
      body.writeUInt32BE(id)
      ws.send(body)
    }
    send({ id, done: true })
  }, asked)
  await desktop.until(message => message.mirror)
  const key = path + '/thumbnail'
  await desktop.copy({ copy: key, tag: version }, 'old thumbnail')
  const get = () => app.get(key, { 'X-Sheet-Revision': '3' })
  expect(await (await get()).text()).toBe('old thumbnail')
  expect(asked.at(-1).have).toBe(version)
  version = '3.replaced'
  expect(await (await get()).text()).toBe('new thumbnail')
  expect(await (await get()).text()).toBe('new thumbnail')
  expect(asked.at(-1).have).toBe(version)
  await desktop.close()
  expect(await (await get()).text()).toBe('new thumbnail')
})

test('a missing design is retryable, and only a confirmed empty thumbnail gives 204', async () => {
  const app = library()
  const first = await mirroring(app)
  await first.until(message => message.mirror)
  await first.copy({ copy: '/library', tag: 'library' }, list(3))
  await first.close()
  const get = () => app.get(path + '/thumbnail', { 'X-Sheet-Revision': '3' })
  expect((await get()).status).toBe(503)
  const next = await mirroring(app)
  await next.until(message => message.mirror)
  await next.copy({ copy: path + '/live', tag: 'document' }, live('Empty'))
  await next.copy({ copy: path + '/thumbnail', tag: '3.empty' }, '')
  await next.close()
  expect((await get()).status).toBe(204)
})

test('thumbnails make way for pictures, and pictures only make way for designs that fit', async () => {
  const app = library()
  const desktop = await mirroring(app)
  await desktop.until(message => message.mirror)
  const mb = n => Buffer.alloc(n * 1024 * 1024, 1)
  const designs = Array.from({ length: 21 }, (_, i) => ({ id: `d${i}`, name: 'd', revision: 1 }))
  await desktop.copy({ copy: '/library', tag: 'l' }, JSON.stringify({ designs, public: [], accent: 'blue', language: 'en' }))
  const design = (i, n) => {
    const snapshot = { document: { id: `d${i}`, nodes: {} }, turn: n, padding: '' }
    snapshot.padding = 'x'.repeat(n * 1024 * 1024 - JSON.stringify(snapshot).length)
    return desktop.copy({ copy: `/design/d${i}/live`, tag: String(n) }, JSON.stringify(snapshot))
  }
  const thumbnail = n => desktop.copy({ copy: '/design/d0/thumbnail', tag: '1.x' }, mb(n))
  const inventory = async (shown = ['hero']) => {
    desktop.send({ shown, complete: true })
    return desktop.until(message => message.stored)
  }
  try {
    for (let i = 0; i < 20; i++) await design(i, 3)
    await desktop.copy({ asset: 'hero', type: 'image/png', tag: 'v1' }, mb(2))
    const { room } = await inventory()
    expect(room).toBeLessThan(2 * 1024 * 1024)
    await thumbnail(3)
    expect((await inventory()).stored).toEqual({ 'asset:hero': 'v1' })

    // A thumbnail that fits must leave the same capacity available for the next picture.
    await thumbnail(1)
    expect((await inventory()).room).toBe(room)
    await desktop.copy({ asset: 'new', type: 'image/png', tag: 'v2' }, mb(1))
    expect((await inventory(['hero', 'new'])).stored).toEqual({ 'asset:hero': 'v1', 'asset:new': 'v2' })
    await inventory()

    // A little over 62 MiB are taken. Even without the picture, another 4 MiB would not fit.
    await design(20, 4)
    expect((await inventory()).stored).toEqual({ 'asset:hero': 'v1' })
    await design(20, 3)
    expect((await inventory()).stored).toEqual({})
  } finally { await desktop.close() }
}, 30000)
