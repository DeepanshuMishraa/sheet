//! Code through the clipboard: HTML pasted from anywhere lands as editable layers, and the
//! selection copies out as HTML, React or Tailwind.

use sheet_db::Db;
use sheet_model::code::Styling;
use sheet_model::html::Target;
use sheet_model::{Node, Transaction};

use crate::editor::Editor;

/// Tags HTML is pasted into when selected; anything else gets it beside.
const CONTAINERS: &[&str] = &["div", "section", "main", "header", "footer", "nav", "article", "aside", "ul", "ol", "form", "figure", "body"];

/// Whether clipboard text is markup (HTML, or a JSX or TSX module) to import rather than
/// plain words.
pub fn looks_like_html(text: &str) -> bool {
    let t = text.trim();
    (t.starts_with('<') && t.ends_with('>') && !t.starts_with("<?")) || (sheet_model::jsx::looks_like_jsx(t) && t.contains('<') && t.contains("return"))
}

impl Editor {
    /// Imports `html` as layers: inside the selected container, else beside the selection,
    /// else on the page. Returns whether anything was added.
    pub fn paste_html(&mut self, db: &Db, html: &str) -> bool {
        self.paste_code(db, html, sheet_model::jsx::looks_like_jsx(html))
    }

    /// Imports HTML, or a JSX or TSX module when `jsx`, as `paste_html` places it.
    pub fn paste_code(&mut self, db: &Db, html: &str, jsx: bool) -> bool {
        let selected = self.selected.as_deref().and_then(|s| self.doc.nodes.get(s));
        let parent = match selected {
            Some(n) if self.page.as_deref() == Some(n.id()) => Some(n.id().to_owned()),
            Some(Node::Element(e)) if CONTAINERS.contains(&e.tag.as_str()) && self.doc.accepts_children(&e.id) => Some(e.id.clone()),
            Some(n) => n.parent_id().map(str::to_owned),
            None => self.page.clone(),
        };
        if parent.as_deref().is_some_and(|p| !self.doc.accepts_children(p)) {
            self.status = Some("HTML can't be pasted into a component instance outside its slots; paste beside it, or into a slot.".into());
            return false;
        }
        let what = if jsx { "React" } else { "HTML" };
        let target = Target::Append { parent: parent.as_deref() };
        let planned = if jsx { self.doc.import_jsx(html, target) } else { self.doc.import_html(html, target) };
        let plan = match planned {
            Ok(plan) => plan,
            Err(e) => {
                self.status = Some(format!("The pasted {what} was not added: {e}"));
                return false;
            }
        };
        if plan.operations.is_empty() {
            self.status = Some(format!("The pasted {what} had no elements or text to add."));
            return false;
        }
        self.transact(db, Transaction::new(format!("Paste {what}"), plan.operations));
        let Some(root) = plan.roots.first().filter(|r| self.doc.nodes.contains_key(*r)).cloned() else { return false };
        self.select(Some(root));
        let skipped = if plan.warnings.is_empty() { String::new() } else { format!(" {}", plan.warnings.join(" ")) };
        self.status = Some(format!("Pasted {} layers from {what}.{skipped}", plan.node_count));
        true
    }

    /// The selection as portable HTML, for the system clipboard.
    pub fn selection_html(&self) -> Option<String> {
        let id = self.selected.as_deref().filter(|id| self.page.as_deref() != Some(*id) && self.doc.nodes.contains_key(*id))?;
        Some(self.doc.portable_node_html(id))
    }

    /// The selection (or the whole page with nothing selected) as a React module.
    pub fn selection_code(&self, styling: Styling) -> Result<String, String> {
        let root = self.selected.as_deref().filter(|id| self.page.as_deref() != Some(*id));
        self.doc.to_react(root, styling, sheet_model::code::Lang::Tsx)
    }
}

impl crate::App {
    /// ⌘C: keeps the layers for a lossless paste here and puts their HTML on the system
    /// clipboard for code editors and other apps.
    pub fn copy_layers(&mut self, tx: &mut rune::Tx) {
        let Some(e) = self.editor() else { return };
        let (copied, html) = (e.copy_selection(), e.selection_html());
        if copied.is_empty() {
            return;
        }
        self.clipboard = copied;
        if let Some(html) = html {
            tx.copy_rich(rune::ClipboardContent::new(html.clone()).with_html(html.clone()));
            self.clipboard_html = html;
        }
    }

    /// ⌘V: Sheet's own copy pastes as layers; HTML copied anywhere else is imported.
    pub fn paste_layers(&mut self, tx: &mut rune::Tx) {
        tx.read_clipboard::<crate::App>(|s, content, _tx| {
            let text = content.text().trim();
            if let Some(figma) = content.html().into_iter().chain([text]).find(|markup| sheet_figma::is_clipboard(markup)) {
                s.paste_figma(figma.to_owned());
                return;
            }
            let markup = if looks_like_html(text) { Some(text) } else { content.html().filter(|html| looks_like_html(html)) };
            let ours = !s.clipboard.is_empty() && (markup.is_none() || markup == Some(s.clipboard_html.trim()));
            if ours {
                let clip = s.clipboard.clone();
                s.with_editor(|e, db| e.paste(db, &clip));
            } else if let Some(markup) = markup {
                let html = markup.to_owned();
                s.with_editor(|e, db| {
                    e.paste_html(db, &html);
                });
            }
        });
    }

    /// Copies the selection (or the page) as a React module with inline styles or Tailwind.
    pub fn copy_code(&mut self, styling: Styling, tx: &mut rune::Tx) {
        let Some(e) = self.editor_mut() else { return };
        let what = if matches!(styling, Styling::Tailwind) { "React with Tailwind" } else { "React" };
        match e.selection_code(styling) {
            Ok(code) => {
                tx.copy_rich(rune::ClipboardContent::new(code));
                e.status = Some(format!("Copied as {what}."));
            }
            Err(err) => e.status = Some(format!("Could not copy as {what}: {err}")),
        }
    }
}

impl Editor {
    /// Opens HTML, JSX and TSX files onto the canvas, one import (and undo step) each.
    pub fn open_code(&mut self, db: &Db, paths: &[std::path::PathBuf]) {
        let mut problems = Vec::new();
        let mut opened = 0;
        for path in paths {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            let code = match std::fs::read_to_string(path) {
                Ok(c) => c,
                Err(e) => {
                    problems.push(format!("{name} could not be read ({e})"));
                    continue;
                }
            };
            let jsx = match ext.as_str() {
                "jsx" | "tsx" | "js" | "ts" => true,
                "html" | "htm" => false,
                _ => sheet_model::jsx::looks_like_jsx(&code),
            };
            if self.paste_code(db, &code, jsx) {
                opened += 1;
            } else if let Some(s) = self.status.take() {
                problems.push(format!("{name}: {s}"));
            }
        }
        if !problems.is_empty() {
            self.status = Some(format!("{}. {} other file(s) opened.", problems.join("; "), opened));
        }
    }
}
