//! One cancellable batch for the visible grid. Only two finished images can
//! wait for the UI. The worker, SQLite connection and GPU go away after a batch.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use sheet_db::Db;
use sheet_render::Images;

use super::{Home, Preview, THUMB, THUMB_PAD, Thumb, read_thumb, write_thumb};

type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
pub(super) struct Loader {
    wake: Option<Wake>,
    batch: Option<Batch>,
}

struct Batch {
    cancel: Arc<AtomicBool>,
    results: mpsc::Receiver<Result<Finished, String>>,
}

impl Drop for Batch {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

struct Job {
    id: String,
    revision: i64,
    stale: bool,
}

struct Finished {
    id: String,
    revision: i64,
    awaiting: Option<u64>,
    preview: Option<Preview>,
}

impl Job {
    fn draw(self, db: &Db, images: &Images, dir: Option<&Path>) -> Finished {
        let Self {
            id,
            revision,
            stale,
        } = self;
        let generation = images.generation();
        let kept = dir.and_then(|dir| db.asset_stamp().ok().map(|s| (dir, s)));
        if !stale
            && let Some(preview) =
                kept.and_then(|(dir, stamp)| read_thumb(dir, &id, revision, stamp))
        {
            return Finished {
                id,
                revision,
                awaiting: None,
                preview: Some(preview),
            };
        }
        let (((preview, external), failed), awaiting) = Images::awaiting(|| {
            Images::failing(|| {
                Images::external(|| {
                    let rec = db.get(&id).ok()?;
                    // An agent may have changed the design since this row was scheduled.
                    if rec.summary.revision != revision {
                        return None;
                    }
                    let (styled, layout) = sheet_render::lay_out(&rec.document, &None, images);
                    match sheet_render::thumbnail(
                        Arc::new(rec.document),
                        styled,
                        layout,
                        THUMB,
                        THUMB_PAD,
                        2.0,
                        images,
                    ) {
                        Ok(Some(px)) => Some(Preview::Image(px)),
                        Ok(None) => Some(Preview::Empty),
                        Err(e) => {
                            eprintln!(
                                "[sheet] the thumbnail of design {id} could not be drawn ({e})"
                            );
                            None
                        }
                    }
                })
            })
        });
        if !awaiting
            && !failed
            && !external
            && let (Some((dir, stamp)), Some(preview)) = (kept, &preview)
            && db.asset_stamp().ok() == Some(stamp)
            && db.revision(&id).ok() == Some(Some(revision))
        {
            write_thumb(dir, &id, revision, stamp, preview);
        }
        Finished {
            id,
            revision,
            awaiting: awaiting.then_some(generation),
            preview,
        }
    }
}

impl Batch {
    fn start(
        path: PathBuf,
        dir: Option<PathBuf>,
        images: Images,
        jobs: Vec<Job>,
        wake: Wake,
    ) -> std::io::Result<Self> {
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let (send, results) = mpsc::sync_channel(2);
        std::thread::Builder::new()
            .name("sheet-thumbnails".into())
            .spawn(move || {
                match Db::open_worker(&path) {
                    Ok(db) => {
                        for job in jobs {
                            if stop.load(Ordering::Acquire) {
                                break;
                            }
                            let result = job.draw(&db, &images.for_thumbnail(), dir.as_deref());
                            if stop.load(Ordering::Acquire) || send.send(Ok(result)).is_err() {
                                break;
                            }
                            wake();
                        }
                    }
                    Err(e) => {
                        let _ = send.send(Err(e.to_string()));
                    }
                }
                drop(send);
                wake();
            })?;
        Ok(Self { cancel, results })
    }
}

impl Home {
    pub fn on_previews_ready(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        self.loader.wake = Some(Arc::new(wake));
    }

    pub(super) fn viewport_changed(&mut self) {
        if let Some(batch) = &self.loader.batch {
            batch.cancel.store(true, Ordering::Release);
        }
        if let Some(wake) = &self.loader.wake {
            wake();
        }
    }

    pub fn park(&mut self) {
        self.loader.batch = None;
        // Keep the first row ready for a quick return to Home. The other
        // previews can be decoded from disk without holding up the editor.
        let keep: Vec<_> = self
            .preview_designs()
            .take(4)
            .map(|d| d.id.clone())
            .collect();
        self.previews.retain(|id, _| keep.contains(id));
    }

    fn jobs(&self) -> Vec<Job> {
        let generation = self.images.generation();
        let mut jobs: Vec<_> = self
            .preview_designs()
            .filter_map(|d| {
                let existing = self
                    .previews
                    .get(&d.id)
                    .filter(|t| t.revision == d.revision);
                if existing.is_some_and(|t| t.awaiting.is_none_or(|g| g == generation)) {
                    return None;
                }
                Some(Job {
                    stale: existing.is_some(),
                    id: d.id.clone(),
                    revision: d.revision,
                })
            })
            .collect();
        jobs.sort_by_key(|job| job.stale);
        jobs
    }

    fn install(&mut self, thumb: Finished) {
        self.previews.insert(
            thumb.id,
            Thumb {
                revision: thumb.revision,
                awaiting: thumb.awaiting,
                preview: thumb.preview.map(Rc::new),
            },
        );
    }

    fn receive_previews(&mut self) -> bool {
        let mut changed = false;
        while let Some(batch) = &self.loader.batch {
            match batch.results.try_recv() {
                Ok(Ok(thumb)) => {
                    if self
                        .preview_designs()
                        .any(|d| d.id == thumb.id && d.revision == thumb.revision)
                    {
                        self.install(thumb);
                        changed = true;
                    }
                }
                Ok(Err(e)) => {
                    eprintln!("[sheet] thumbnails could not open the library ({e})");
                    self.loader.wake = None;
                    self.loader.batch = None;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => self.loader.batch = None,
            }
        }
        changed
    }

    /// Snapshots get no wakeup after the frame they capture. With virtual
    /// rows the visible range first becomes known during that frame.
    pub fn settle_previews(&mut self, db: &Db) -> bool {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut changed = self.build_previews(db, Duration::MAX);
        while (self.previews_pending() || self.previews_awaiting()) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            changed |= self.build_previews(db, Duration::MAX);
        }
        changed
    }

    /// Live windows wake on completion. Headless snapshots and in-memory
    /// databases can finish synchronously before the requested frame.
    pub fn build_previews(&mut self, db: &Db, budget: Duration) -> bool {
        let changed = self.receive_previews();
        if self.loader.batch.is_some() {
            return changed;
        }
        let jobs = self.jobs();
        if jobs.is_empty() {
            return changed;
        }
        if let Some(wake) = self.loader.wake.clone()
            && let Some(path) = db.database_path()
        {
            match Batch::start(
                path.to_owned(),
                self.thumbs.clone(),
                self.images.clone(),
                jobs,
                wake,
            ) {
                Ok(batch) => self.loader.batch = Some(batch),
                Err(e) => {
                    eprintln!("[sheet] could not start the thumbnail worker ({e})");
                    self.loader.wake = None;
                }
            }
            return changed;
        }
        let start = Instant::now();
        for job in jobs {
            self.install(job.draw(db, &self.images, self.thumbs.as_deref()));
            if start.elapsed() >= budget {
                break;
            }
        }
        true
    }
}
