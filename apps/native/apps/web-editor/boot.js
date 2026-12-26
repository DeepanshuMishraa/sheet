import init from './app.js'

const TOKEN = 'sheet-token'
const EXPIRES = 'sheet-expires'
const WEEK = 7 * 24 * 60 * 60 * 1000
const file = document.querySelector('script[data-wasm]').dataset
const find = (id) => document.getElementById(id)
const KEPT = 'sheet-kept'
const PROGRAM = 'sheet-program'
/** How long the program's download may bring nothing before it is started over. */
const STALLED = 20000
/** The home screen asks for this many thumbnails at once. */
const THUMBNAILS = 6
/** How often one that did not come is asked for again, and how long it rests first. It rests longer each time. */
const TRIES = 5
const REST = 2000

let failed = false
let owner = null

function show(id) {
  find('boot').hidden = false
  for (const screen of ['pair', 'loading', 'failed']) find(screen).hidden = screen !== id
}

function fail(reason) {
  failed = true
  find('reason').textContent = reason
  show('failed')
}

function browserName() {
  const agent = navigator.userAgent
  const name = [['Edg/', 'Edge'], ['OPR/', 'Opera'], ['Firefox/', 'Firefox'], ['Chrome/', 'Chrome'], ['Safari/', 'Safari']].find(([mark]) => agent.includes(mark))?.[1] ?? 'Browser'
  const system = [['iPhone', 'iPhone'], ['iPad', 'iPad'], ['Android', 'Android'], ['Mac', 'macOS'], ['Windows', 'Windows'], ['CrOS', 'ChromeOS'], ['Linux', 'Linux']].find(([mark]) => agent.includes(mark))?.[1]
  return system ? `${name} on ${system}` : name
}

/** `work`, or an error once it has taken `ms`: a browser's storage or graphics can stop answering. */
function within(ms, work, message) {
  let timer
  const late = new Promise((_, reject) => { timer = setTimeout(() => reject(new Error(message)), ms) })
  return Promise.race([work, late]).finally(() => clearTimeout(timer))
}

const pause = ms => new Promise(done => setTimeout(done, ms))

async function checkGraphics() {
  const enable = 'Turn on hardware acceleration in the browser’s settings, or open this page in a current version of Chrome, Edge or Safari.'
  if (!window.isSecureContext) throw new Error('Sheet needs a secure page. Open its https:// address.')
  if (!navigator.gpu) throw new Error(`This browser has no WebGPU, which Sheet draws with. ${enable}`)
  const adapter = await within(20000, navigator.gpu.requestAdapter().catch(() => null), 'The browser’s graphics aren’t answering. Restart the browser, then try again.')
  if (!adapter) throw new Error(`This browser’s WebGPU found no graphics card to use. ${enable}`)
}

function say(text) { find('first').firstElementChild.textContent = text }

/** How much of the program has arrived, on the bar and in words. */
function progress(bytes) {
  const done = Math.min(bytes / Number(file.size), 1) || 0
  find('bar').classList.toggle('known', bytes > 0 && done < 1)
  find('bar').style.setProperty('--done', done)
  say(done < 1 ? `Downloading the editor, ${Math.floor(done * 100)}%. This happens once per version.` : 'Starting the editor')
}

/** The program, from the network only the first time. The browser's own cache comes first because
 *  it keeps the compiled code too, but it may refuse a file this large, so a copy is kept as well. */
async function load() {
  const cached = await fetch(file.wasm, { cache: 'only-if-cached', mode: 'same-origin' }).catch(() => null)
  if (cached?.ok) return WebAssembly.compileStreaming(cached)
  const store = await within(3000, caches.open(PROGRAM)).catch(() => null)
  const held = store && await within(3000, store.match(file.wasm)).catch(() => null)
  if (held) return WebAssembly.compileStreaming(held)
  for (let tries = 1; ; tries++) {
    try {
      return await download(store)
    } catch (error) {
      if (error.final) throw error
      if (tries === 5) throw new Error('The editor could not be downloaded. Check your connection, then try again.')
      find('bar').classList.remove('known')
      say('The connection dropped. Trying again')
      await pause(1000 * tries)
    }
  }
}

/** One try at the program. It is given up when nothing arrives for a while, which would otherwise never end. */
async function download(store) {
  const stop = new AbortController()
  let timer
  const heard = () => {
    clearTimeout(timer)
    timer = setTimeout(() => stop.abort(), STALLED)
  }
  heard()
  try {
    progress(0)
    const response = await fetch(file.wasm, { signal: stop.signal })
    if (!response.ok) throw Object.assign(new Error(`Sheet could not be loaded (HTTP ${response.status}). Reload the page to try again.`), { final: response.status < 500 && response.status !== 429 })
    const counted = count(response.clone(), heard).finally(() => clearTimeout(timer))
    const copy = store && response.clone()
    const [program] = await Promise.all([WebAssembly.compileStreaming(response), counted])
    if (copy) keepProgram(store, copy)
    return program
  } finally {
    clearTimeout(timer)
  }
}

async function count(response, heard) {
  let bytes = 0
  const reader = response.body.getReader()
  for (;;) {
    const { value, done } = await reader.read()
    if (done) return progress(Infinity)
    heard()
    progress(bytes += value.length)
  }
}

async function keepProgram(store, response) {
  try {
    const older = await store.keys()
    await store.put(file.wasm, response)
    for (const request of older) await store.delete(request)
  } catch {}
}

/** What this page was last shown, so the next visit starts with it. It goes with the pairing. */
const kept = {
  store: null,
  ended: false,
  open() { return this.store ??= this.find(owner) },
  /** Named after the pairing, so one library is never shown to another's. */
  async find(token) {
    const bytes = new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(token)))
    const name = `${KEPT}-${Array.from(bytes, n => n.toString(16).padStart(2, '0')).join('')}`
    await this.drop(name)
    return caches.open(name)
  },
  async drop(except) {
    for (const name of await caches.keys()) if (name.startsWith(KEPT) && name !== except) await caches.delete(name)
  },
  async read(key) {
    try {
      const found = await (await this.open()).match(`/kept/${key}`)
      return found && new Uint8Array(await found.arrayBuffer())
    } catch {}
  },
  async write(key, bytes) {
    // `bytes` is the editor's own memory until it is copied here.
    const body = bytes.slice()
    try {
      const store = await this.open()
      if (!this.ended && localStorage.getItem(TOKEN) === owner) await store.put(`/kept/${key}`, new Response(body))
    } catch {}
  },
  /** Drops what belongs to designs that are no longer listed. */
  async prune(designs) {
    const listed = new Set(designs)
    try {
      const store = await this.open()
      for (const request of await store.keys()) {
        const [, , kind, id] = new URL(request.url).pathname.split('/')
        if ((kind === 'design' || kind === 'thumbnail') && !listed.has(id)) await store.delete(request)
      }
    } catch {}
  },
  async clear() {
    this.store = null
    try {
      await within(2000, this.drop())
      return true
    } catch { return false }
  },
}

/** Requests the editor is sure to make, sent while it is still starting. */
const early = new Map()
// The guest is shared across tabs. A reconnect should replace only this page's stream.
const tab = Array.from(crypto.getRandomValues(new Uint8Array(16)), n => n.toString(16).padStart(2, '0')).join('')
function ask(path, token) {
  const headers = headersFor(token)
  if (path.endsWith('/live')) headers['X-Sheet-Stream'] = tab
  const guest = localStorage.getItem('sheet-guest')
  if (guest) headers['X-Sheet-Guest'] = guest
  else if (path !== '/library') return
  const stop = new AbortController()
  const response = fetch(path, { headers, cache: 'no-store', redirect: 'error', signal: stop.signal })
  response.catch(() => {})
  early.set(path, { response, stop })
  return response
}

function headersFor(token) {
  return { Authorization: `Bearer ${token}`, 'X-Sheet-Sync': '1' }
}

/** How long ago `ms` was, in the editor's words. */
function ago(ms) {
  const day = 86400
  const secs = Math.max(0, (Date.now() - ms) / 1000)
  const [unit, size] = [['m', 60, 3600], ['h', 3600, day], ['d', day, 7 * day], ['w', 7 * day, 30 * day], ['mo', 30 * day, 365 * day], ['y', 365 * day, Infinity]].find(([, , below]) => secs < below) ?? []
  return !unit || secs < 60 ? 'just now' : `${Math.floor(secs / size)}${unit} ago`
}

/** The designs, shown by the page itself while the editor is still on its way. */
const home = {
  shown: null,
  opened: null,
  urls: [],
  wanted: [],
  drawing: 0,
  /** The editor could take over. */
  ready: false,
  /** It has. */
  over: false,

  /** Follows the list from the quickest source to the most recent: this browser, the cloud, the desktop. */
  async start(token, answer) {
    this.token = token
    find('leave').hidden = false
    const live = answer.then(response => this.follow(response.clone()), () => {})
    const library = await within(2000, kept.read('library')).catch(() => null)
    // The desktop or the cloud may have been quicker than the browser's own storage.
    if (this.shown) return
    if (library) {
      window.sheetPage.library = library
      return this.show(library)
    }
    // An older relay has no such answer, and neither has a desktop on this network.
    const copy = fetch('/copy/library', { headers: headersFor(token), cache: 'no-store', signal: AbortSignal.timeout(10000) })
      .then(async response => {
        if (!response.ok || this.shown) return
        const bytes = new Uint8Array(await response.arrayBuffer())
        window.sheetPage.library ??= bytes
        if (!this.shown) this.show(bytes)
      })
    Promise.allSettled([copy, live])
  },

  /** The first list of the stream the editor goes on with. */
  async follow(response) {
    if (!response.ok) return
    const reader = response.body.getReader()
    const decoder = new TextDecoder()
    let text = ''
    try {
      while (!this.over) {
        const { value, done } = await reader.read()
        if (done) return
        text += decoder.decode(value, { stream: true })
        const list = text.split('\n\n').slice(0, -1).find(part => part.startsWith('data: '))
        if (list) return this.show(list.slice(6))
      }
    } finally {
      reader.cancel().catch(() => {})
    }
  },

  show(library) {
    if (this.over || failed) return
    let designs
    try { ({ designs } = JSON.parse(typeof library === 'string' ? library : new TextDecoder().decode(library))) } catch { return }
    if (!Array.isArray(designs)) return
    const key = JSON.stringify(designs)
    if (key === this.shown) return
    this.shown = key
    const cards = new Map(Array.from(find('grid').querySelectorAll('a'), card => [card.dataset.id, card]))
    // Visible cards have already been unobserved, even those still waiting for a request slot.
    const revisions = new Map(designs.map(({ id, revision }) => [id, String(revision)]))
    this.wanted = this.wanted.filter(card => revisions.get(card.dataset.id) === card.dataset.revision)
    for (const [id, card] of cards) if (!revisions.has(id)) this.sight?.unobserve(card)
    this.sight ??= new IntersectionObserver(seen => {
      for (const { target, isIntersecting } of seen) {
        if (!isIntersecting || !target.isConnected) continue
        this.sight.unobserve(target)
        this.recall(target)
      }
    }, { root: find('grid'), rootMargin: '200px' })
    find('grid').replaceChildren(...designs.map(({ id, name, revision, updatedAt }) => {
      const card = cards.get(id) ?? this.card(id)
      const [title, edited] = card.querySelectorAll('span')
      title.textContent = name
      edited.textContent = ago(updatedAt)
      if (card.dataset.revision !== String(revision)) {
        delete card.dataset.missed
        card.dataset.revision = revision
        this.sight.observe(card)
      }
      return card
    }))
  },

  card(id) {
    const card = document.createElement('a')
    const [device, key] = this.token.split('.')
    card.dataset.id = id
    card.href = key ? `/d/${device}/${id}` : `/design/${id}`
    card.append(document.createElement('span'), document.createElement('span'))
    card.addEventListener('click', event => {
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
      event.preventDefault()
      history.pushState(null, '', card.getAttribute('href'))
      place()
      if (!early.has(`/design/${id}/live`)) ask(`/design/${id}/live`, this.token)
      this.opened = id
      if (this.ready) return this.handOver()
    })
    return card
  },

  /** Show every visible cached picture without waiting for a network slot. Even a
   *  matching revision needs checking: a project can replace a picture in place. */
  async recall(card) {
    const { id, revision } = card.dataset
    const held = await within(2000, kept.read(`thumbnail/${id}`)).catch(() => null)
    if (this.over || !card.isConnected || card.dataset.revision !== revision) return
    const end = held?.indexOf(10) ?? -1
    if (end > 0) this.picture(card, held.subarray(end + 1))
    this.wanted.push(card)
    this.draw()
  },

  draw() {
    while (!this.over && this.drawing < THUMBNAILS && this.wanted.length) {
      const card = this.wanted.shift()
      const { revision } = card.dataset
      this.drawing++
      this.thumbnail(card).then(() => { delete card.dataset.missed }, () => {
        if (card.dataset.revision !== revision) return
        const missed = Number(card.dataset.missed ?? 0) + 1
        if (missed >= TRIES) return
        card.dataset.missed = missed
        setTimeout(() => {
          if (this.over || !card.isConnected || card.dataset.revision !== revision) return
          this.wanted.push(card)
          this.draw()
        }, REST * 2 ** (missed - 1))
      }).finally(() => {
        this.drawing--
        this.draw()
      })
    }
  },

  async thumbnail(card) {
    const { id, revision } = card.dataset
    const path = `/design/${id}/thumbnail`
    const key = `${path}?revision=${revision}`
    const stop = new AbortController()
    const answer = fetch(path, { headers: { ...headersFor(this.token), 'X-Sheet-Revision': revision }, cache: 'no-store', redirect: 'error', signal: stop.signal })
    // Let the editor use the same answer when it takes over. Release unclaimed
    // responses too, e.g. if someone scrolls past a card during startup.
    // Only the PNG is read here. Leave a cloud document for the editor alone.
    const shared = { response: answer.then(response => response.status === 200 ? response.clone() : response), stop }
    shared.response.catch(() => {})
    early.set(key, shared)
    const timeout = setTimeout(() => stop.abort(), 20000)
    try {
      await this.accept(card, revision, await answer)
    } catch (error) {
      if (early.get(key) === shared) early.delete(key)
      throw error
    } finally {
      clearTimeout(timeout)
    }
    setTimeout(() => {
      if (early.get(key) !== shared) return
      early.delete(key)
      stop.abort()
    }, 20000)
  },

  /** Kept as the editor keeps them: the revision on a line of its own, then the picture. */
  async accept(card, revision, response) {
    const { id } = card.dataset
    // The cloud may send the design itself, which only the editor can draw.
    if (response.status === 203) return
    if (response.status !== 200 && response.status !== 204) throw new Error(`HTTP ${response.status}`)
    const png = new Uint8Array(await response.arrayBuffer())
    if (!card.isConnected || card.dataset.revision !== revision) return
    const line = new TextEncoder().encode(`${response.headers.get('X-Sheet-Revision') ?? revision}\n`)
    const bytes = new Uint8Array(line.length + png.length)
    bytes.set(line)
    bytes.set(png, line.length)
    kept.write(`thumbnail/${id}`, bytes)
    this.picture(card, png)
  },

  picture(card, png) {
    if (this.over) return
    card.querySelector('img')?.remove()
    if (!png.length) return
    const image = new Image()
    image.alt = ''
    image.src = URL.createObjectURL(new Blob([png], { type: 'image/png' }))
    this.urls.push(image.src)
    card.prepend(image)
  },

  /** The editor draws from here on. Someone further down the list keeps their place until they
   *  open a design or come back up. */
  end() {
    this.ready = true
    const grid = find('grid')
    if (grid.scrollTop > 0 && location.pathname === '/') grid.addEventListener('scroll', () => { if (grid.scrollTop <= 0) this.handOver() })
    else this.handOver()
  },

  handOver() {
    if (this.over || failed) return
    // A question that is hidden with the page would still hold the keyboard and pointer.
    if (find('leaving').open) return find('leaving').addEventListener('close', () => this.handOver(), { once: true })
    place()
    this.over = true
    find('boot').hidden = true
    this.sight?.disconnect()
    find('grid').replaceChildren()
    for (const url of this.urls) URL.revokeObjectURL(url)
    // The editor read the address when it started, which may have changed since.
    if (this.opened) window.dispatchEvent(new PopStateEvent('popstate'))
  },
}

/** A design's address shows an empty canvas in place of the list. */
function place() {
  document.documentElement.classList.toggle('design', location.pathname !== '/')
  // The editor removes streams it takes over from early. Only cancel unclaimed designs we left.
  const design = /^\/(?:d\/[a-f0-9]{64}|design)\/([\w-]+)$/.exec(location.pathname)?.[1]
  for (const [path, { stop }] of early) {
    if (!path.endsWith('/live') || path === `/design/${design}/live`) continue
    early.delete(path)
    stop.abort()
  }
}

let leaving = false
const unasked = event => event.stopImmediatePropagation()

/** Ends the pairing on the desktop and in the cloud. When neither confirms it, nothing changes and
 *  the answer is false, so the person can try again or have it forgotten `onlyHere`. */
async function logOut(onlyHere) {
  if (leaving) return true
  leaving = true
  // It was asked already, with a word on unsaved edits.
  window.addEventListener('beforeunload', unasked, { capture: true })
  if (!onlyHere) {
    const response = await fetch('/logout', { method: 'POST', headers: headersFor(owner), signal: AbortSignal.timeout(8000) }).catch(() => null)
    // A 403 says the pairing had ended before.
    if (!response?.ok && response?.status !== 403) {
      window.removeEventListener('beforeunload', unasked, { capture: true })
      return leaving = false
    }
  }
  kept.ended = true
  const cleared = await forget(owner)
  // A fragment alone would keep the signed-out editor running on the home page.
  location.replace(cleared === false ? '/?cleanup=1' : '/')
  return true
}

function failedToLeave(failed) {
  const [, here, leave] = find('leaving').querySelectorAll('button')
  find('kept-pairing').hidden = here.hidden = !failed
  leave.textContent = failed ? 'Try again' : 'Log out'
}

function forget(token) {
  if (localStorage.getItem(TOKEN) !== token) return
  localStorage.removeItem(TOKEN)
  localStorage.removeItem(EXPIRES)
  return kept.clear()
}

function watchSession(token, expiresAt) {
  owner = token
  window.sheetPage.unpair = () => {
    // Logging out goes to the code screen by itself.
    if (leaving) return
    forget(token)
    // A shared design can still be viewed without being paired.
    location.replace(/^\/d\//.test(location.pathname) ? location.pathname : '/')
  }
  let timer
  function check() {
    clearTimeout(timer)
    const remaining = expiresAt - Date.now()
    if (remaining > 0 && localStorage.getItem(TOKEN) === token) {
      timer = setTimeout(check, Math.min(remaining, WEEK))
      return
    }
    forget(token)
    fail('This session has ended. Pair again to continue.')
    location.replace('/')
  }
  window.addEventListener('pageshow', check)
  document.addEventListener('visibilitychange', check)
  window.addEventListener('storage', event => {
    if (event.key === TOKEN || event.key === null) check()
  })
  check()
}

function askForCode() {
  // Retry after navigation, including a logout whose deletion failed or timed out.
  const cleanup = find('cleanup')
  if (location.search === '?cleanup=1') {
    cleanup.hidden = false
    history.replaceState(null, '', '/')
  }
  kept.clear().then(cleared => { cleanup.hidden = cleared })
  show('pair')
  const form = find('pair').querySelector('form')
  const alert = form.querySelector('[role=alert]')
  const button = form.querySelector('button')
  form.code.focus()
  form.code.addEventListener('input', () => {
    alert.textContent = ''
    const typed = form.code.value.toUpperCase().replace(/[^A-Z0-9]/g, '').slice(0, 8)
    if (form.code.selectionStart === form.code.value.length) form.code.value = typed.length > 4 ? `${typed.slice(0, 4)}-${typed.slice(4)}` : typed
  })
  return new Promise((paired) => {
    form.addEventListener('submit', async (event) => {
      event.preventDefault()
      if (button.disabled) return
      button.disabled = true
      try {
        const response = await fetch('/pair', { method: 'POST', signal: AbortSignal.timeout(12000), body: JSON.stringify({ code: form.code.value, name: browserName() }) })
        if (response.ok) {
          const { token, expiresAt: deadline = Date.now() + WEEK } = await response.json()
          const expiresAt = Math.min(deadline, Date.now() + WEEK)
          await kept.clear()
          localStorage.setItem(EXPIRES, String(expiresAt))
          localStorage.setItem(TOKEN, token)
          watchSession(token, expiresAt)
          if (!failed) show('loading')
          home.start(token, ask('/library', token))
          return paired()
        }
        alert.textContent = response.status === 403 ? await response.text() : 'Sheet on your computer is busy or closed. Try again in a moment.'
      } catch {
        alert.textContent = 'Sheet on your computer isn’t answering. Check that it is open.'
      }
      button.disabled = false
      form.code.select()
    })
  })
}

async function enter() {
  let link = /^\/d\/([0-9a-f]{64})\/([\w-]+)$/.exec(location.pathname)
  let token
  let expiresAt
  try {
    token = localStorage.getItem(TOKEN)
    expiresAt = Number(localStorage.getItem(EXPIRES))
    if (token && !(expiresAt > Date.now())) {
      if (link && token.startsWith(`${link[1]}.`)) {
        history.replaceState(null, '', '/')
        link = null
      }
      forget(token)
      token = null
    }
  } catch {
    if (!link) throw new Error('This browser blocks storage for this page, so it can’t stay paired. Allow cookies and site data, then try again.')
    token = null
  }
  if (link && !token?.startsWith(`${link[1]}.`)) {
    window.sheetPublic = `/public/${link[1]}/${link[2]}`
    return
  }
  if (token) {
    watchSession(token, expiresAt)
    const design = link?.[2] ?? /^\/design\/([\w-]+)$/.exec(location.pathname)?.[1]
    if (design) ask(`/design/${design}/live`, token)
    // The editor starts on what is kept while this is answered. It goes back to the code screen by
    // itself when the desktop has removed this browser.
    const answer = ask('/library', token)
    await home.start(token, answer)
    answer.then(({ status }) => { if (status === 403) window.sheetPage.unpair() }, () => {})
    return
  }
  await askForCode()
}

// Don't make a page that just came back online wait out its retry timer.
const retries = new Set()
function retryNow() {
  for (const resume of retries) resume()
}
window.addEventListener('online', retryNow)
document.addEventListener('visibilitychange', () => { if (!document.hidden) retryNow() })

/** The editor calls these: `ready` once it draws, `fail` if the graphics card stops. */
window.sheetPage = {
  ready: () => {
    if (failed || home.ready) return
    clearTimeout(slow)
    home.end()
  },
  logOut,
  tab: () => tab,
  retryNow,
  retry: ms => new Promise(resolve => {
    const resume = () => {
      clearTimeout(timer)
      retries.delete(resume)
      resolve()
    }
    const timer = setTimeout(resume, ms)
    retries.add(resume)
  }),
  fail,
  read: key => kept.read(key),
  write: (key, bytes) => { kept.write(key, bytes) },
  end: () => {
    kept.ended = true
    kept.clear()
  },
  prune: designs => { kept.prune(designs) },
  early: path => {
    const asked = early.get(path)
    early.delete(path)
    return asked
  },
}
find('failed').querySelector('form').addEventListener('submit', (event) => {
  event.preventDefault()
  location.reload()
})

try {
  const [accent, ink] = localStorage.getItem('sheet-accent')?.split(';') ?? []
  if (accent && ink) {
    document.documentElement.style.setProperty('--accent', accent)
    document.documentElement.style.setProperty('--on-accent', ink)
  }
} catch {}
find('leave').addEventListener('click', () => {
  failedToLeave(false)
  find('leaving').showModal()
})
find('leaving').addEventListener('cancel', event => { if (leaving) event.preventDefault() })
find('leaving').querySelector('form').addEventListener('submit', async event => {
  const choice = event.submitter?.value
  if (choice === 'stay') return
  event.preventDefault()
  const buttons = find('leaving').querySelectorAll('button')
  for (const button of buttons) button.disabled = true
  if (await logOut(choice === 'here')) return
  for (const button of buttons) button.disabled = false
  failedToLeave(true)
})
window.addEventListener('popstate', place)
place()
show('loading')
let slow
try {
  const editor = load()
  editor.catch(() => {})
  await Promise.all([checkGraphics(), enter()])
  const program = await editor
  say('Starting the editor')
  slow = setTimeout(() => {
    const again = Object.assign(document.createElement('button'), { type: 'button', textContent: 'Reload' })
    again.addEventListener('click', () => location.reload())
    say('The editor is taking unusually long to start.')
    find('first').append(again)
  }, 30000)
  await init({ module_or_path: program })
} catch (error) {
  fail(error instanceof Error && error.message ? error.message : 'The editor stopped while starting. Reload the page to try again.')
}
