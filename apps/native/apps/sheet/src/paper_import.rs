//! Layers from public Paper files and the clipboard. A worker fetches their pictures
//! so the layers and the pictures land in one undo step.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;
use rune::time::Instant;

use rune::Tx;

use crate::figma_import::Target;
use crate::{App, Screen};

/// Pictures fetched at once.
const FETCHERS: usize = 8;
/// After this long no further picture is started, and the layers land with what there is.
const PATIENCE: Duration = Duration::from_secs(20);

pub struct Picture {
    pub src: String,
    pub media: &'static str,
    pub bytes: Vec<u8>,
}

pub struct Job {
    target: Target,
    html: String,
    parent: Option<String>,
    receiver: Receiver<Vec<Picture>>,
}

fn media(bytes: &[u8]) -> Option<&'static str> {
    sheet_figma::image_media(bytes)
        .or_else(|| std::str::from_utf8(bytes).is_ok_and(sheet_icons::svg::looks_like_svg).then_some("image/svg+xml"))
}

fn fetch(sources: &[String], get: impl Fn(&str) -> Option<Vec<u8>> + Sync) -> Vec<Picture> {
    let (next, started) = (AtomicUsize::new(0), Instant::now());
    let fetcher = || {
        let mut found = Vec::new();
        while started.elapsed() < PATIENCE && let Some(src) = sources.get(next.fetch_add(1, Ordering::Relaxed)) {
            if let Some(bytes) = get(src) && let Some(media) = media(&bytes) {
                found.push(Picture { src: src.clone(), media, bytes });
            }
        }
        found
    };
    std::thread::scope(|scope| {
        let fetchers: Vec<_> = (0..FETCHERS.min(sources.len())).map(|_| scope.spawn(fetcher)).collect();
        fetchers.into_iter().filter_map(|f| f.join().ok()).flatten().collect()
    })
}

/// A file can reference far more pictures than a clipboard selection. Keep the
/// worker's memory bounded even if every image approaches the per-image limit.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn file_pictures(sources: &[String]) -> Vec<Picture> {
    use std::io::Read;
    use sheet_render::images::{MAX_REMOTE_BYTES, public_agent};

    if sources.is_empty() { return Vec::new(); }
    let agent = public_agent();
    let remaining = AtomicUsize::new(256 * 1024 * 1024);
    fetch(sources, |src| {
        if remaining.load(Ordering::Relaxed) == 0 { return None; }
        let mut bytes = Vec::new();
        agent.get(src).call().ok()?.into_reader().take(MAX_REMOTE_BYTES).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 >= MAX_REMOTE_BYTES { return None; }
        remaining.try_update(Ordering::Relaxed, Ordering::Relaxed, |left| left.checked_sub(bytes.len())).ok()?;
        Some(bytes)
    })
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn prepare(mut plan: sheet_paper::file::Plan, pictures: &[Picture]) -> crate::figma_import::Prepared<'_> {
    use sheet_db::ImportAsset;
    use sheet_model::{Node, Operation, Transaction};
    use crate::figma_import::{Prepared, Report};

    let mut assets = Vec::new();
    let mut sources = std::collections::BTreeMap::new();
    for Picture { src, media, bytes } in pictures {
        let name = src.rsplit('/').next().unwrap_or(src);
        let asset = ImportAsset::new(format!("Paper {name}"), media, bytes);
        sources.insert(src.as_str(), format!("/api/asset/{}", asset.id()));
        assets.push(asset);
    }
    // Only touch picture references. A label or text run can itself be a URL.
    for op in &mut plan.operations {
        let Operation::NodeInsert { node: Node::Element(e) } = op else { continue };
        if let Some(src) = e.attributes.get_mut("src") && let Some(local) = sources.get(src.as_str()) {
            src.clone_from(local);
        }
        for value in e.styles.values_mut().filter(|v| v.contains("https://")) {
            let replacements: Vec<_> = sheet_model::assets::urls(value)
                .filter_map(|(range, url)| Some((range, sources.get(url)?))).collect();
            for (range, local) in replacements.into_iter().rev() {
                value.replace_range(range, local);
            }
        }
        if let Some(params) = e.attributes.get_mut("data-shader-params")
            && let Ok(mut json) = serde_json::from_str::<serde_json::Value>(params)
            && let Some(local) = json["image"].as_str().and_then(|src| sources.get(src))
        {
            json["image"] = local.clone().into();
            *params = json.to_string();
        }
    }
    match plan.pictures.len().saturating_sub(assets.len()) {
        0 => {}
        1 => plan.warnings.push("One picture couldn't be saved in the design. It still loads from Paper.".into()),
        n => plan.warnings.push(format!("{n} pictures couldn't be saved in the design. They still load from Paper.")),
    }
    let summary = match (plan.layer_count, plan.page_count) {
        (1, 1) => "Imported 1 Paper layer.".to_owned(),
        (n, 1) => format!("Imported {n} Paper layers."),
        (1, pages) => format!("Imported 1 Paper layer across {pages} pages."),
        (n, pages) => format!("Imported {n} Paper layers across {pages} pages."),
    };
    let report = Report { summary, details: plan.warnings, ..Default::default() };
    Prepared { tx: Transaction::new("Import from Paper", plan.operations), roots: plan.roots, report, assets }
}

impl App {
    /// Pastes layers copied in Paper, once their pictures are here.
    pub fn paste_paper(&mut self, html: String, tx: &mut Tx) {
        let Some(editor) = self.editor() else { return };
        let sources = sheet_paper::from_clipboard(&html, &editor.doc.variables(), None).map(|import| import.pictures).unwrap_or_default();
        let parent = editor.paste_parent();
        let (target, count) = (Target::of(editor), sources.len());
        let (sender, receiver) = mpsc::sync_channel(1);
        let fetching = count > 0 && std::thread::Builder::new().name("sheet-paper-pictures".into()).spawn(move || {
            sheet_render::workers::background_thread();
            let _ = sender.send(fetch(&sources, sheet_render::images::download));
        }).is_ok();
        if !fetching {
            self.with_editor(|e, db| { e.paste_paper(db, &html, parent, &[]); });
            return;
        }
        self.paper_imports.push(Job { target, html, parent, receiver });
        self.with_editor(|e, _| e.status = Some(format!("Getting {count} picture{} from Paper…", if count == 1 { "" } else { "s" })));
        tx.wake_after(Duration::from_millis(80));
    }

    pub fn poll_paper_imports(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        for job in std::mem::take(&mut self.paper_imports) {
            let busy = matches!(&self.screen, Screen::Editor(e) if job.target.is(e) && !e.gesture.is_idle());
            let pictures = match if busy { Err(TryRecvError::Empty) } else { job.receiver.try_recv() } {
                Err(TryRecvError::Empty) => {
                    self.paper_imports.push(job);
                    tx.wake_after(Duration::from_millis(80));
                    continue;
                }
                Err(TryRecvError::Disconnected) => Vec::new(),
                Ok(pictures) => pictures,
            };
            changed = true;
            let editor = match &mut self.screen {
                Screen::Editor(e) if job.target.is(e) => Some(e.as_mut()),
                _ => self.background.iter_mut().find(|e| job.target.is(e)).map(Box::as_mut),
            };
            match (&self.db, editor) {
                (Ok(db), Some(e)) => { e.paste_paper(db, &job.html, job.parent, &pictures); }
                _ => self.with_editor(|e, _| e.status = Some("The design you pasted Paper layers into was closed. Reopen it and paste again.".into())),
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../../../crates/sheet-paper/fixtures/sample.html");
    const PIXEL: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_file_saves_one_picture_for_shared_fills_images_and_shaders() {
        use sheet_model::html::Target;
        let src = "https://app.paper.design/file-assets/Test/Photo.png";
        let doc = sheet_model::Document::empty("test", "Before", 0.);
        let html = format!(r#"<div data-name="{src}" style="background-image:url('{src}')">
            <img src="{src}"><div data-shader="water" data-shader-params='{{"image":"{src}"}}'></div>{src}</div>"#);
        let tree = doc.import_html(&html, Target::Append { parent: None }).unwrap();
        let plan = sheet_paper::file::Plan {
            operations: tree.operations, roots: tree.roots, warnings: vec![],
            pictures: vec![src.into(), "https://app.paper.design/file-assets/Test/Missing.png".into()],
            page_count: 1, layer_count: tree.node_count,
        };
        let pictures = [Picture { src: src.into(), media: "image/png", bytes: PIXEL.to_vec() }];
        let prepared = prepare(plan, &pictures);
        assert_eq!(prepared.assets.len(), 1);
        assert_eq!(prepared.report.details.len(), 1);
        let after = doc.apply(&prepared.tx).unwrap().document;
        let html = after.portable_node_html(&prepared.roots[0]);
        assert_eq!(html.matches(prepared.assets[0].id()).count(), 3, "{html}");
        assert_eq!(html.matches(src).count(), 2, "text and layer names are unchanged");
    }

    #[test]
    fn every_picture_is_asked_for_once_and_only_pictures_are_kept() {
        let sources: Vec<String> = (0..40).map(|i| format!("p{i}")).collect();
        let asked = AtomicUsize::new(0);
        let mut found = fetch(&sources, |src| {
            asked.fetch_add(1, Ordering::Relaxed);
            match src {
                "p0" => None,
                "p1" => Some(b"<html>Not found</html>".to_vec()),
                "p2" => Some(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>".to_vec()),
                _ => Some(PIXEL.to_vec()),
            }
        });
        found.sort_by(|a, b| a.src.cmp(&b.src));
        assert_eq!((asked.into_inner(), found.len()), (40, 38));
        assert_eq!(found.iter().filter(|p| p.media == "image/svg+xml").map(|p| p.src.as_str()).collect::<Vec<_>>(), ["p2"]);
        assert!(fetch(&[], |_| None).is_empty());
    }

    #[test]
    fn layers_pasted_on_page_one_land_there_after_the_selection_moves() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            assert!(ed.paste_html(db, "<div><p>Elsewhere</p></div>"));
            let elsewhere = ed.selected.clone().expect("selected");
            let roots = ed.doc.roots.len();
            assert!(ed.paste_paper(db, SAMPLE, None, &[]));
            assert!(ed.doc.roots.len() > roots, "on the page, not in the selected layer");
            assert!(ed.doc.index().children(&elsewhere).len() == 1);
        });
    }

    #[test]
    fn layers_wait_for_their_pictures_and_land_with_them_in_one_undo_step() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        let mut rt = rune::Runtime::new(app, crate::view, (1100.0, 760.0), rune::Env::default());
        let before = rt.state.editor().expect("editor").doc.clone();
        let src = sheet_paper::from_clipboard(SAMPLE, &Default::default(), None).expect("layers").pictures.remove(0);
        let (sender, receiver) = mpsc::sync_channel(1);
        let target = Target::of(rt.state.editor().expect("editor"));
        rt.state.paper_imports.push(Job { target, html: SAMPLE.into(), parent: None, receiver });
        rt.update(|app, tx| assert!(!app.poll_paper_imports(tx) && app.paper_imports.len() == 1));
        assert_eq!(rt.state.editor().expect("editor").doc.nodes.len(), before.nodes.len());

        sender.send(vec![Picture { src: src.clone(), media: "image/png", bytes: PIXEL.to_vec() }]).expect("send");
        rt.update(|app, tx| assert!(app.poll_paper_imports(tx) && app.paper_imports.is_empty()));
        rt.state.with_editor(|ed, db| {
            let html = ed.doc.portable_node_html(ed.selected.as_deref().expect("pasted"));
            assert!(html.contains("/api/asset/") && !html.contains(&src), "{html}");
            assert_eq!(ed.assets.len(), 1);
            ed.undo(db);
            assert_eq!(ed.doc.nodes, before.nodes);
        });
    }
}
