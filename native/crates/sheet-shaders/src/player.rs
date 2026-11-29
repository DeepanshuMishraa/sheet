//! Live shaders for a window: one thread with its own GPU device draws every shader the view
//! shows, about 30 times a second while any of them moves, into shared [`rune::Pixels`] the
//! view draws from. Setting pixels wakes the window, so the view never polls.

use std::collections::HashMap;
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
    fn signature(&self) -> String {
        format!("{}|{}|{:.1}x{:.1}@{:.2}", self.shader.name, self.params.to_json_string(), self.size.0, self.size.1, self.scale)
    }

    fn animated(&self) -> bool {
        !self.still && self.params.number("speed") != 0.0
    }
}

#[derive(Default)]
struct State {
    jobs: Vec<(Job, Pixels)>,
    generation: u64,
    stopped: bool,
}

/// A handle to the player thread; clones share it. The thread ends with the last handle.
#[derive(Clone)]
pub struct Player {
    shared: Arc<(Mutex<State>, Condvar)>,
    _owner: Arc<Owner>,
}

struct Owner(Arc<(Mutex<State>, Condvar)>);

impl Drop for Owner {
    fn drop(&mut self) {
        if let Ok(mut s) = self.0.0.lock() {
            s.stopped = true;
        }
        self.0.1.notify_all();
    }
}

impl Default for Player {
    fn default() -> Self {
        Self::spawn()
    }
}

impl Player {
    pub fn spawn() -> Player {
        let shared = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let thread_shared = shared.clone();
        let _ = std::thread::Builder::new().name("sheet-shaders".into()).spawn(move || run(thread_shared));
        Player { shared: shared.clone(), _owner: Arc::new(Owner(shared)) }
    }

    /// Replaces what the view shows; returns each job's pixels by key. A box that keeps its
    /// key keeps its pixels, so its last frame stays up until the next one is drawn.
    pub fn set_jobs(&self, jobs: Vec<Job>) -> HashMap<String, Pixels> {
        let (lock, cvar) = &*self.shared;
        let Ok(mut state) = lock.lock() else { return HashMap::new() };
        let mut old: HashMap<String, Pixels> = state.jobs.drain(..).map(|(j, p)| (j.key, p)).collect();
        let mut out = HashMap::new();
        for job in jobs {
            let px = old.remove(&job.key).unwrap_or_default();
            out.insert(job.key.clone(), px.clone());
            state.jobs.push((job, px));
        }
        state.generation += 1;
        cvar.notify_all();
        out
    }
}

fn run(shared: Arc<(Mutex<State>, Condvar)>) {
    let gpu = match Gpu::try_new(Gpu::instance(), None) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("[sheet] shaders draw empty: no GPU for them ({e})");
            return;
        }
    };
    let mut renderer = Renderer::new(&gpu);
    let start = Instant::now();
    let mut drawn: HashMap<String, String> = HashMap::new();
    let mut seen = u64::MAX;
    loop {
        let (jobs, generation) = {
            let (lock, cvar) = &*shared;
            let Ok(mut state) = lock.lock() else { return };
            // Sleep until there is something to draw: a change, or a moving shader's next frame.
            let moving = state.jobs.iter().any(|(j, _)| j.animated());
            if !moving && state.generation == seen && !state.stopped {
                state = match cvar.wait_timeout(state, Duration::from_millis(500)) {
                    Ok((s, _)) => s,
                    Err(_) => return,
                };
            }
            if state.stopped {
                return;
            }
            (state.jobs.clone(), state.generation)
        };
        if generation != seen {
            seen = generation;
            drawn.retain(|k, _| jobs.iter().any(|(j, _)| &j.key == k));
        }
        let frame_start = Instant::now();
        let t = start.elapsed().as_secs_f32();
        for (job, px) in &jobs {
            let sig = job.signature();
            if !job.animated() && drawn.get(&job.key) == Some(&sig) {
                continue;
            }
            // A still shader shows the same frame as captures; a moving one runs on the clock.
            let at = if job.animated() { t + crate::STILL_SECONDS } else { crate::STILL_SECONDS };
            match renderer.render(job.shader, &job.params, job.size, job.scale, at) {
                Ok(f) => px.set(f.width, f.height, f.rgba),
                Err(e) => eprintln!("[sheet] {e}"),
            }
            drawn.insert(job.key.clone(), sig);
        }
        if let Some(rest) = FRAME.checked_sub(frame_start.elapsed()) {
            std::thread::sleep(rest);
        }
    }
}
