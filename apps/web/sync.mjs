const day = 86400000
const sessionLife = 7 * day
const editLife = 30 * day
export const maxSnapshot = 4 * 1024 * 1024
const maxCache = 64 * 1024 * 1024
const maxQueue = 8 * 1024 * 1024
// Reserve recovery space at admission. Even a full journal can be refused after logout.
const maxRecovery = 32 * 1024 * 1024
const maxRecoveryRows = 4096
const batchRows = 128
const chunkSize = 512 * 1024
const encoder = new TextEncoder()
const decoder = new TextDecoder('utf-8', { fatal: true })
// Only evict lower-priority copies. A thumbnail can be redrawn from the design and its pictures.
function priority(path) {
  if (path.startsWith('asset:') || path.startsWith('/image:') || path.includes('/picture:')) return 1
  return path.startsWith('/design/') && path.endsWith('/thumbnail') ? 0 : 2
}

const validId = id => typeof id === 'string' && /^[\w-]{1,80}$/.test(id)
const validName = name => typeof name === 'string' && name.trim() && [...name].length <= 200 && !/\p{Cc}/u.test(name)

function base64(bytes) {
  let text = ''
  for (let i = 0; i < bytes.length; i += 24576) text += btoa(String.fromCharCode(...bytes.subarray(i, i + 24576)))
  return text
}

function editHead(bytes) {
  const end = bytes.indexOf(10)
  if (end < 0) return
  try {
    const { id, edit, files } = JSON.parse(decoder.decode(bytes.subarray(0, end)))
    if (!validId(id) || typeof edit?.kind !== 'string' || !Array.isArray(files) || files.length > 4096) return
    if (edit.kind === 'rename' && !validName(edit.name)) return
    if (!files.every(n => Number.isSafeInteger(n) && n >= 0)) return
    if (files.reduce((sum, n) => sum + n, end + 1) === bytes.length) {
      return { id, value: edit.kind === 'rename' ? edit.name.trim() : null }
    }
  } catch {}
}

function updateSnapshot(previous, update) {
  const { change, guests, you, git, ...values } = update
  const result = { ...previous, ...values }
  if (!result.document?.nodes) return
  if (change) {
    const nodes = result.document.nodes
    if (change.rest) result.document = { ...change.rest, nodes }
    for (const id of change.gone || []) delete nodes[id]
    for (const node of change.nodes || []) Object.defineProperty(nodes, node.id, { value: node, enumerable: true, configurable: true })
  }
  return result
}

export class Sync {
  constructor(storage) {
    this.storage = storage
    this.sql = storage.sql
    this.sql.exec(`
      CREATE TABLE IF NOT EXISTS sessions (
        hash TEXT PRIMARY KEY, browser TEXT UNIQUE NOT NULL, expires INTEGER NOT NULL
      );
      CREATE TABLE IF NOT EXISTS copies (
        path TEXT PRIMARY KEY, type TEXT NOT NULL, size INTEGER NOT NULL, expires INTEGER NOT NULL,
        epoch TEXT NOT NULL, turn INTEGER NOT NULL
      );
      CREATE TABLE IF NOT EXISTS edits (
        seq INTEGER PRIMARY KEY AUTOINCREMENT, design TEXT NOT NULL, id TEXT NOT NULL, browser TEXT NOT NULL,
        accepted INTEGER NOT NULL, size INTEGER NOT NULL, status INTEGER NOT NULL DEFAULT 0,
        action TEXT NOT NULL, value TEXT,
        UNIQUE(design, id)
      );
      CREATE TABLE IF NOT EXISTS parts (
        key TEXT NOT NULL, part INTEGER NOT NULL, bytes BLOB NOT NULL, PRIMARY KEY(key,part)
      );
      CREATE TRIGGER IF NOT EXISTS remove_copy AFTER DELETE ON copies BEGIN
        DELETE FROM parts WHERE key = OLD.path;
      END;
      CREATE TRIGGER IF NOT EXISTS remove_edit AFTER DELETE ON edits BEGIN
        DELETE FROM parts WHERE key = 'edit:' || OLD.seq;
      END;
      CREATE TABLE IF NOT EXISTS ended (hash TEXT PRIMARY KEY, at INTEGER NOT NULL);
      -- Enforce revocation even for roster writers that predate logout.
      CREATE TRIGGER IF NOT EXISTS prevent_repair BEFORE INSERT ON sessions
        WHEN EXISTS (SELECT 1 FROM ended WHERE hash = NEW.hash) BEGIN SELECT RAISE(IGNORE); END;
      CREATE TRIGGER IF NOT EXISTS prevent_reactivation BEFORE UPDATE OF hash ON sessions
        WHEN EXISTS (SELECT 1 FROM ended WHERE hash = NEW.hash) BEGIN SELECT RAISE(IGNORE); END;
      -- Failed work accepted before logout belongs to the library until its recovery deadline.
      CREATE TABLE IF NOT EXISTS logout_edits (seq INTEGER PRIMARY KEY REFERENCES edits(seq) ON DELETE CASCADE);
      -- A pending logout edit still needs delivery. Only a refusal makes it recovery-only.
      CREATE VIEW IF NOT EXISTS active_edits AS SELECT * FROM edits
        WHERE status < 400 OR seq NOT IN (SELECT seq FROM logout_edits);
      -- Keep the six-column copies table writable by earlier releases.
      CREATE TABLE IF NOT EXISTS copy_tags (path TEXT PRIMARY KEY, tag TEXT NOT NULL);
      CREATE TRIGGER IF NOT EXISTS remove_tag AFTER DELETE ON copies BEGIN
        DELETE FROM copy_tags WHERE path = OLD.path;
      END;
    `)
    // Early builds of the mirror kept tags on the copies themselves.
    if (this.sql.exec('SELECT * FROM copies LIMIT 0').columnNames.includes('tag')) {
      storage.transactionSync(() => {
        this.sql.exec('INSERT OR REPLACE INTO copy_tags SELECT path,tag FROM copies WHERE tag IS NOT NULL')
        this.sql.exec('ALTER TABLE copies DROP COLUMN tag')
      })
    }
  }

  one(query, ...params) {
    return this.sql.exec(query, ...params).next().value
  }

  async schedule() {
    const time = this.one(`SELECT min(deadline) AS deadline FROM (
      SELECT min(expires) AS deadline FROM sessions UNION ALL SELECT min(expires) FROM copies
      UNION ALL SELECT min(accepted) + ? FROM edits UNION ALL SELECT min(at) + ? FROM ended
    )`, editLife, editLife)?.deadline
    if (time) await this.storage.setAlarm(time)
  }

  expire(now = Date.now()) {
    this.sql.exec('DELETE FROM sessions WHERE expires <= ?', now)
    this.sql.exec('DELETE FROM copies WHERE expires <= ?', now)
    this.sql.exec('DELETE FROM edits WHERE accepted <= ?', now - editLife)
    this.sql.exec('DELETE FROM ended WHERE at <= ?', now - editLife)
    if (!this.one('SELECT 1 FROM sessions LIMIT 1')) this.sql.exec('DELETE FROM copies')
  }

  reconcile(browsers) {
    const now = Date.now()
    const active = new Set()
    const listed = new Set()
    this.storage.transactionSync(() => {
      for (const { id, sync, hash, expiresAt } of browsers) {
        if (sync !== true || !validId(id) || !Number.isSafeInteger(expiresAt)) continue
        active.add(id)
        const valid = expiresAt > now && typeof hash === 'string' && /^[0-9a-f]{64}$/.test(hash)
        if (valid) listed.add(hash)
        if (valid && !this.ended(hash)) {
          this.sql.exec(`INSERT INTO sessions VALUES (?, ?, ?) ON CONFLICT(browser)
            DO UPDATE SET hash = excluded.hash, expires = min(expires,excluded.expires)`,
            hash, id, Math.min(expiresAt, now + sessionLife))
        } else {
          this.sql.exec('DELETE FROM sessions WHERE browser = ?', id)
        }
      }
      for (const { browser } of this.sql.exec('SELECT browser FROM sessions UNION SELECT browser FROM active_edits').toArray()) {
        if (!active.has(browser)) {
          this.sql.exec('DELETE FROM sessions WHERE browser = ?', browser)
          this.sql.exec('DELETE FROM edits WHERE seq IN (SELECT seq FROM active_edits WHERE browser = ?)', browser)
        }
      }
      // The desktop has let go of these, so there is nothing left to tell it.
      for (const hash of this.endings()) if (!listed.has(hash)) this.sql.exec('DELETE FROM ended WHERE hash = ?', hash)
      this.expire(now)
    })
  }

  /** Logs a browser out for good. Edits it already made still reach the desktop. */
  end(hash) {
    return this.storage.transactionSync(() => {
      const conflicts = this.sql.exec(`SELECT DISTINCT design FROM active_edits
        WHERE browser = (SELECT browser FROM sessions WHERE hash = ?) AND status >= 400`, hash).toArray()
      this.sql.exec(`INSERT OR IGNORE INTO logout_edits SELECT seq FROM edits
        WHERE browser = (SELECT browser FROM sessions WHERE hash = ?) AND status <> 200`, hash)
      this.sql.exec('INSERT OR IGNORE INTO ended VALUES (?, ?)', hash, Date.now())
      this.revoke(hash)
      return conflicts
    })
  }

  ended(hash) {
    return !!this.one('SELECT 1 FROM ended WHERE hash = ?', hash)
  }

  endings() {
    return this.sql.exec('SELECT hash FROM ended').toArray().map(row => row.hash)
  }

  session(hash) {
    return this.one('SELECT browser, expires FROM sessions WHERE hash = ? AND expires > ?', hash, Date.now())
  }

  active() {
    return this.one('SELECT browser, expires FROM sessions WHERE expires > ? ORDER BY expires DESC LIMIT 1', Date.now())
  }

  revoke(hash) {
    this.sql.exec('DELETE FROM sessions WHERE hash = ?', hash)
    this.expire()
  }

  capture(path, type, hash, epoch, tag, through) {
    const events = type === 'text/event-stream'
    const text = new TextDecoder()
    let pending = ''
    let length = 0
    let searched = 0
    let chunks = []
    const stop = () => {
      chunks = null
      pending = ''
      // An incomplete stream cannot replace the last usable snapshot.
      if (!events) this.forget(path)
    }
    const push = bytes => {
      if (!chunks) return
      length += bytes.length
      if (length > maxSnapshot) return stop()
      if (!events) return chunks.push(bytes)
      pending += text.decode(bytes, { stream: true })
      let end
      while ((end = pending.indexOf('\n\n', searched)) >= 0) {
        searched = 0
        const line = pending.slice(0, end)
        pending = pending.slice(end + 2)
        length = pending.length
        if (!line.startsWith('data: ')) continue
        try {
          // Later changes on this stream are relative to the refused document.
          const stored = this.remember(path, JSON.parse(line.slice(6)), this.session(hash), epoch, null, through)
          if (stored === false) return stop()
        } catch { return stop() }
      }
      searched = Math.max(0, pending.length - 1)
    }
    const finish = () => {
      if (events || !chunks || !length) return
      const bytes = new Uint8Array(length)
      let at = 0
      for (const part of chunks) { bytes.set(part, at); at += part.length }
      this.store(path, type, bytes, this.session(hash), epoch, 0, tag)
    }
    return { push, finish }
  }

  write(key, bytes) {
    for (let i = 0; i < bytes.length; i += chunkSize) {
      this.sql.exec('INSERT INTO parts VALUES (?, ?, ?)', key, i, bytes.subarray(i, i + chunkSize))
    }
  }

  read(key, size) {
    const data = new Uint8Array(size)
    for (const { part, bytes } of this.sql.exec('SELECT part, bytes FROM parts WHERE key = ?', key)) {
      data.set(new Uint8Array(bytes), part)
    }
    return data
  }

  forget(path) {
    this.sql.exec('DELETE FROM copies WHERE path = ?', path)
  }

  /** Pictures can reclaim thumbnail space. Image and comment picture keys include a colon. */
  pictureRoom() {
    return maxCache - this.one(`SELECT coalesce(sum(size),0) AS total FROM copies
      WHERE path NOT GLOB '/design/*/thumbnail' OR path GLOB '*:*'`).total
  }

  /** Plan eviction before changing anything. A refused library must keep its designs too. */
  store(path, type, bytes, session, epoch, turn = 0, tag = null, obsolete = new Set()) {
    if (!session || session.expires <= Date.now() || bytes.length > maxSnapshot) return false
    return this.storage.transactionSync(() => {
      const { total } = this.one('SELECT coalesce(sum(size),0) AS total FROM copies WHERE path <> ?', path)
      let short = total + bytes.length - maxCache
      if (short > 0) {
        const rank = priority(path)
        if (!rank) return false
        const candidates = []
        for (const old of this.sql.exec('SELECT path,size FROM copies WHERE path <> ? ORDER BY rowid', path)) {
          if (obsolete.has(old.path)) short -= old.size
          else if (priority(old.path) < rank) candidates.push(old)
        }
        candidates.sort((a, b) => priority(a.path) - priority(b.path))
        for (const old of candidates) {
          if (short <= 0) break
          obsolete.add(old.path)
          short -= old.size
        }
        if (short > 0) return false
      }
      for (const old of obsolete) this.forget(old)
      this.forget(path)
      this.sql.exec('INSERT INTO copies (path,type,size,expires,epoch,turn) VALUES (?,?,?,?,?,?)',
        path, type, bytes.length, session.expires, epoch, turn)
      if (tag !== null) this.sql.exec('INSERT INTO copy_tags VALUES (?,?)', path, tag)
      this.write(path, bytes)
      return true
    })
  }

  /** What is here already, for a desktop about to bring the copies up to date. */
  held(session, canConfirm) {
    // The copies are the library's, so they last as long as the longest session does.
    this.sql.exec('UPDATE copies SET expires = ? WHERE expires < ?', session.expires, session.expires)
    const have = Object.fromEntries(this.sql.exec('SELECT path,tag FROM copy_tags').toArray().map(({ path, tag }) => [path, tag]))
    const receipts = {}
    // Only the paths affected by replay need confirmation. Ask older desktops for the bytes again.
    const request = (path, seq) => {
      if (canConfirm) receipts[path] = seq
      else delete have[path]
    }
    for (const { seq, design, action } of this.sql.exec('SELECT seq,design,action FROM edits WHERE status = 200 ORDER BY seq')) {
      request('/library', seq)
      if (action === 'edit' || action === 'designs') request(`/design/${design}/live`, seq)
    }
    return { have, receipts }
  }

  /** Freeze this before asking the desktop for a snapshot, never when the answer arrives. */
  delivered() {
    return this.one('SELECT coalesce(max(seq),0) AS seq FROM edits WHERE status = 200').seq
  }

  /** The desktop found the same version after replay. A stale reply cannot cover a newer edit. */
  confirm(path, tag, through) {
    if (!Number.isSafeInteger(through) || through < 1 || !tag) return
    if (path === '/library') {
      const copy = this.copy(path)
      if (copy?.tag !== tag) return
      const { designs } = JSON.parse(decoder.decode(copy.bytes))
      this.retireLibrary(new Set(designs.map(d => d.id)), through)
    } else if (this.tag(path) === tag) {
      this.retireDesign(path.split('/')[2], through)
    }
  }

  retireLibrary(heads, through) {
    if (!Number.isSafeInteger(through) || through < 1) return
    for (const { design } of this.sql.exec('SELECT DISTINCT design FROM edits WHERE status = 200 AND seq <= ?', through).toArray()) {
      const actions = heads.has(design) ? "AND action IN ('visibility','delete')" : ''
      this.sql.exec(`DELETE FROM edits WHERE status = 200 AND design = ? AND seq <= ? ${actions}`, design, through)
    }
  }

  retireDesign(design, through) {
    if (!Number.isSafeInteger(through) || through < 1) return
    this.sql.exec("DELETE FROM edits WHERE design = ? AND status = 200 AND seq <= ? AND action IN ('designs','edit')", design, through)
  }

  /** The pictures that are here, and the version of each. */
  pictures() {
    const rows = this.sql.exec("SELECT path,tag FROM copy_tags WHERE path LIKE 'asset:%'").toArray()
    return Object.fromEntries(rows.map(({ path, tag }) => [path, tag]))
  }

  /** Drops the pictures no design shows any more. */
  prune(assets) {
    const shown = new Set(assets)
    for (const { path } of this.sql.exec("SELECT path FROM copies WHERE path LIKE 'asset:%'").toArray()) {
      if (!shown.has(path.slice(6))) this.forget(path)
    }
  }

  copy(path) {
    const meta = this.one('SELECT * FROM copies LEFT JOIN copy_tags USING(path) WHERE path = ? AND expires > ?', path, Date.now())
    if (meta) return { ...meta, bytes: this.read(path, meta.size) }
  }

  tag(path) {
    return this.one('SELECT tag FROM copies JOIN copy_tags USING(path) WHERE path = ? AND expires > ?', path, Date.now())?.tag ?? null
  }

  /** The revision a thumbnail shows. Its tag may go on to name the pictures in it. */
  revision(path) {
    return this.tag(path)?.split('.')[0]
  }

  remember(path, message, session, epoch, tag = null, through = 0) {
    if (!session) return
    if (path === '/library') {
      if (!Array.isArray(message.designs)) return
      const heads = new Map(message.designs.map(d => [d.id, d]))
      const obsolete = new Set()
      const prior = this.copy(path)
      if (prior) {
        const { designs, kits = [] } = JSON.parse(decoder.decode(prior.bytes))
        for (const head of designs) {
          const now = heads.get(head.id)?.revision
          const thumbnail = `/design/${head.id}/thumbnail`
          // The new one may have come before the list did.
          if (now !== head.revision && this.revision(thumbnail) !== String(now)) obsolete.add(thumbnail)
        }
        for (const { id, at } of kits) {
          if (!message.kits?.some(kit => kit.id === id && kit.at === at)) obsolete.add(`/kit/${id}`)
        }
      }
      for (const { path } of this.sql.exec("SELECT path FROM copies WHERE path LIKE '/design/%'").toArray()) {
        if (!heads.has(path.split('/')[2])) obsolete.add(path)
      }
      const bytes = encoder.encode(JSON.stringify(message))
      if (this.store(path, 'application/json', bytes, session, epoch, 0, tag, obsolete)) this.retireLibrary(heads, through)
      return
    }
    const design = path.split('/')[2]
    const prior = this.copy(path)
    const same = prior?.epoch === epoch
    if (!message.document && !same) return
    if (same && (message.turn === undefined || message.turn <= prior.turn)) {
      if (tag && message.turn === prior.turn) this.sql.exec('INSERT OR REPLACE INTO copy_tags VALUES (?, ?)', path, tag)
      if (message.document?.id === design && message.turn === prior.turn) {
        this.retireDesign(design, through)
        if (session.expires > prior.expires) this.sql.exec('UPDATE copies SET expires = ? WHERE path = ?', session.expires, path)
      }
      return
    }
    const next = updateSnapshot(message.document ? null : JSON.parse(decoder.decode(prior.bytes)), message)
    if (!next || next.document.id !== design) return
    const stored = this.store(path, 'application/json', encoder.encode(JSON.stringify(next)), session, epoch, next.turn ?? 0, tag)
    if (stored && message.document) this.retireDesign(design, through)
    return stored
  }

  hasConflict(design) {
    return !!this.one('SELECT 1 FROM active_edits WHERE design = ? AND status >= 400 LIMIT 1', design)
  }

  hasPendingEdit(design) {
    return !!this.one("SELECT 1 FROM edits WHERE design = ? AND status < 400 AND action = 'edit' LIMIT 1", design)
  }

  overlay(design) {
    return this.sql.exec("SELECT seq,size FROM edits WHERE design = ? AND status < 400 AND action = 'edit' ORDER BY seq", design)
      .toArray().map(row => base64(this.read(`edit:${row.seq}`, row.size)))
  }

  /** Stable sequence ranges keep later downloads independent of earlier files expiring. */
  recoveryRows(design, first = 1, last = Number.MAX_SAFE_INTEGER) {
    const rows = this.sql.exec(`SELECT design,seq,size,status FROM edits WHERE (status = 0 OR status >= 400) AND accepted > ?
      AND (? IS NULL OR design = ?) AND seq BETWEEN ? AND ? ORDER BY seq`,
      Date.now() - editLife, design ?? null, design ?? null, first, last).toArray()
    // A pending edit could be refused before download. Never advertise a range
    // spanning it. Delivered or expired rows cannot rejoin the selection.
    const rejected = []
    let split = false
    for (const row of rows) {
      if (row.status === 0) { split = true; continue }
      rejected.push({ ...row, split })
      split = false
    }
    return rejected
  }

  batches(rows) {
    const files = []
    for (const { seq, size, split } of rows) {
      let file = files.at(-1)
      if (!file || split || file.count >= batchRows || file.bytes + size > maxSnapshot) {
        file = { first: seq, last: seq, bytes: 0, count: 0 }
        files.push(file)
      }
      file.last = seq
      file.bytes += size
      file.count++
    }
    return files
  }

  /** One design's recovery file, or an array of them for Home, including deleted designs. */
  recovery(hash, design, rows, bounded) {
    // Take the bounded file's bytes at request time, before an alarm can remove any parts.
    // Older pages ask for everything. Read those rows lazily and skip any that have expired.
    rows.sort((a, b) => a.design < b.design ? -1 : a.design > b.design ? 1 : a.seq - b.seq)
    if (bounded) for (const row of rows) row.data = this.read(`edit:${row.seq}`, row.size)
    let at = 0, previous
    return new ReadableStream({
      pull: controller => {
        if (!this.session(hash)) return controller.error(new Error('Recovery session ended'))
        while (at < rows.length) {
          const { seq, design: id, size, data } = rows[at++]
          if (!bounded && !this.one('SELECT 1 FROM edits WHERE seq = ? AND accepted > ?', seq, Date.now() - editLife)) continue
          let prefix = ','
          if (previous !== id) {
            prefix = previous ? ']},' : (design ? '' : '[')
            prefix += `{"design":${JSON.stringify(id)},"edits":[`
          }
          previous = id
          controller.enqueue(encoder.encode(`${prefix}"${base64(data ?? this.read(`edit:${seq}`, size))}"`))
          return
        }
        const suffix = design ? ']}' : ']}]'
        controller.enqueue(encoder.encode(previous ? suffix : JSON.stringify(design ? { design, edits: [] } : [])))
        controller.close()
      },
    })
  }

  library() {
    const source = this.copy('/library')
    if (!source) return
    const library = JSON.parse(decoder.decode(source.bytes))
    const designs = new Map(library.designs.map(d => [d.id, d]))
    const visible = new Set(library.public)
    for (const { action, design, accepted, value } of this.sql.exec(`
      SELECT action,design,accepted,value FROM edits WHERE status < 400 ORDER BY seq`)) {
      if (action === 'delete') {
        designs.delete(design)
        visible.delete(design)
      } else if (action === 'visibility') {
        if (value === 'true') visible.add(design)
        else visible.delete(design)
      } else if (action === 'designs' && !designs.has(design)) {
        designs.set(design, { id: design, name: value, revision: 0, createdAt: accepted, updatedAt: accepted })
      } else if (action === 'edit' && designs.has(design)) {
        const head = designs.get(design)
        if (value !== null) head.name = value
        head.updatedAt = accepted
        head.revision++
      }
    }
    library.designs = [...designs.values()].sort((a, b) => b.updatedAt - a.updatedAt)
    library.public = [...visible]
    return library
  }

  created(design) {
    return this.one("SELECT accepted,value FROM edits WHERE design = ? AND action = 'designs' AND status < 400", design)
  }

  deleted(design) {
    return !!this.one("SELECT 1 FROM edits WHERE design = ? AND action = 'delete' AND status < 400", design)
  }

  state(path) {
    let data
    if (path === '/library') {
      data = this.library()
      if (!data) return
    } else {
      const design = path.split('/')[2]
      if (this.deleted(design)) return
      const source = this.copy(path)
      if (source) data = JSON.parse(decoder.decode(source.bytes))
      else {
        const created = this.created(design)
        if (!created) return
        const metadata = { createdAt: created.accepted, updatedAt: created.accepted }
        data = { turn: 0, document: { model: 'web', schemaVersion: 3, id: design, name: created.value, nodes: {}, roots: [], metadata }, beside: {} }
      }
      data.cloudEdits = this.overlay(design)
      data.cloudConflict = this.hasConflict(design)
    }
    return data
  }

  event(path) {
    const data = this.state(path)
    if (data) return encoder.encode(`data: ${JSON.stringify(data)}\n\n`)
  }

  enqueue(session, action, design, bytes) {
    const accepted = Date.now()
    if (!session || session.expires <= accepted) return 403
    if (bytes.length > maxSnapshot) return 507
    let id, value = null
    if (action === 'edit') {
      const head = editHead(bytes)
      if (!head) return 400
      id = head.id
      value = head.value
    } else if (action === 'designs') {
      if (bytes.length > 1024) return 400
      let asked
      try { asked = JSON.parse(decoder.decode(bytes)) } catch { return 400 }
      if (!validId(asked?.id) || !asked.id.startsWith('design_') || !validName(asked.name)) return 400
      design = asked.id
      value = asked.name
      id = ':create'
    } else if (action === 'delete') {
      if (bytes.length) return 400
      id = ':delete'
    } else if (action === 'visibility') {
      value = new TextDecoder().decode(bytes)
      if (value !== 'true' && value !== 'false') return 400
      id = ':' + crypto.randomUUID()
    } else return 503
    const existing = this.one('SELECT seq,size,status FROM active_edits WHERE design = ? AND id = ?', design, id)
    if (existing) {
      if (existing.status >= 400 || existing.size !== bytes.length) return 409
      const prior = this.read(`edit:${existing.seq}`, existing.size)
      return prior.every((byte, i) => byte === bytes[i]) ? 202 : 409
    }
    if (this.hasConflict(design)) return 503
    const library = this.library()
    if (!library) return 503
    const known = library.designs.some(d => d.id === design)
    if (action === 'designs' && known) return 409
    if (action !== 'designs' && !known) return 410
    if (action === 'edit' && !this.created(design) &&
      !this.one('SELECT 1 FROM copies WHERE path = ? AND expires > ?', `/design/${design}/live`, accepted)) return 503
    const { total, count } = this.one('SELECT coalesce(sum(size),0) AS total,count(*) AS count FROM active_edits')
    if (total + bytes.length > maxQueue || count >= 1024) return 507
    // Never evict an accepted edit to admit a new one. A 507 leaves it with the page for live delivery.
    const reserved = this.one('SELECT coalesce(sum(size),0) AS total,count(*) AS count FROM edits WHERE status <> 200')
    if (reserved.total + bytes.length > maxRecovery || reserved.count >= maxRecoveryRows) return 507
    this.storage.transactionSync(() => {
      // Reusing a retired id (in particular :create or :delete) must not replace its recovery bytes.
      this.sql.exec(`UPDATE edits SET id = ':recovery:' || seq WHERE design = ? AND id = ?
        AND status >= 400 AND seq IN (SELECT seq FROM logout_edits)`, design, id)
      const { seq } = this.one(`INSERT INTO edits (design,id,browser,accepted,size,action,value) VALUES (?,?,?,?,?,?,?) RETURNING seq`,
        design, id, session.browser, accepted, bytes.length, action, value)
      this.write(`edit:${seq}`, bytes)
    })
    return 202
  }

  next() {
    return this.one('SELECT * FROM edits WHERE status = 0 ORDER BY seq LIMIT 1')
  }

  complete(row, status) {
    if (status === 200) {
      this.sql.exec('UPDATE edits SET status = 200 WHERE seq = ?', row.seq)
      if (!this.active()) {
        this.sql.exec('DELETE FROM edits WHERE seq = ?', row.seq)
      }
    } else if ([400, 403, 409, 410, 413].includes(status)) {
      this.sql.exec('UPDATE edits SET status = ? WHERE design = ? AND status = 0', status, row.design)
    } else {
      return false
    }
    return true
  }
}
