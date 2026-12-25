//! The cloud's copy of the library: every design, the pictures they show and their thumbnails. The
//! relay says what it has, and only what differs is sent.
use std::collections::HashSet;
use std::sync::mpsc::SyncSender;

use serde_json::json;
use sha2::{Digest, Sha256};
use tungstenite::Message;

use super::*;

const MAX_COPY: usize = 4 * 1024 * 1024;
/// Small enough that an answer a page is waiting for never sits behind much of a copy.
const PART: usize = 64 * 1024;
/// How long a design rests before its thumbnail is drawn for the cloud, and the longest one that
/// keeps changing goes without.
const REST_MS: i64 = 1_500;
const STALE: Duration = Duration::from_secs(8);

pub(super) enum Copy {
    Whole(Message),
    /// The relay answers each of these once it has it.
    Part(Vec<u8>),
}

/// What the relay asked for.
#[derive(Default)]
pub(super) struct Wanted {
    /// Older relays take only whole messages, and no thumbnails.
    pub parts: bool,
    /// The copies it has, each with the version this library gave it.
    pub have: HashMap<String, String>,
    /// How many bytes of pictures still fit.
    pub room: usize,
}

#[derive(serde::Serialize)]
struct CopyFrame<'a, T> {
    copy: &'a str,
    data: &'a T,
}

#[derive(serde::Serialize)]
struct Snapshot<'a> {
    document: &'a Document,
    beside: &'a Beside,
    turn: u64,
    assets: i64,
}

fn missing(path: &str) -> Copy {
    Copy::Whole(Message::text(json!({"copy": path, "missing": true}).to_string()))
}

fn tag(of: &impl serde::Serialize) -> Option<String> {
    let mut hash = Sha256::new();
    serde_json::to_writer(&mut hash, of).ok()?;
    Some(format!("{:x}", hash.finalize()))
}

/// Brings one connection's copies up to date.
struct Sender<'a> {
    send: SyncSender<Copy>,
    parts: bool,
    have: HashMap<String, String>,
    room: usize,
    running: &'a dyn Fn() -> bool,
}

/// The connection or the pairing is over.
struct Over;

impl Sender<'_> {
    fn put(&self, copy: Copy) -> Result<(), Over> {
        if !(self.running)() { return Err(Over); }
        self.send.send(copy).map_err(|_| Over)
    }

    fn part(&self, mut head: serde_json::Value, bytes: &[u8]) -> Result<(), Over> {
        head["size"] = bytes.len().into();
        let mut at = 0;
        loop {
            let end = bytes.len().min(at + PART);
            head["at"] = at.into();
            let mut frame = vec![0; 4];
            frame.extend_from_slice(head.to_string().as_bytes());
            frame.push(b'\n');
            frame.extend_from_slice(&bytes[at..end]);
            self.put(Copy::Part(frame))?;
            at = end;
            if at == bytes.len() { return Ok(()); }
        }
    }

    /// Sends the list or a design, unless the relay has this version of it.
    fn json(&mut self, path: &str, tag: Option<String>, data: &impl serde::Serialize) -> Result<(), Over> {
        if tag.is_some() && self.have.get(path) == tag.as_ref() { return Ok(()); }
        let text = if self.parts { serde_json::to_string(data) } else { serde_json::to_string(&CopyFrame { copy: path, data }) };
        match text.ok().filter(|text| text.len() <= MAX_COPY) {
            None => self.put(missing(path))?,
            Some(text) if self.parts => self.part(json!({"copy": path, "tag": tag}), text.as_bytes())?,
            Some(text) => self.put(Copy::Whole(Message::text(text)))?,
        }
        if let Some(tag) = tag { self.have.insert(path.to_owned(), tag); }
        Ok(())
    }

    fn asset(&mut self, db: &Db, id: &str) -> Result<(), Over> {
        let key = format!("asset:{id}");
        if self.have.contains_key(&key) { return Ok(()); }
        // One that isn't stored yet is looked for again after the next picture arrives.
        let Ok(Some((mime, size, mut source))) = db.asset_reader(id) else { return Ok(()) };
        if size <= MAX_COPY && size <= self.room {
            let head = json!({"asset": id, "type": mime});
            let mut bytes = Vec::with_capacity(size);
            if source.read_to_end(&mut bytes).is_err() { return Ok(()); }
            if self.parts {
                self.part(head, &bytes)?;
            } else {
                let mut frame = vec![0; 4];
                frame.extend_from_slice(head.to_string().as_bytes());
                frame.push(b'\n');
                frame.append(&mut bytes);
                self.put(Copy::Whole(Message::binary(frame)))?;
            }
            self.room -= size;
        }
        self.have.insert(key, String::new());
        Ok(())
    }
}

/// A thumbnail the cloud has, or is due.
struct Drawn {
    of: (i64, usize),
    at: Instant,
}

impl State {
    pub(super) fn mirror(&self, send: SyncSender<Copy>, cancelled: &AtomicBool, wanted: Wanted) {
        let Ok(db) = Db::open_worker(&self.path) else { return };
        let running = || !self.stopped.load(Ordering::Acquire) && !cancelled.load(Ordering::Acquire)
            && lock(&self.browsers).iter().any(|b| b.sync && !b.ended());
        let Wanted { parts, have, room } = wanted;
        let mut out = Sender { send, parts, have, room: if parts { room } else { usize::MAX }, running: &running };
        let mut seen = Seen::default();
        while running() {
            let edits = db.edit_generation();
            let Ok(waiting) = self.bring(&db, &mut out, &mut seen) else { return };
            db.wait_for_edit(edits, if waiting { Duration::from_millis(500) } else { Duration::from_secs(2) });
        }
    }

    /// Sends what changed since the last look. True when a thumbnail waits for its design to rest.
    fn bring(&self, db: &Db, out: &mut Sender<'_>, seen: &mut Seen) -> Result<bool, Over> {
        if self.refresh_library(db).is_err() { return Ok(false); }
        let Ok(stamp) = db.asset_stamp() else { return Ok(false) };
        let (turn, list) = {
            let listed = lock(&self.library.0);
            (listed.turn, listed.library.clone())
        };
        if turn != seen.list {
            out.json("/library", tag(&list), &list)?;
            seen.list = turn;
        }
        let mut current = HashMap::new();
        for head in &list.designs {
            let id = &head.id;
            if let Some(known) = seen.designs.remove(id).filter(|d| d.head == *head && d.stamp == stamp) {
                current.insert(id.clone(), known);
                continue;
            }
            let design = lock(&self.designs).get(id).cloned().unwrap_or_else(|| Arc::new(Design::new(id)));
            let path = format!("/design/{id}/live");
            if let Err(status) = design.refresh(db) {
                if status == 410 { out.put(missing(&path))?; }
                continue;
            }
            let (turn, document, beside) = {
                let scene = lock(&design.scene);
                let Some((_, document)) = &scene.saved else { continue };
                (scene.turn, document.clone(), scene.beside.clone())
            };
            out.json(&path, tag(&(&document, &beside)), &Snapshot { document: &document, beside: &beside, turn, assets: stamp })?;
            let shows = sheet_render::images::asset_ids_in(&document);
            let held = db.assets_held(&shows).unwrap_or_default();
            let mut assets: HashSet<_> = shows.into_iter().collect();
            assets.extend(beside.assets.iter().map(|asset| asset.id.clone()));
            for asset in &assets { out.asset(db, asset)?; }
            current.insert(id.clone(), Known { head: head.clone(), stamp, held, assets });
        }
        seen.designs = current;
        if !out.parts { return Ok(false); }
        let shown: HashSet<_> = seen.designs.values().flat_map(|d| d.assets.iter().cloned()).collect();
        if seen.shown.as_ref() != Some(&shown) {
            out.put(Copy::Whole(Message::text(json!({ "shown": shown }).to_string())))?;
            out.have.retain(|key, _| key.strip_prefix("asset:").is_none_or(|id| shown.contains(id)));
            seen.shown = Some(shown);
        }
        // Designs come first: they are what a page can't do without.
        let mut waiting = false;
        for head in &list.designs {
            let Some(known) = seen.designs.get(&head.id) else { continue };
            let of = (head.revision, known.held);
            let path = format!("/design/{}/thumbnail", head.id);
            let revision = head.revision.to_string();
            match seen.thumbnails.get(&head.id) {
                Some(drawn) if drawn.of == of => continue,
                None if out.have.get(&path) == Some(&revision) => {
                    seen.thumbnails.insert(head.id.clone(), Drawn { of, at: Instant::now() });
                    continue;
                }
                last => if sheet_db::now_ms() - head.updated_at < REST_MS && last.is_none_or(|d| d.at.elapsed() < STALE) {
                    waiting = true;
                    continue;
                },
            }
            // One that can't be drawn is tried again when the design changes, or when a page asks.
            if let Ok((revision, png)) = self.drawn(db, &head.id) {
                out.part(json!({"copy": path, "tag": revision.to_string()}), &png)?;
            }
            seen.thumbnails.insert(head.id.clone(), Drawn { of, at: Instant::now() });
        }
        seen.thumbnails.retain(|id, _| seen.designs.contains_key(id));
        Ok(waiting)
    }
}

/// A design as it was last looked at.
struct Known {
    head: sheet_db::DesignHead,
    stamp: i64,
    /// How many of the pictures it shows were stored.
    held: usize,
    assets: HashSet<String>,
}

#[derive(Default)]
struct Seen {
    list: u64,
    designs: HashMap<String, Known>,
    shown: Option<HashSet<String>>,
    thumbnails: HashMap<String, Drawn>,
}
