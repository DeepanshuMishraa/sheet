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

pub type AssetSource = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// A 3D box shares the shader player's device, frame budget and pause behavior.
#[derive(Clone)]
pub struct SceneJob {
    pub key: String,
    pub asset: sheet_3d::Asset,
    pub source: AssetSource,
    pub size: (f32, f32),
    pub scale: f32,
    pub still: bool,
    /// When this frame entered native Play, if it contains this model.
    pub animation: Option<Instant>,
}

#[derive(Clone)]
enum Work {
    Shader(Job),
    Scene(SceneJob),
}

impl Work {
    fn key(&self) -> &str {
        match self {
            Self::Shader(j) => &j.key,
            Self::Scene(j) => &j.key,
        }
    }

    fn signature(&self) -> String {
        match self {
            Self::Shader(j) => j.signature(),
            Self::Scene(j) => format!("{:?}|{:.1}x{:.1}@{:.2}|{}|{:?}", j.asset, j.size.0, j.size.1, j.scale, j.still, j.animation),
        }
    }

    fn animated(&self, scenes: Option<&sheet_3d::Renderer>) -> bool {
        match self {
            Self::Shader(j) => j.animated(),
            Self::Scene(j) => !j.still && (j.asset.params.autorotate != 0.0
                || j.animation.is_some() && scenes.is_some_and(|renderer| renderer.is_animated(&j.asset.id))),
        }
    }
}

#[derive(Default)]
struct State {
    jobs: Vec<(Work, Pixels)>,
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
        self.set_live_jobs(jobs, Vec::new())
    }

    pub fn set_live_jobs(&self, shaders: Vec<Job>, scenes: Vec<SceneJob>) -> HashMap<String, Pixels> {
        let jobs = shaders.into_iter().map(Work::Shader).chain(scenes.into_iter().map(Work::Scene));
        let (lock, cvar) = &*self.shared;
        let Ok(mut state) = lock.lock() else { return HashMap::new() };
        let mut old: HashMap<String, Pixels> = state.jobs.drain(..).map(|(j, p)| (j.key().to_owned(), p)).collect();
        let mut out = HashMap::new();
        for job in jobs {
            let px = old.remove(job.key()).unwrap_or_default();
            out.insert(job.key().to_owned(), px.clone());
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
    let mut scenes: Option<sheet_3d::Renderer> = None;
    let start = Instant::now();
    let mut drawn: HashMap<String, String> = HashMap::new();
    let mut seen = u64::MAX;
    loop {
        let (jobs, generation) = {
            let (lock, cvar) = &*shared;
            let Ok(mut state) = lock.lock() else { return };
            // Sleep until there is something to draw: a change, or a moving shader's next frame.
            let moving = state.jobs.iter().any(|(j, _)| j.animated(scenes.as_ref()));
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
            drawn.retain(|k, _| jobs.iter().any(|(j, _)| j.key() == k));
            if let Some(scenes) = &mut scenes {
                scenes.retain(|id| jobs.iter().any(|(j, _)| matches!(j, Work::Scene(job) if job.asset.id == id)));
            }
        }
        let frame_start = Instant::now();
        let t = start.elapsed().as_secs_f32();
        for (job, px) in &jobs {
            let sig = job.signature();
            let animated = job.animated(scenes.as_ref());
            if !animated && drawn.get(job.key()) == Some(&sig) {
                continue;
            }
            match job {
                Work::Shader(j) => {
                    let at = if animated { t + crate::STILL_SECONDS } else { crate::STILL_SECONDS };
                    match renderer.render(j.shader, &j.params, j.size, j.scale, at) {
                        Ok(f) => px.set(f.width, f.height, f.rgba),
                        Err(e) => eprintln!("[sheet] {e}"),
                    }
                }
                Work::Scene(j) => {
                    let at = if j.still { 0.0 } else { t };
                    let clip = j.animation.filter(|_| !j.still).map_or(0.0, |start| start.elapsed().as_secs_f32());
                    let renderer = scenes.get_or_insert_with(|| sheet_3d::Renderer::new(&gpu));
                    match renderer.render_with_clip_time(&j.asset, j.size, j.scale, at, clip, j.source.as_ref()) {
                        Ok(frame) => {
                            let (w, h) = frame.size();
                            px.set(w, h, frame.rgba());
                        }
                        Err(e) => eprintln!("[sheet] {e}"),
                    }
                }
            }
            drawn.insert(job.key().to_owned(), sig);
        }
        if let Some(rest) = FRAME.checked_sub(frame_start.elapsed()) {
            std::thread::sleep(rest);
        }
    }
}
