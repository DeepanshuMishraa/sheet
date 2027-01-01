//! Headless Play state exploration (`explorePlay`) and deterministic trace runner (`runPlayTrace`)
//! for MCP, with native Taffy overflow checks and labeled contact-sheet PNG rendering.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use serde_json::{Value, json};
use sheet_db::Db;
use sheet_model::frames::{FrameSpec, frame_node};
use sheet_model::interactions::PreviewDevice;
use sheet_model::play::{
    DEFAULT_MAX_DEPTH, DEFAULT_MAX_STATES, ExploreOptions, InputKind, MAX_DEPTH_LIMIT,
    MAX_STATES_LIMIT, MAX_TRACE_STEPS, OverflowEntry, PlaySession, PlayStep, StepEffect,
    TraceOptions,
};
use sheet_model::{Document, ElementNode, Namespace, Node, Operation, Props, TextNode, Transaction};
use sheet_render::capture::{PreviewOptions, preview};
use sheet_render::{CaptureOptions, ImageFormat, Images};

use crate::canvas_tools::discovery;
use crate::frame_overflow::{EDGE_TOLERANCE_PX, crossings};
use crate::tools::{CONTENT_KEY, Call, ToolError, design_images, load, opt_str, str_arg};

const MAX_OVERFLOW_ENTRIES: usize = 20;
const MAX_CONTACT_SHEET_TILES: usize = 24;
const MAX_STEP_CAPTURES: usize = 16;
const CONTACT_SHEET_MAX_PIXELS: u32 = 2_400_000;

fn parse_device(args: &Value) -> Result<Option<PreviewDevice>, ToolError> {
    let Some(raw) = args.get("device") else {
        return Ok(None);
    };
    let key = raw
        .as_str()
        .ok_or_else(|| ToolError("`device` must be one of frame, watch, phone, tablet, desktop or terminal.".into()))?;
    PreviewDevice::from_key(key).map(Some).ok_or_else(|| {
        ToolError(format!(
            "`device` must be frame, watch, phone, tablet, desktop or terminal, not \"{key}\"."
        ))
    })
}

fn parse_bounded_usize(
    args: &Value,
    key: &str,
    default: usize,
    min: usize,
    max: usize,
) -> Result<usize, ToolError> {
    let Some(raw) = args.get(key) else {
        return Ok(default);
    };
    let Some(n) = raw.as_u64() else {
        return Err(ToolError(format!(
            "Pass `{key}` as an integer between {min} and {max}."
        )));
    };
    let n = n as usize;
    if !(min..=max).contains(&n) {
        return Err(ToolError(format!(
            "Pass `{key}` between {min} and {max}, not {n}."
        )));
    }
    Ok(n)
}

fn parse_inputs(args: &Value) -> Result<BTreeSet<InputKind>, ToolError> {
    let Some(raw) = args.get("inputs") else {
        return Ok(InputKind::ALL.into_iter().collect());
    };
    let arr = raw
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| {
            ToolError(
                "Pass `inputs` as a non-empty array of: click, key, hover, contextMenu, longPress, swipe, crown, delay."
                    .into(),
            )
        })?;
    let mut set = BTreeSet::new();
    for item in arr {
        let s = item.as_str().ok_or_else(|| {
            ToolError(
                "Each entry in `inputs` must be a string (click, key, hover, contextMenu, longPress, swipe, crown, delay)."
                    .into(),
            )
        })?;
        let kind = InputKind::parse(s).ok_or_else(|| {
            ToolError(format!(
                "Unknown input kind \"{s}\". Use click, key, hover, contextMenu, longPress, swipe, crown, or delay."
            ))
        })?;
        set.insert(kind);
    }
    Ok(set)
}

fn measure_frame_overflow(doc: &Document, frame_id: &str, images: &Images) -> Vec<OverflowEntry> {
    let Ok(hits) = crossings(doc, frame_id, images) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (node_id, edges) in hits {
        let name = doc.layer_name(&node_id);
        for (i, pixels) in edges.into_iter().enumerate() {
            if pixels > EDGE_TOLERANCE_PX {
                out.push(OverflowEntry {
                    node_id: node_id.clone(),
                    name: name.clone(),
                    edge: ["left", "top", "right", "bottom"][i].to_owned(),
                    pixels: (pixels * 100.0).round() / 100.0,
                });
                if out.len() >= MAX_OVERFLOW_ENTRIES {
                    return out;
                }
            }
        }
    }
    out
}

struct TileSpec {
    badge: String,
    title: String,
    subtitle: String,
    frame_id: String,
    doc: Document,
}

struct ContactSheetOutput {
    bytes: Vec<u8>,
    width: u32,
    height: u32,
    tiles_rendered: usize,
    tiles_omitted: usize,
    tiles: Vec<Value>,
}

fn clip_label(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn make_el(
    id: impl Into<String>,
    parent: Option<String>,
    order: f64,
    tag: &str,
    attrs: &[(&str, &str)],
    styles: &[(&str, String)],
) -> Node {
    let mut attributes = Props::default();
    for (k, v) in attrs {
        attributes.insert((*k).into(), (*v).to_owned());
    }
    let mut style_map = Props::default();
    for (k, v) in styles {
        style_map.insert((*k).into(), v.clone());
    }
    Node::Element(ElementNode {
        id: id.into(),
        parent_id: parent,
        order,
        namespace: Namespace::Html,
        tag: tag.to_owned(),
        attributes,
        styles: style_map,
    })
}

fn make_text(id: impl Into<String>, parent: String, order: f64, text: impl Into<String>) -> Node {
    Node::Text(TextNode {
        id: id.into(),
        parent_id: Some(parent),
        order,
        text: text.into(),
    })
}

fn render_contact_sheet(
    db: &Db,
    base_doc: &Arc<Document>,
    all_tiles: Vec<TileSpec>,
) -> Result<ContactSheetOutput, ToolError> {
    if all_tiles.is_empty() {
        return Err(ToolError("No states available to render in contactSheet.".into()));
    }
    let total = all_tiles.len();
    let tiles_omitted = total.saturating_sub(MAX_CONTACT_SHEET_TILES);
    let tiles: Vec<TileSpec> = all_tiles.into_iter().take(MAX_CONTACT_SHEET_TILES).collect();
    let tiles_rendered = tiles.len();

    let source_images = Images::embedded(design_images(db, base_doc).asset_source());
    let tile_pixel_budget = (1_400_000 / tiles_rendered.max(1) as u32).clamp(40_000, 320_000);

    let mut tile_assets: HashMap<String, Vec<u8>> = HashMap::new();
    let mut rendered_dims: Vec<Option<(u32, u32)>> = Vec::with_capacity(tiles_rendered);
    let mut tile_meta: Vec<Value> = Vec::with_capacity(tiles_rendered);

    for (i, tile) in tiles.iter().enumerate() {
        let opts = CaptureOptions {
            root: Some(&tile.frame_id),
            width: 1440.0,
            pixel_ratio: 1.0,
            format: ImageFormat::Png,
            images: &source_images,
        };
        let preview_opts = PreviewOptions::new(1.0, Some(tile_pixel_budget), None)
            .map_err(|e| ToolError(e.to_string()))?
            .with_devices();
        let captured = preview(Arc::new(tile.doc.clone()), &opts, preview_opts);
        match captured {
            Ok(shot) => {
                let (w, h) = (shot.image.width.max(1), shot.image.height.max(1));
                tile_assets.insert(format!("tile_{i}"), shot.image.bytes);
                rendered_dims.push(Some((w, h)));
                tile_meta.push(json!({
                    "badge": tile.badge,
                    "frameId": tile.frame_id,
                    "title": tile.title,
                    "subtitle": tile.subtitle,
                    "rendered": true,
                }));
            }
            Err(_) => {
                rendered_dims.push(None);
                tile_meta.push(json!({
                    "badge": tile.badge,
                    "frameId": tile.frame_id,
                    "title": tile.title,
                    "subtitle": tile.subtitle,
                    "rendered": false,
                }));
            }
        }
    }

    // Compute contact-sheet grid geometry.
    let cols = match tiles_rendered {
        1 => 1,
        2 => 2,
        3..=6 => 3,
        _ => 4,
    };
    let rows = tiles_rendered.div_ceil(cols);
    let outer_pad = 20.0_f64;
    let gap = 16.0_f64;
    let card_w = 340.0_f64;
    let well_pad = 8.0_f64;
    let max_img_w = card_w - well_pad * 2.0;
    let max_img_h = 340.0_f64;
    let header_h = 46.0_f64;

    let mut draw_sizes: Vec<(f64, f64)> = Vec::with_capacity(tiles_rendered);
    for dims in &rendered_dims {
        let (w, h) = dims.map(|(w, h)| (f64::from(w), f64::from(h))).unwrap_or((320.0, 180.0));
        let scale = (max_img_w / w).min(max_img_h / h);
        let dw = (w * scale).max(32.0).round();
        let dh = (h * scale).max(32.0).round();
        draw_sizes.push((dw, dh));
    }

    let mut row_img_heights = vec![120.0_f64; rows];
    for (i, &(_, dh)) in draw_sizes.iter().enumerate() {
        let r = i / cols;
        row_img_heights[r] = row_img_heights[r].max(dh);
    }

    let sheet_w = outer_pad * 2.0 + cols as f64 * card_w + (cols.saturating_sub(1) as f64) * gap;
    let total_rows_h: f64 = row_img_heights
        .iter()
        .map(|h| header_h + h + well_pad * 2.0 + 2.0)
        .sum();
    let sheet_h = outer_pad * 2.0 + total_rows_h + (rows.saturating_sub(1) as f64) * gap;

    let mut root_frame = frame_node(FrameSpec {
        parent: None,
        order: 0.0,
        name: "Play Contact Sheet",
        left: 0.0,
        top: 0.0,
        width: sheet_w,
        height: sheet_h,
    });
    let root_id = root_frame.id().to_owned();
    if let Node::Element(ref mut el) = root_frame {
        el.styles.insert("background".into(), "#f4f4f5".into());
        el.styles.insert("display".into(), "flex".into());
        el.styles.insert("flex-direction".into(), "column".into());
        el.styles.insert("gap".into(), format!("{gap}px"));
        el.styles.insert("padding".into(), format!("{outer_pad}px"));
        el.styles.insert("box-sizing".into(), "border-box".into());
    }

    let mut ops = vec![Operation::NodeInsert { node: root_frame }];

    for r in 0..rows {
        let row_id = format!("cs_row_{r}");
        let row_img_h = row_img_heights[r];
        let well_h = row_img_h + well_pad * 2.0;
        ops.push(Operation::NodeInsert {
            node: make_el(
                &row_id,
                Some(root_id.clone()),
                r as f64,
                "div",
                &[],
                &[
                    ("display", "flex".into()),
                    ("flex-direction", "row".into()),
                    ("gap", format!("{gap}px")),
                    ("align-items", "flex-start".into()),
                ],
            ),
        });

        for c in 0..cols {
            let idx = r * cols + c;
            if idx >= tiles_rendered {
                break;
            }
            let tile = &tiles[idx];
            let (dw, dh) = draw_sizes[idx];
            let card_id = format!("cs_card_{idx}");
            ops.push(Operation::NodeInsert {
                node: make_el(
                    &card_id,
                    Some(row_id.clone()),
                    c as f64,
                    "div",
                    &[],
                    &[
                        ("width", format!("{card_w}px")),
                        ("background", "#ffffff".into()),
                        ("border", "1px solid #d4d4d8".into()),
                        ("border-radius", "10px".into()),
                        ("overflow", "hidden".into()),
                        ("display", "flex".into()),
                        ("flex-direction", "column".into()),
                        ("box-sizing", "border-box".into()),
                    ],
                ),
            });

            // Header strip
            let hdr_id = format!("cs_hdr_{idx}");
            ops.push(Operation::NodeInsert {
                node: make_el(
                    &hdr_id,
                    Some(card_id.clone()),
                    0.0,
                    "div",
                    &[],
                    &[
                        ("height", format!("{header_h}px")),
                        ("padding", "6px 10px".into()),
                        ("background", "#fafafa".into()),
                        ("border-bottom", "1px solid #e4e4e7".into()),
                        ("display", "flex".into()),
                        ("flex-direction", "column".into()),
                        ("justify-content", "center".into()),
                        ("gap", "2px".into()),
                        ("box-sizing", "border-box".into()),
                    ],
                ),
            });

            let top_id = format!("cs_top_{idx}");
            ops.push(Operation::NodeInsert {
                node: make_el(
                    &top_id,
                    Some(hdr_id.clone()),
                    0.0,
                    "div",
                    &[],
                    &[
                        ("display", "flex".into()),
                        ("flex-direction", "row".into()),
                        ("align-items", "center".into()),
                        ("gap", "6px".into()),
                        ("min-width", "0".into()),
                    ],
                ),
            });

            let badge_id = format!("cs_badge_{idx}");
            ops.push(Operation::NodeInsert {
                node: make_el(
                    &badge_id,
                    Some(top_id.clone()),
                    0.0,
                    "span",
                    &[],
                    &[
                        ("padding", "1px 6px".into()),
                        ("border-radius", "4px".into()),
                        ("background", "#18181b".into()),
                        ("color", "#ffffff".into()),
                        ("font-family", "system-ui, sans-serif".into()),
                        ("font-size", "11px".into()),
                        ("font-weight", "600".into()),
                        ("flex-shrink", "0".into()),
                    ],
                ),
            });
            ops.push(Operation::NodeInsert {
                node: make_text(format!("cs_badge_t_{idx}"), badge_id, 0.0, &tile.badge),
            });

            let title_id = format!("cs_title_{idx}");
            ops.push(Operation::NodeInsert {
                node: make_el(
                    &title_id,
                    Some(top_id.clone()),
                    1.0,
                    "span",
                    &[],
                    &[
                        ("color", "#18181b".into()),
                        ("font-family", "system-ui, sans-serif".into()),
                        ("font-size", "12px".into()),
                        ("font-weight", "600".into()),
                        ("white-space", "nowrap".into()),
                        ("overflow", "hidden".into()),
                        ("text-overflow", "ellipsis".into()),
                    ],
                ),
            });
            ops.push(Operation::NodeInsert {
                node: make_text(
                    format!("cs_title_t_{idx}"),
                    title_id,
                    0.0,
                    clip_label(&tile.title, 34),
                ),
            });

            let sub_id = format!("cs_sub_{idx}");
            ops.push(Operation::NodeInsert {
                node: make_el(
                    &sub_id,
                    Some(hdr_id.clone()),
                    1.0,
                    "div",
                    &[],
                    &[
                        ("color", "#52525b".into()),
                        ("font-family", "system-ui, sans-serif".into()),
                        ("font-size", "11px".into()),
                        ("white-space", "nowrap".into()),
                        ("overflow", "hidden".into()),
                        ("text-overflow", "ellipsis".into()),
                    ],
                ),
            });
            ops.push(Operation::NodeInsert {
                node: make_text(
                    format!("cs_sub_t_{idx}"),
                    sub_id,
                    0.0,
                    clip_label(&tile.subtitle, 46),
                ),
            });

            // Image preview well
            let well_id = format!("cs_well_{idx}");
            ops.push(Operation::NodeInsert {
                node: make_el(
                    &well_id,
                    Some(card_id.clone()),
                    1.0,
                    "div",
                    &[],
                    &[
                        ("width", format!("{card_w}px")),
                        ("height", format!("{well_h}px")),
                        ("padding", format!("{well_pad}px")),
                        ("background", "#f8fafc".into()),
                        ("display", "flex".into()),
                        ("justify-content", "center".into()),
                        ("align-items", "center".into()),
                        ("box-sizing", "border-box".into()),
                    ],
                ),
            });

            if rendered_dims[idx].is_some() {
                let src = format!("asset:tile_{idx}");
                ops.push(Operation::NodeInsert {
                    node: make_el(
                        format!("cs_img_{idx}"),
                        Some(well_id),
                        0.0,
                        "img",
                        &[("src", &src)],
                        &[
                            ("width", format!("{dw}px")),
                            ("height", format!("{dh}px")),
                            ("display", "block".into()),
                            ("border-radius", "4px".into()),
                        ],
                    ),
                });
            } else {
                let empty_id = format!("cs_empty_{idx}");
                ops.push(Operation::NodeInsert {
                    node: make_el(
                        &empty_id,
                        Some(well_id),
                        0.0,
                        "div",
                        &[],
                        &[
                            ("color", "#71717a".into()),
                            ("font-family", "system-ui, sans-serif".into()),
                            ("font-size", "11px".into()),
                        ],
                    ),
                });
                ops.push(Operation::NodeInsert {
                    node: make_text(format!("cs_empty_t_{idx}"), empty_id, 0.0, "Frame not drawn"),
                });
            }
        }
    }

    let sheet_doc = Document::empty("play-contact-sheet", "Play Contact Sheet", 0.0)
        .apply(&Transaction::new("Build contact sheet", ops))
        .map_err(|e| ToolError(format!("Could not build contact sheet ({e}).")))?
        .document;

    let sheet_images = Images::embedded(Arc::new(move |id| tile_assets.get(id).cloned()));
    let shot = preview(
        Arc::new(sheet_doc),
        &CaptureOptions {
            root: Some(&root_id),
            width: sheet_w as f32,
            pixel_ratio: 1.0,
            format: ImageFormat::Png,
            images: &sheet_images,
        },
        PreviewOptions::new(1.0, Some(CONTACT_SHEET_MAX_PIXELS), None)
            .map_err(|e| ToolError(e.to_string()))?,
    )?;

    Ok(ContactSheetOutput {
        bytes: shot.image.bytes,
        width: shot.image.width,
        height: shot.image.height,
        tiles_rendered,
        tiles_omitted,
        tiles: tile_meta,
    })
}

fn capture_single_session(
    db: &Db,
    base_doc: &Arc<Document>,
    session: &PlaySession,
) -> Result<(Vec<u8>, u32, u32), ToolError> {
    let source_images = Images::embedded(design_images(db, base_doc).asset_source());
    let live = session.materialize(base_doc);
    let shot = preview(
        Arc::new(live),
        &CaptureOptions {
            root: Some(&session.current_frame),
            width: 1440.0,
            pixel_ratio: 1.0,
            format: ImageFormat::Png,
            images: &source_images,
        },
        PreviewOptions::new(1.0, Some(1_000_000), None)
            .map_err(|e| ToolError(e.to_string()))?
            .with_devices(),
    )?;
    Ok((shot.image.bytes, shot.image.width, shot.image.height))
}

impl Call<'_> {
    pub(crate) fn explore_play(&self, args: &Value) -> crate::tools::Out {
        let design = str_arg(args, "designId")?;
        let root_id = discovery::optional_id(args, "rootId")?.map(str::to_owned);
        let max_states = parse_bounded_usize(
            args,
            "maxStates",
            DEFAULT_MAX_STATES,
            1,
            MAX_STATES_LIMIT,
        )?;
        let max_depth = parse_bounded_usize(
            args,
            "maxDepth",
            DEFAULT_MAX_DEPTH,
            1,
            MAX_DEPTH_LIMIT,
        )?;
        let inputs = parse_inputs(args)?;
        let device = parse_device(args)?;
        let contact_sheet = discovery::flag(args, "contactSheet")?;

        let (doc, revision) = load(self.db, design)?;
        let options = ExploreOptions { root_id, max_states, max_depth, inputs, device };
        let mut explored = doc.explore_play(&options).map_err(ToolError)?;

        let measure_images = Images::embedded(design_images(self.db, &doc).asset_source());
        let mut overflow_states = 0usize;
        for (state, session) in explored
            .result
            .states
            .iter_mut()
            .zip(&explored.state_sessions)
        {
            let live = session.materialize(&doc);
            let overflows = measure_frame_overflow(&live, &session.current_frame, &measure_images);
            if !overflows.is_empty() {
                overflow_states += 1;
                state.overflowing_nodes = overflows;
            }
        }
        explored.result.summary.overflow_states = overflow_states;

        let mut out = serde_json::to_value(&explored.result)?;
        out["revision"] = json!(revision);

        if contact_sheet {
            let tiles: Vec<TileSpec> = explored
                .result
                .states
                .iter()
                .zip(&explored.state_sessions)
                .map(|(state, session)| {
                    let subtitle = if state.path.is_empty() {
                        "initial".into()
                    } else {
                        state
                            .path
                            .iter()
                            .map(|s| s.short_label(&doc))
                            .collect::<Vec<_>>()
                            .join(" → ")
                    };
                    TileSpec {
                        badge: state.id.clone(),
                        title: state.frame_name.clone(),
                        subtitle,
                        frame_id: session.current_frame.clone(),
                        doc: session.materialize(&doc),
                    }
                })
                .collect();
            let sheet = render_contact_sheet(self.db, &doc, tiles)?;
            out["contactSheet"] = json!({
                "mimeType": "image/png",
                "width": sheet.width,
                "height": sheet.height,
                "tilesRendered": sheet.tiles_rendered,
                "tilesOmitted": sheet.tiles_omitted,
                "tiles": sheet.tiles,
            });
            return Ok(json!({ CONTENT_KEY: [
                { "type": "image", "data": crate::base64_encode(&sheet.bytes), "mimeType": "image/png" },
                { "type": "text", "text": out.to_string() },
            ] }));
        }

        Ok(out)
    }

    pub(crate) fn run_play_trace(&self, args: &Value) -> crate::tools::Out {
        let design = str_arg(args, "designId")?;
        let root_id = discovery::optional_id(args, "rootId")?.map(str::to_owned);
        let device = parse_device(args)?;
        let contact_sheet = discovery::flag(args, "contactSheet")?;

        let raw_steps = args
            .get("steps")
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty() && a.len() <= MAX_TRACE_STEPS)
            .ok_or_else(|| {
                ToolError(format!(
                    "`steps` is required (1 to {MAX_TRACE_STEPS} step objects with `kind`)."
                ))
            })?;
        let mut steps = Vec::with_capacity(raw_steps.len());
        for (i, raw) in raw_steps.iter().enumerate() {
            let step: PlayStep = serde_json::from_value(raw.clone()).map_err(|e| {
                ToolError(format!(
                    "Invalid step at steps[{i}]: {e}. Use kind: click, hover, key, contextMenu, longPress, swipe, crown, setMode, resize, or advanceTime."
                ))
            })?;
            steps.push(step);
        }

        let (doc, revision) = load(self.db, design)?;
        let mut trace = doc
            .run_play_trace(&TraceOptions { root_id, device, steps })
            .map_err(ToolError)?;

        let measure_images = Images::embedded(design_images(self.db, &doc).asset_source());
        let mut overflow_steps = 0usize;
        for (step_res, session) in trace
            .result
            .steps
            .iter_mut()
            .zip(&trace.step_sessions)
        {
            let live = session.materialize(&doc);
            let overflows = measure_frame_overflow(&live, &session.current_frame, &measure_images);
            if !overflows.is_empty() {
                overflow_steps += 1;
                step_res.overflowing_nodes = overflows;
            }
        }
        trace.result.summary.overflow_steps = overflow_steps;

        let mut out = serde_json::to_value(&trace.result)?;
        out["revision"] = json!(revision);
        if let Some(root) = opt_str(args, "rootId") {
            out["rootId"] = json!(root);
        }

        if contact_sheet {
            let mut tiles = Vec::with_capacity(trace.step_sessions.len() + 1);
            tiles.push(TileSpec {
                badge: "0".into(),
                title: doc.layer_name(&trace.initial_session.current_frame),
                subtitle: "initial".into(),
                frame_id: trace.initial_session.current_frame.clone(),
                doc: trace.initial_session.materialize(&doc),
            });
            for (step_res, session) in trace.result.steps.iter().zip(&trace.step_sessions) {
                let mut label = step_res.step.short_label(&doc);
                if step_res.effect == StepEffect::Noop {
                    label.push_str(" [noop]");
                }
                tiles.push(TileSpec {
                    badge: format!("{}", step_res.index + 1),
                    title: doc.layer_name(&session.current_frame),
                    subtitle: label,
                    frame_id: session.current_frame.clone(),
                    doc: session.materialize(&doc),
                });
            }
            let sheet = render_contact_sheet(self.db, &doc, tiles)?;
            out["contactSheet"] = json!({
                "mimeType": "image/png",
                "width": sheet.width,
                "height": sheet.height,
                "tilesRendered": sheet.tiles_rendered,
                "tilesOmitted": sheet.tiles_omitted,
                "tiles": sheet.tiles,
            });
            return Ok(json!({ CONTENT_KEY: [
                { "type": "image", "data": crate::base64_encode(&sheet.bytes), "mimeType": "image/png" },
                { "type": "text", "text": out.to_string() },
            ] }));
        }

        let captured_indices: Vec<usize> = trace
            .result
            .steps
            .iter()
            .enumerate()
            .filter(|(_, s)| s.step.wants_capture())
            .map(|(i, _)| i)
            .take(MAX_STEP_CAPTURES)
            .collect();

        if !captured_indices.is_empty() {
            let mut blocks = Vec::with_capacity(captured_indices.len() + 1);
            let mut captures_meta = Vec::with_capacity(captured_indices.len());
            for idx in captured_indices {
                let session = &trace.step_sessions[idx];
                let step_res = &trace.result.steps[idx];
                match capture_single_session(self.db, &doc, session) {
                    Ok((bytes, width, height)) => {
                        captures_meta.push(json!({
                            "stepIndex": idx,
                            "frameId": session.current_frame,
                            "label": step_res.step.short_label(&doc),
                            "width": width,
                            "height": height,
                            "mimeType": "image/png",
                        }));
                        blocks.push(json!({
                            "type": "image",
                            "data": crate::base64_encode(&bytes),
                            "mimeType": "image/png",
                        }));
                    }
                    Err(err) => {
                        captures_meta.push(json!({
                            "stepIndex": idx,
                            "frameId": session.current_frame,
                            "error": err.0,
                        }));
                    }
                }
            }
            out["captures"] = Value::Array(captures_meta);
            blocks.push(json!({ "type": "text", "text": out.to_string() }));
            return Ok(json!({ CONTENT_KEY: blocks }));
        }

        Ok(out)
    }
}
