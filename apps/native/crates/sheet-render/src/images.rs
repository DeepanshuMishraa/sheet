//! Images a design shows (`<img src>`, `background-image: url()`), decoded once and shared.
//!
//! Sources: `/api/asset/<id>` (and `asset:<id>`) from the design's own asset table, `data:` URLs,
//! `http(s)://` URLs, and local paths or `file:` URLs. Asset and data images decode on first use;
//! remote ones load on a thread when the store is asynchronous (the editor), or inline when it
//! is not (captures), and `generation` moves when one arrives so the view lays out again.

use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rune::Pixels;

/// Remote images larger than this are refused, as a browser tab would struggle with them too.
const MAX_REMOTE_BYTES: u64 = 25 * 1024 * 1024;
/// Decoded images are scaled down to this many pixels a side.
const MAX_SIDE: u32 = 4096;

/// Asset bytes by id, from whichever database the caller has open.
pub type AssetSource = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

#[derive(Clone)]
enum Slot {
    Loading,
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
}

impl Default for Images {
    fn default() -> Self {
        Images::new(Arc::new(|_| None), false)
    }
}

impl Images {
    /// `background`: load remote images on a thread instead of inline.
    pub fn new(assets: AssetSource, background: bool) -> Images {
        Images { slots: Arc::default(), assets, generation: Arc::default(), epoch: Arc::default(), background, embedded_only: false }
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
            slots.retain(|_, e| e.used >= epoch || matches!(e.slot, Slot::Loading));
            slots.shrink_to_fit();
        }
        out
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

    /// The image `src` names and its natural size in px, starting a load when it is new.
    pub fn get(&self, src: &str) -> Option<(Pixels, (f32, f32))> {
        let src = src.trim();
        if src.is_empty()
            || (self.embedded_only && asset_id(src).is_none() && !src.starts_with("data:"))
        {
            return None;
        }
        {
            let mut slots = self.slots.lock().ok()?;
            if let Some(e) = slots.get_mut(src) {
                e.used = self.epoch.load(Ordering::Relaxed);
                return match &e.slot {
                    Slot::Ready { pixels, size } => Some((pixels.clone(), *size)),
                    _ => None,
                };
            }
        }
        let remote = src.starts_with("http://") || src.starts_with("https://");
        if remote && self.background {
            self.insert(src.to_owned(), Slot::Loading);
            let me = self.clone();
            let owned = src.to_owned();
            let _ = std::thread::Builder::new().name("sheet-image".into()).spawn(move || {
                let slot = load(&owned, &me.assets);
                me.insert(owned, slot);
                me.generation.fetch_add(1, Ordering::Relaxed);
            });
            return None;
        }
        let slot = load(src, &self.assets);
        let out = match &slot {
            Slot::Ready { pixels, size } => Some((pixels.clone(), *size)),
            _ => None,
        };
        self.insert(src.to_owned(), slot);
        out
    }

    /// Why `src` did not load, when it failed.
    pub fn error(&self, src: &str) -> Option<String> {
        match self.slots.lock().ok()?.get(src.trim()).map(|e| &e.slot) {
            Some(Slot::Failed(e)) => Some(e.clone()),
            _ => None,
        }
    }

    /// Forgets `src` so the next use loads it again (an asset replaced or deleted).
    pub fn forget(&self, src: &str) {
        if let Ok(mut slots) = self.slots.lock() {
            slots.remove(src.trim());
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

fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

fn load(src: &str, assets: &AssetSource) -> Slot {
    let bytes = match bytes_of(src, assets) {
        Ok(b) => b,
        Err(e) => return Slot::Failed(e),
    };
    let img = match image::load_from_memory(&bytes) {
        Ok(i) => i,
        Err(e) => return Slot::Failed(format!("could not decode {}: {e}", short(src))),
    };
    let (w, h) = (img.width(), img.height());
    let img = if w.max(h) > MAX_SIDE { img.thumbnail(MAX_SIDE, MAX_SIDE) } else { img };
    let rgba = img.into_rgba8();
    let pixels = Pixels::from_rgba(rgba.width(), rgba.height(), rgba.into_raw());
    Slot::Ready { pixels, size: (w as f32, h as f32) }
}

fn short(src: &str) -> String {
    if src.len() > 60 { format!("{}…", &src[..src.char_indices().nth(57).map(|(i, _)| i).unwrap_or(src.len())]) } else { src.to_owned() }
}

/// Every local asset id `doc` refers to in attributes, styles and rules.
pub fn asset_ids_in(doc: &sheet_model::Document) -> Vec<String> {
    let mut out = std::collections::BTreeSet::new();
    let mut scan = |v: &str| {
        for prefix in ["/api/asset/", "asset:"] {
            for (index, _) in v.match_indices(prefix) {
                let tail = &v[index + prefix.len()..];
                let end = tail.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).unwrap_or(tail.len());
                if end > 0 {
                    out.insert(tail[..end].to_owned());
                }
            }
        }
    };
    for node in doc.nodes.values() {
        if let sheet_model::Node::Element(e) = node {
            e.attributes.values().chain(e.styles.values()).for_each(|v| scan(v));
        }
    }
    for sheet in doc.stylesheets.values() {
        for rule in sheet.rules.values() {
            rule.declarations.values().for_each(|v| scan(v));
        }
    }
    out.into_iter().collect()
}
