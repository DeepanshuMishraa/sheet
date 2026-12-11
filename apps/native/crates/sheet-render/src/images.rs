//! Images a design shows (`<img src>`, `background-image: url()`), decoded once and shared.
//!
//! Sources: `/api/asset/<id>` (and `asset:<id>`) from the design's own asset table, `data:` URLs,
//! `http(s)://` URLs, and local paths or `file:` URLs. A store that is asynchronous (the editor)
//! decodes off the UI thread: remote images each on a thread, the rest on a few shared decoders
//! that take the newest request first, so the screen just opened loads before one left behind.
//! `generation` moves when one arrives so the view lays out again. A synchronous store
//! (captures, the MCP server) decodes inline.

use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use rune::Pixels;

/// Remote images larger than this are refused, as a browser tab would struggle with them too.
const MAX_REMOTE_BYTES: u64 = 25 * 1024 * 1024;
/// Decoded images are scaled down to this many pixels a side.
const MAX_SIDE: u32 = 4096;

/// Asset bytes by id, from whichever database the caller has open.
pub type AssetSource = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

type Job = Box<dyn FnOnce() + Send>;

/// Decodes waiting for a decoder, run newest first.
#[derive(Default)]
struct Decoders {
    jobs: Mutex<Vec<Job>>,
    ready: Condvar,
    threads: AtomicU64,
}

impl Decoders {
    fn shared() -> &'static Decoders {
        static DECODERS: OnceLock<Decoders> = OnceLock::new();
        DECODERS.get_or_init(Decoders::default)
    }

    /// Queues `job`, starting another decoder while there are fewer than the cores leave room for.
    /// With no decoder running and none able to start, runs the queue here, so no request
    /// is left loading for good.
    fn run(&'static self, job: Job) {
        let Ok(mut jobs) = self.jobs.lock() else { return job() };
        jobs.push(job);
        drop(jobs);
        let most = std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(1).clamp(1, 4)) as u64;
        let started = self.threads.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n < most).then_some(n + 1)).is_ok();
        if started && std::thread::Builder::new().name("sheet-image".into()).spawn(move || self.work()).is_err() {
            let left = self.threads.fetch_sub(1, Ordering::Relaxed) - 1;
            if left == 0 {
                let queued = self.jobs.lock().map(|mut jobs| std::mem::take(&mut *jobs)).unwrap_or_default();
                queued.into_iter().rev().for_each(|job| job());
                return;
            }
        }
        self.ready.notify_one();
    }

    fn work(&self) {
        loop {
            let Ok(mut jobs) = self.jobs.lock() else { break };
            let job = loop {
                if let Some(job) = jobs.pop() {
                    drop(jobs);
                    break Some(job);
                }
                jobs = match self.ready.wait(jobs) {
                    Ok(jobs) => jobs,
                    Err(_) => break None,
                };
            };
            let Some(job) = job else { break };
            // Jobs settle their own slot even when decoding panics; this keeps the decoder.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
        }
        self.threads.fetch_sub(1, Ordering::Relaxed);
    }
}

thread_local! {
    /// Set when a [`Images::get`] on this thread asked for an image still loading.
    static AWAITED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Set when a [`Images::get`] on this thread asked for an image that failed to load.
    static FAILED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Set when a [`Images::get`] on this thread read a source outside the database (a file,
    /// a URL), which can change without the design or its assets changing.
    static EXTERNAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Numbers each background load, so one that finishes after its slot was forgotten (or
/// loaded again) is dropped instead of bringing back what was there.
static LOADS: AtomicU64 = AtomicU64::new(0);

#[derive(Clone)]
enum Slot {
    Loading(u64),
    Ready { pixels: Pixels, size: (f32, f32) },
    Failed(String),
}

/// A slot and the sweep epoch it was last used in.
struct Entry {
    slot: Slot,
    used: u64,
}

#[derive(Clone)]
pub struct Images {
    slots: Arc<Mutex<HashMap<String, Entry>>>,
    assets: AssetSource,
    generation: Arc<AtomicU64>,
    /// Moves at each [`Images::sweep`]; a slot not used since is dropped.
    epoch: Arc<AtomicU64>,
    background: bool,
    embedded_only: bool,
    /// Where a remote image this store lacks is asked for instead of fetched inline: the
    /// shared store, which fetches it in the background. Set on [`Images::preview`] stores.
    remote_via: Option<Box<Images>>,
}

impl Default for Images {
    fn default() -> Self {
        Images::new(Arc::new(|_| None), false)
    }
}

impl Images {
    /// `background`: load remote images on a thread instead of inline.
    pub fn new(assets: AssetSource, background: bool) -> Images {
        Images { slots: Arc::default(), assets, generation: Arc::default(), epoch: Arc::default(), background, embedded_only: false, remote_via: None }
    }

    /// Browser preview captures can read embedded and stored assets through their resolver.
    pub fn embedded(assets: AssetSource) -> Images {
        Images { embedded_only: true, ..Images::new(assets, false) }
    }

    pub fn asset_source(&self) -> AssetSource {
        self.assets.clone()
    }

    /// Runs `f` (laying out what the screen now shows) and then drops every decoded image
    /// `f` did not ask for, so images of a design that was closed don't stay in memory for
    /// the session. Loads still in flight are kept. A dropped image decodes again if it is
    /// asked for later.
    pub fn sweep<R>(&self, f: impl FnOnce() -> R) -> R {
        let epoch = self.epoch.fetch_add(1, Ordering::Relaxed) + 1;
        let out = f();
        if let Ok(mut slots) = self.slots.lock() {
            slots.retain(|_, e| e.used >= epoch || matches!(e.slot, Slot::Loading(_)));
            slots.shrink_to_fit();
        }
        out
    }

    /// Forgets every image that failed to load, so the next ask loads it again (in the
    /// background for this store). Decoded and loading ones stay.
    pub fn retry_failed(&self) {
        if let Ok(mut slots) = self.slots.lock() {
            slots.retain(|_, e| !matches!(e.slot, Slot::Failed(_)));
        }
    }

    /// How many images are held, decoded or not.
    pub fn len(&self) -> usize {
        self.slots.lock().map(|s| s.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn insert(&self, src: String, slot: Slot) {
        let used = self.epoch.load(Ordering::Relaxed);
        if let Ok(mut slots) = self.slots.lock() {
            slots.insert(src, Entry { slot, used });
        }
    }

    /// Moves each time an image finishes loading (or fails), so a view can lay out again.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    /// Runs `f` and says whether it asked for an image that is still loading: what `f` drew
    /// then changes when that image arrives. Images that failed count as settled.
    pub fn awaiting<R>(f: impl FnOnce() -> R) -> (R, bool) {
        let before = AWAITED.replace(false);
        let out = f();
        (out, AWAITED.replace(before))
    }

    /// Runs `f` and says whether it asked for an image that failed to load (a fetch that timed
    /// out, a deleted asset): what `f` drew may change once that source is back.
    pub fn failing<R>(f: impl FnOnce() -> R) -> (R, bool) {
        let before = FAILED.replace(false);
        let out = f();
        (out, FAILED.replace(before))
    }

    /// Runs `f` and says whether it read an image from outside the database (a file path or
    /// a URL): what `f` drew may change with no new revision or asset stamp.
    pub fn external<R>(f: impl FnOnce() -> R) -> (R, bool) {
        let before = EXTERNAL.replace(false);
        let out = f();
        (out, EXTERNAL.replace(before))
    }

    /// A store reading the same assets that decodes inline, for exports: they need every
    /// image now, not on a later frame. It starts with the images this one has decoded.
    pub fn synchronous(&self) -> Images {
        let warm = Images { embedded_only: self.embedded_only, ..Images::new(self.assets.clone(), false) };
        if let (Ok(mine), Ok(mut theirs)) = (self.slots.lock(), warm.slots.lock()) {
            theirs.extend(mine.iter().filter(|(_, e)| matches!(e.slot, Slot::Ready { .. })).map(|(k, e)| (k.clone(), Entry { slot: e.slot.clone(), used: 0 })));
        }
        warm
    }

    /// Like [`Images::synchronous`], for previews drawn on the UI thread: stored images decode
    /// inline, but a remote one not yet here is fetched in the background by this store, and
    /// left out (reported by [`Images::awaiting`] or [`Images::failing`]) rather than waited for.
    pub fn preview(&self) -> Images {
        Images { remote_via: Some(Box::new(self.clone())), ..self.synchronous() }
    }

    /// The image `src` names and its natural size in px, starting a load when it is new.
    pub fn get(&self, src: &str) -> Option<(Pixels, (f32, f32))> {
        self.fetch(src.trim(), MAX_SIDE)
    }

    /// `src` scaled to fit `side` px a side, for a preview tile: small to hold and to draw.
    pub fn thumb(&self, src: &str, side: u32) -> Option<Pixels> {
        self.fetch(src.trim(), side.clamp(1, MAX_SIDE)).map(|(px, _)| px)
    }

    fn fetch(&self, src: &str, side: u32) -> Option<(Pixels, (f32, f32))> {
        if src.is_empty()
            || (self.embedded_only && asset_id(src).is_none() && !src.starts_with("data:"))
        {
            return None;
        }
        let remote = src.starts_with("http://") || src.starts_with("https://");
        if asset_id(src).is_none() && !src.starts_with("data:") {
            EXTERNAL.set(true);
        }
        let slot_key = if side == MAX_SIDE { src.to_owned() } else { format!("{src}{THUMB}{side}") };
        {
            let mut slots = self.slots.lock().ok()?;
            if let Some(e) = slots.get_mut(&slot_key) {
                e.used = self.epoch.load(Ordering::Relaxed);
                return match &e.slot {
                    Slot::Ready { pixels, size } => Some((pixels.clone(), *size)),
                    Slot::Loading(_) => {
                        AWAITED.set(true);
                        None
                    }
                    Slot::Failed(_) => {
                        FAILED.set(true);
                        None
                    }
                };
            }
        }
        if remote && let Some(via) = &self.remote_via {
            return via.fetch(src, side);
        }
        if self.background {
            let token = LOADS.fetch_add(1, Ordering::Relaxed);
            self.insert(slot_key.clone(), Slot::Loading(token));
            let fail_key = slot_key.clone();
            let me = self.clone();
            let owned = src.to_owned();
            let job = move || {
                let slot = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load(&owned, &me.assets, side)))
                    .unwrap_or_else(|_| Slot::Failed(format!("decoding {} stopped unexpectedly", short(&owned))));
                // Only into the slot this load was started for: a forgotten one stays gone.
                if let Ok(mut slots) = me.slots.lock()
                    && let Some(e) = slots.get_mut(&slot_key)
                    && matches!(e.slot, Slot::Loading(t) if t == token)
                {
                    e.slot = slot;
                }
                me.generation.fetch_add(1, Ordering::Relaxed);
            };
            // A fetch waits on the network, so it takes a thread rather than a decoder.
            if remote {
                if let Err(e) = std::thread::Builder::new().name("sheet-image-fetch".into()).spawn(job) {
                    // Settled now, not pending: nothing would ever finish it.
                    self.insert(fail_key, Slot::Failed(format!("could not start fetching {}: {e}", short(src))));
                    self.generation.fetch_add(1, Ordering::Relaxed);
                    FAILED.set(true);
                    return None;
                }
            } else {
                Decoders::shared().run(Box::new(job));
            }
            AWAITED.set(true);
            return None;
        }
        let slot = load(src, &self.assets, side);
        let out = match &slot {
            Slot::Ready { pixels, size } => Some((pixels.clone(), *size)),
            Slot::Failed(_) => {
                FAILED.set(true);
                None
            }
            Slot::Loading(_) => None,
        };
        self.insert(slot_key, slot);
        out
    }

    /// Why `src` did not load, when it failed.
    pub fn error(&self, src: &str) -> Option<String> {
        match self.slots.lock().ok()?.get(src.trim()).map(|e| &e.slot) {
            Some(Slot::Failed(e)) => Some(e.clone()),
            _ => None,
        }
    }

    /// Forgets `src` and its previews so the next use loads it again (an asset replaced or deleted).
    pub fn forget(&self, src: &str) {
        let src = src.trim();
        if let Ok(mut slots) = self.slots.lock() {
            slots.retain(|k, _| k != src && !k.strip_prefix(src).is_some_and(|rest| rest.starts_with(THUMB)));
        }
    }
}

/// The asset id a source names, if it is one of the design's assets.
pub fn asset_id(src: &str) -> Option<&str> {
    let src = src.trim();
    src.strip_prefix("/api/asset/").or_else(|| src.strip_prefix("asset:")).map(|id| id.split(['?', '#']).next().unwrap_or(id)).filter(|id| !id.is_empty())
}

fn bytes_of(src: &str, assets: &AssetSource) -> Result<Vec<u8>, String> {
    if let Some(id) = asset_id(src) {
        return assets(id).ok_or_else(|| format!("asset {id} is not in this database"));
    }
    if let Some(rest) = src.strip_prefix("data:") {
        let (meta, body) = rest.split_once(',').ok_or("a data URL without a comma")?;
        return if meta.ends_with(";base64") {
            sheet_db::b64::decode(body).ok_or_else(|| "a data URL with broken base64".to_owned())
        } else {
            Ok(percent_decode(body))
        };
    }
    if src.starts_with("http://") || src.starts_with("https://") {
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(15)).build();
        let response = agent.get(src).call().map_err(|e| format!("could not fetch {src}: {e}"))?;
        let mut buf = Vec::new();
        response.into_reader().take(MAX_REMOTE_BYTES).read_to_end(&mut buf).map_err(|e| format!("could not read {src}: {e}"))?;
        return Ok(buf);
    }
    let path = src.strip_prefix("file://").unwrap_or(src);
    std::fs::read(path).map_err(|e| format!("could not read {path}: {e}"))
}

pub(crate) fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        // Hex digits read as bytes: a slice of the str could end inside a multibyte character.
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && let (Some(hi), Some(lo)) = (b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex))
        {
            out.push((hi * 16 + lo) as u8);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// Between a source and the side a preview of it fits, in a slot's key. Not valid in a URL.
const THUMB: &str = "\u{0}thumb";

/// Decodes `src`, scaled down to fit `side` px a side.
fn load(src: &str, assets: &AssetSource, side: u32) -> Slot {
    let bytes = match bytes_of(src, assets) {
        Ok(b) => b,
        Err(e) => return Slot::Failed(e),
    };
    let img = match image::load_from_memory(&bytes) {
        Ok(i) => i,
        Err(e) => return Slot::Failed(format!("could not decode {}: {e}", short(src))),
    };
    let (w, h) = (img.width(), img.height());
    let img = if w.max(h) > side { img.thumbnail(side, side) } else { img };
    let rgba = img.into_rgba8();
    let pixels = Pixels::from_rgba(rgba.width(), rgba.height(), rgba.into_raw());
    Slot::Ready { pixels, size: (w as f32, h as f32) }
}

fn short(src: &str) -> String {
    if src.len() > 60 { format!("{}…", &src[..src.char_indices().nth(57).map(|(i, _)| i).unwrap_or(src.len())]) } else { src.to_owned() }
}

/// Every local asset id `doc` refers to in attributes, styles and rules.
pub fn asset_ids_in(doc: &sheet_model::Document) -> Vec<String> {
    sheet_model::assets::references(doc).into_iter().map(str::to_owned).collect()
}
