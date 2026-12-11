//! Live shaders for a window: one thread with its own GPU device draws every shader the view
//! shows, about 30 times a second while any of them moves, into shared [`rune::Pixels`] the
//! view draws from. Setting pixels wakes the window, so the view never polls.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use rune::Pixels;
use rune::render::Gpu;

use crate::{Params, Renderer, Shader};

const FRAME: Duration = Duration::from_millis(33);

/// One shader box the view shows.
#[derive(Clone, Debug)]
pub struct Job {
    /// Stable per box (a node id, or a gallery slot).
    pub key: String,
    pub shader: &'static Shader,
    pub params: Params,
    /// CSS px.
    pub size: (f32, f32),
    /// Device pixels per px.
    pub scale: f32,
    /// Draw one still frame even if the shader moves (thumbnails).
    pub still: bool,
}

impl Job {
    fn same_frame(&self, other: &Job) -> bool {
        std::ptr::eq(self.shader, other.shader)
            && self.params == other.params
            && self.size == other.size
            && self.scale == other.scale
    }

    fn animated(&self) -> bool {
        !self.still && self.params.number("speed") != 0.0
    }
}

struct Slot {
    job: Job,
    pixels: Pixels,
    animated: bool,
    drawn: AtomicBool,
}

#[derive(Default)]
struct State {
    jobs: Arc<[Slot]>,
    running: bool,
    stopped: bool,
}

type Shared = Arc<(Mutex<State>, Condvar)>;

/// Allocate a device and a thread only while a screen has shader jobs.
#[derive(Clone)]
pub struct Player(Arc<Owner>);

#[derive(Default)]
struct Owner {
    shared: Shared,
}

impl Drop for Owner {
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.0.lock() {
            state.stopped = true;
        }
        self.shared.1.notify_one();
    }
}

impl Default for Player {
    fn default() -> Self {
        Self::spawn()
    }
}

impl Player {
    pub fn spawn() -> Player {
        Player(Arc::default())
    }

    /// Preserve pixel handles across plan changes. A still image need only be
    /// rendered again when an input changed or the last draw never finished.
    pub fn set_jobs(&self, jobs: Vec<Job>) -> HashMap<String, Pixels> {
        let shared = &self.0.shared;
        let (lock, cvar) = &**shared;
        let Ok(mut state) = lock.lock() else {
            return HashMap::new();
        };
        if jobs.is_empty() && state.jobs.is_empty() {
            return HashMap::new();
        }
        // A document edit can replace a layout without touching any shaders.
        // Keep the worker drawing its current frame across such edits.
        if state.running
            && jobs.len() == state.jobs.len()
            && jobs.iter().zip(&*state.jobs).all(|(job, slot)| {
                job.key == slot.job.key && job.still == slot.job.still && job.same_frame(&slot.job)
            })
        {
            return state
                .jobs
                .iter()
                .map(|s| (s.job.key.clone(), s.pixels.clone()))
                .collect();
        }
        let old: HashMap<_, _> = state
            .jobs
            .iter()
            .map(|slot| (slot.job.key.as_str(), slot))
            .collect();
        let mut out = HashMap::with_capacity(jobs.len());
        let next: Arc<[Slot]> = jobs
            .into_iter()
            .map(|job| {
                let prior = old.get(job.key.as_str());
                let pixels = prior.map(|s| s.pixels.clone()).unwrap_or_default();
                let ready = prior
                    .is_some_and(|s| s.drawn.load(Ordering::Acquire) && s.job.same_frame(&job));
                out.insert(job.key.clone(), pixels.clone());
                Slot {
                    animated: job.animated(),
                    job,
                    pixels,
                    drawn: AtomicBool::new(ready),
                }
            })
            .collect();
        let previous = std::mem::replace(&mut state.jobs, next);
        if !state.running
            && state
                .jobs
                .iter()
                .any(|slot| slot.animated || !slot.drawn.load(Ordering::Acquire))
        {
            let worker = shared.clone();
            match std::thread::Builder::new()
                .name("sheet-shaders".into())
                .spawn(move || run(worker))
            {
                Ok(_) => state.running = true,
                Err(e) => eprintln!("[sheet] could not start the shader player: {e}"),
            }
        }
        drop(state);
        cvar.notify_one();
        drop(previous);
        out
    }
}

#[cfg(test)]
#[test]
fn an_empty_window_never_spawns_a_worker() {
    let player = Player::spawn();
    assert!(player.set_jobs(Vec::new()).is_empty());
    assert!(!player.0.shared.0.lock().expect("player state").running);
}

fn run(shared: Shared) {
    let (lock, cvar) = &*shared;
    let gpu = match Gpu::try_new(Gpu::instance(), None) {
        Ok(g) => g,
        Err(e) => {
            if let Ok(mut state) = lock.lock() {
                state.running = false;
            }
            eprintln!("[sheet] shaders draw empty: no GPU for them ({e})");
            return;
        }
    };
    let mut renderer = Renderer::new(&gpu);
    let start = Instant::now();
    let Ok(mut state) = lock.lock() else { return };
    loop {
        if state.stopped || state.jobs.is_empty() {
            state.running = false;
            return;
        }
        let jobs = state.jobs.clone();
        drop(state);
        let frame_start = Instant::now();
        let t = start.elapsed().as_secs_f32() + crate::STILL_SECONDS;
        let mut moving = false;
        for slot in &*jobs {
            moving |= slot.animated;
            if !slot.animated && slot.drawn.load(Ordering::Acquire) {
                continue;
            }
            let job = &slot.job;
            let at = if slot.animated {
                t
            } else {
                crate::STILL_SECONDS
            };
            let rendered = renderer.render(job.shader, &job.params, job.size, job.scale, at);
            // A new plan can arrive during a draw. Don't spend the remainder
            // of this frame rendering a gallery the user already closed.
            let Ok(current) = lock.lock() else { return };
            if current.stopped || !Arc::ptr_eq(&current.jobs, &jobs) {
                break;
            }
            drop(current);
            match rendered {
                Ok(f) => {
                    slot.pixels.set(f.width, f.height, f.rgba);
                    slot.drawn.store(true, Ordering::Release);
                }
                Err(e) => eprintln!("[sheet] {e}"),
            }
        }
        let Ok(current) = lock.lock() else { return };
        let unchanged = |s: &mut State| !s.stopped && Arc::ptr_eq(&s.jobs, &jobs);
        state = if moving {
            let rest = FRAME.saturating_sub(frame_start.elapsed());
            let Ok((s, _)) = cvar.wait_timeout_while(current, rest, unchanged) else {
                return;
            };
            s
        } else {
            // Let a short burst of edits share a device, then release it.
            // The already drawn pixels live with the slots.
            let Ok((mut s, timeout)) =
                cvar.wait_timeout_while(current, Duration::from_secs(2), unchanged)
            else {
                return;
            };
            if timeout.timed_out() && unchanged(&mut s) {
                s.running = false;
                return;
            }
            s
        };
    }
}
