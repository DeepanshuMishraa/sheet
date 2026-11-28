use sheet_css::{Env, StyledTree};
use sheet_model::Document;

use crate::{Content, Host, Layout, TextRun, layout};

/// Monospace-ish metrics: every char is half the font size wide.
struct Fixed;

impl Host for Fixed {
    fn measure_text(&mut self, run: &TextRun, max_width: Option<f32>) -> (f32, f32) {
        let cw = run.base.size * 0.5;
        let lh = run.base.line_height;
        let total = run.text.chars().count() as f32 * cw;
        match max_width {
            None => (total, lh),
            Some(0.0) => {
                let longest = run.text.split_whitespace().map(|w| w.chars().count()).max().unwrap_or(0) as f32 * cw;
                (longest, lh * run.text.split_whitespace().count().max(1) as f32)
            }
            Some(w) => {
                let lines = (total / w.max(cw)).ceil().max(1.0);
                (total.min(w), lh * lines)
            }
        }
    }
    fn image_size(&mut self, _src: &str) -> Option<(f32, f32)> {
        None
    }
}

fn lay(json: &str) -> (Document, Layout) {
    let Ok(doc) = Document::parse(json) else { panic!("parses") };
    let st = StyledTree::build(&doc, &doc.ordered_roots(), Env { viewport: (1000.0, 800.0) });
    let l = layout(&st, (1000.0, 800.0), &mut Fixed);
    (doc, l)
}

fn rect(l: &Layout, id: &str) -> [f32; 4] {
    l.boxes[l.by_node[id]].rect
}

const CARD: &str = r##"{
  "model":"web","schemaVersion":3,"id":"d","name":"Doc",
  "nodes":{
    "frame":{"kind":"element","id":"frame","parentId":null,"order":1,"namespace":"html","tag":"div","attributes":{},
      "styles":{"position":"absolute","left":"100px","top":"50px","width":"400px","height":"300px","display":"flex","flex-direction":"column","padding":"20px","gap":"10px","box-sizing":"border-box"}},
    "a":{"kind":"element","id":"a","parentId":"frame","order":1,"namespace":"html","tag":"div","attributes":{},"styles":{"height":"40px"}},
    "b":{"kind":"element","id":"b","parentId":"frame","order":2,"namespace":"html","tag":"p","attributes":{},"styles":{"margin":"0","font-size":"10px","line-height":"20px"}},
    "bt":{"kind":"text","id":"bt","parentId":"b","order":1,"text":"Hello <b>"},
    "bs":{"kind":"element","id":"bs","parentId":"b","order":2,"namespace":"html","tag":"strong","attributes":{},"styles":{}},
    "bst":{"kind":"text","id":"bst","parentId":"bs","order":1,"text":"world"},
    "c":{"kind":"element","id":"c","parentId":"frame","order":3,"namespace":"html","tag":"div","attributes":{},"styles":{"width":"calc(100% - 60px)","flex-grow":"1"}}
  },
  "roots":["frame"],"stylesheets":{},"stylesheetOrder":[],"components":{},"instances":{},"metadata":{"createdAt":0,"updatedAt":0}
}"##;

#[test]
fn flex_column_with_text_and_calc() {
    let (_, l) = lay(CARD);
    assert_eq!(rect(&l, "frame"), [100.0, 50.0, 400.0, 300.0]);
    assert_eq!(rect(&l, "a"), [120.0, 70.0, 360.0, 40.0]);
    let b = rect(&l, "b");
    assert_eq!((b[1], b[3]), (120.0, 20.0));
    let p = &l.boxes[l.by_node["b"]];
    let Content::Text(run) = &l.boxes[p.children[0]].content else { panic!("paragraph leaf") };
    // No white space between the text and <strong>, so none between the words.
    assert_eq!(run.text, "Hello <b>world");
    assert!(run.spans.iter().any(|s| s.weight == Some(700.0)));
    let c = rect(&l, "c");
    // 100% of the 360 content width, minus 60.
    assert_eq!(c[2], 300.0);
    // Grows into what is left: 300 - 40 (padding) - 40 - 20 - 2 gaps of 10.
    assert_eq!(c[3], 180.0);
}

#[test]
fn real_designs_lay_out_without_panicking() {
    let Ok(dir) = std::env::var("SHEET_DOC_DIR") else { return };
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    for e in entries.flatten() {
        let Ok(json) = std::fs::read_to_string(e.path()) else { continue };
        let Ok(doc) = Document::parse(&json) else { continue };
        let st = StyledTree::build(&doc, &doc.visible_roots(&None), Env { viewport: (1440.0, 900.0) });
        let l = layout(&st, (1440.0, 900.0), &mut Fixed);
        assert!(!l.boxes.is_empty(), "{:?}", e.path());
    }
}
