//! Coalesce identical agent screenshot requests for the same committed document.
//! Exports still render directly. Retain compressed PNG bytes only.

use std::sync::{Arc, Mutex, OnceLock, Weak};

use serde_json::Value;
use sheet_db::Db;
use sheet_model::Document;
use sheet_render::{CaptureOptions, Captured, ImageFormat, Images};

use crate::tools::{ToolError, design_images, opt_str};

#[derive(Clone, PartialEq)]
pub(super) struct View {
    width: f32,
    ratio: f32,
    root: Option<String>,
}

impl View {
    pub fn from_args(args: &Value) -> Self {
        Self {
            width: args
                .get("width")
                .and_then(Value::as_f64)
                .unwrap_or(1440.0)
                .clamp(200.0, 3840.0) as f32,
            ratio: args
                .get("pixelRatio")
                .and_then(Value::as_f64)
                .unwrap_or(1.0)
                .clamp(1.0, 3.0) as f32,
            root: opt_str(args, "rootId").map(str::to_owned),
        }
    }

    pub fn render(
        &self,
        db: &Db,
        doc: Arc<Document>,
        format: ImageFormat,
    ) -> Result<Captured, ToolError> {
        let images = design_images(db, &doc);
        let opts = CaptureOptions {
            root: self.root.as_deref(),
            width: self.width,
            pixel_ratio: self.ratio,
            format,
            images: &images,
        };
        Ok(sheet_render::capture(doc, &opts)?)
    }
}

type Slot = Arc<OnceLock<Result<Arc<Captured>, String>>>;

struct Shot {
    doc: Weak<Document>,
    view: View,
    stamp: i64,
    slot: Slot,
}

#[derive(Default)]
struct Directory {
    // Pending draws are bounded by the number of request workers, independently
    // of the byte and count limits on retained, compressed images.
    pending: Vec<Shot>,
    recent: Vec<Shot>,
}

#[derive(Default)]
pub(super) struct Screenshots(Mutex<Directory>);

impl Screenshots {
    pub fn png(
        &self,
        db: &Db,
        doc: &Arc<Document>,
        args: &Value,
    ) -> Result<Arc<Captured>, ToolError> {
        self.get_or_draw(db, doc, View::from_args(args), |view| {
            view.render(db, doc.clone(), ImageFormat::Png)
        })
    }

    pub(super) fn get_or_draw(
        &self,
        db: &Db,
        doc: &Arc<Document>,
        view: View,
        draw: impl FnOnce(&View) -> Result<Captured, ToolError>,
    ) -> Result<Arc<Captured>, ToolError> {
        const MAX_ITEMS: usize = 4;
        const MAX_BYTES_PER_ITEM: usize = 1024 * 1024;
        let Ok(stamp) = db.asset_stamp() else {
            return draw(&view).map(Arc::new);
        };
        let key = Arc::downgrade(doc);
        let slot = {
            let mut shots = self.0.lock().unwrap_or_else(|e| e.into_inner());
            shots.recent.retain(|s| s.doc.strong_count() > 0 && s.stamp == stamp);
            // An initializer that unwound without waiters left only the directory's Arc.
            shots.pending.retain(|s| Arc::strong_count(&s.slot) > 1);
            let hit = shots.recent.iter().chain(&shots.pending)
                .find(|s| s.stamp == stamp && s.doc.ptr_eq(&key) && s.view == view);
            if let Some(hit) = hit {
                hit.slot.clone()
            } else {
                let slot = Slot::default();
                shots.pending.push(Shot {
                    doc: key,
                    stamp,
                    view: view.clone(),
                    slot: slot.clone(),
                });
                slot
            }
        };
        // The lock protects only the directory. Waiters for this exact shot
        // share its result while other requests can resolve their own assets.
        let mut publish = None;
        let shot = slot.get_or_init(|| {
            let (((result, external), failed), awaiting) =
                Images::awaiting(|| Images::failing(|| Images::external(|| draw(&view))));
            let reusable = !external
                && !failed
                && !awaiting
                && result
                    .as_ref()
                    .is_ok_and(|s| s.bytes.capacity() <= MAX_BYTES_PER_ITEM)
                && db.asset_stamp().ok() == Some(stamp);
            publish = Some(reusable);
            result.map(Arc::new).map_err(|e| e.0)
        });
        // Only the initializer moves the published slot. Hits never lock twice.
        if let Some(keep) = publish {
            let mut shots = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(index) = shots.pending.iter().position(|s| Arc::ptr_eq(&slot, &s.slot)) {
                let finished = shots.pending.swap_remove(index);
                if keep {
                    if shots.recent.len() == MAX_ITEMS {
                        shots.recent.remove(0);
                    }
                    shots.recent.push(finished);
                }
            }
        }
        shot.clone().map_err(ToolError)
    }
}
