//! Headless Play state exploration (`explorePlay`) and deterministic trace runner (`runPlayTrace`)
//! for MCP, with native Taffy overflow checks and labeled contact-sheet PNG rendering.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use serde_json::{Value, json};
use sheet_css::{StyledTree, Env, cascade::{DynamicState, LiveInput}};
use sheet_layout::Layout;
use sheet_model::play::{self, PlaySurface};
use crate::screenshots::add_diagnostics;
use sheet_model::frames::{FrameSpec, frame_node};
use sheet_model::interactions::PreviewDevice;
use sheet_model::play::{
    DEFAULT_MAX_DEPTH, DEFAULT_MAX_STATES, ExploreOptions, InputKind, MAX_DEPTH_LIMIT,
    MAX_STATES_LIMIT, MAX_TRACE_STEPS, OverflowEntry, PlaySession, PlayStep, StepEffect,
    TraceOptions,
};
use sheet_model::{Document, ElementNode, Namespace, Node, Operation, Props, TextNode, Transaction};
use sheet_render::capture::{Preview, PreviewOptions, preview, preview_layout};
use sheet_render::{CaptureOptions, ImageFormat, Images};

use crate::canvas_tools::discovery;
use crate::frame_overflow::{EDGE_TOLERANCE_PX, layout_crossings, measure};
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

struct LiveFrame {
    doc: Document,
    viewport: (f32, f32),
    styled: StyledTree,
    layout: Layout,
}

fn dynamic(session: &PlaySession) -> DynamicState<'_> {
    DynamicState {
        hovered: session.hovered.as_deref(),
        focus: session.focused.as_deref(),
        focus_visible: session.focus_visible,
        active: None,
    }
}

fn live_frame(mut doc: Document, session: &PlaySession, images: &Images) -> LiveFrame {
    let frame = &session.current_frame;
    let page = sheet_render::page_of(&doc, frame);
    let viewport = session.viewport_override.unwrap_or_else(|| PreviewDevice::Frame.viewport(doc.element(frame)));
    let layout_in = |doc: &Document| sheet_render::lay_out_live_in(doc, &page, viewport, images, dynamic(session));
    let (mut styled, mut layout) = layout_in(&doc);
    for (target, trigger) in &session.overlay.placements {
        if doc.frame_of(target).as_ref() == Some(frame)
            && let Some(styles) = sheet_render::play::beside(&doc, &layout, frame, trigger, target)
        {
            sheet_render::play::place(&mut doc, frame, target, &styles);
            // The next trigger can be inside this popup even if its target is a sibling.
            (styled, layout) = layout_in(&doc);
        }
    }
    LiveFrame { doc, viewport, styled, layout }
}

fn surface(session: &PlaySession, doc: &Document, images: &Images) -> PlaySurface {
    let LiveFrame { doc, viewport, styled, layout } = live_frame(doc.clone(), session, images);
    let mut surface = PlaySurface::default();
    for (id, &i) in layout.by_node.iter() {
        let style = &styled.nodes[layout.boxes[i].styled].style;
        if style.visible { surface.drawn.insert(id.clone()); }
        if style.direction == sheet_css::style::Direction::Rtl { surface.rtl.insert(id.clone()); }
    }
    let page = sheet_render::page_of(&doc, &session.current_frame);
    for frame in doc.top_level_frames() {
        if sheet_render::page_of(&doc, &frame) == page && !surface.drawn.contains(&frame) {
            surface.hidden_frames.insert(frame);
        }
    }
    if !doc.stylesheets.is_empty() {
        let roots = doc.visible_root_ids(&page);
        let sizes = sheet_render::container_sizes(&styled, &layout);
        // The cascade prunes unrequested paths. Include hidden descendants because
        // a hover or focus rule may be what gives them their first layout box.
        let ids = std::iter::once(session.current_frame.clone())
            .chain(doc.descendants(&doc.index(), &session.current_frame)).collect();
        let live = StyledTree::live_styles(&doc, &roots, Env { viewport }, &sizes, dynamic(session), &ids);
        for (id, inputs) in live.inputs {
            if inputs.contains_key(&LiveInput::Hover) { surface.hover.insert(id.clone()); }
            if inputs.keys().any(|input| matches!(input, LiveInput::Focus | LiveInput::FocusVisible | LiveInput::FocusWithin)) {
                surface.focus.insert(id);
            }
        }
    }
    surface
}

fn overflow(base: &Document, session: &PlaySession, images: &Images) -> (Vec<OverflowEntry>, bool, Option<String>) {
    let (live, mut incomplete) = measure(|| live_frame(session.materialize(base), session, images));
    let Ok(hits) = layout_crossings(&live.doc, &session.current_frame, &live.layout) else {
        let message = format!("Frame {} has no layout box in Play. Check its visibility and viewport.", session.current_frame);
        return (Vec::new(), true, Some(message));
    };
    let doc = &live.doc;
    let mut out = Vec::new();
    for (node_id, edges) in hits {
        let name = doc.layer_name(&node_id);
        for (i, pixels) in edges.into_iter().enumerate() {
            if pixels > EDGE_TOLERANCE_PX {
                if out.len() == MAX_OVERFLOW_ENTRIES {
                    incomplete = true;
                    return (out, incomplete, None);
                }
                out.push(OverflowEntry {
                    node_id: node_id.clone(),
                    name: name.clone(),
                    edge: ["left", "top", "right", "bottom"][i].to_owned(),
                    pixels: (pixels * 100.0).round() / 100.0,
                });
            }
        }
    }
    (out, incomplete, None)
}

struct TileSpec<'a> {
    badge: String,
    title: String,
    subtitle: String,
    session: &'a PlaySession,
}

fn capture_session(base: &Document, session: &PlaySession, images: &Images, pixels: u32) -> Result<Preview, ToolError> {
    let LiveFrame { doc, viewport, styled, layout } = live_frame(session.materialize(base), session, images);
    let opts = CaptureOptions {
        root: Some(&session.current_frame), width: viewport.0, pixel_ratio: 1.0, format: ImageFormat::Png, images,
    };
    let request = PreviewOptions::new(1.0, Some(pixels), None)?.with_devices();
    Ok(preview_layout(Arc::new(doc), &opts, request, viewport, styled, layout)?)
}

fn png(bytes: &[u8]) -> Value {
    json!({ "type": "image", "data": crate::base64_encode(bytes), "mimeType": "image/png" })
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

fn render_contact_sheet<'a>(
    base_doc: &Document,
    images: &Images,
    all_tiles: impl ExactSizeIterator<Item = TileSpec<'a>>,
    out: &mut Value,
) -> Result<Value, ToolError> {
    let total = all_tiles.len();
    let tiles: Vec<_> = all_tiles.take(MAX_CONTACT_SHEET_TILES).collect();
    let tiles_rendered = tiles.len();
    let tiles_omitted = total - tiles_rendered;
    let tile_pixel_budget = (1_400_000 / tiles_rendered.max(1) as u32).clamp(40_000, 320_000);

    let mut tile_assets: HashMap<String, Vec<u8>> = HashMap::new();
    let mut rendered_dims: Vec<Option<(u32, u32)>> = Vec::with_capacity(tiles_rendered);
    let mut tile_meta: Vec<Value> = Vec::with_capacity(tiles_rendered);

    for (i, tile) in tiles.iter().enumerate() {
        let mut metadata = json!({
            "badge": tile.badge, "frameId": tile.session.current_frame,
            "title": tile.title, "subtitle": tile.subtitle,
        });
        match capture_session(base_doc, tile.session, images, tile_pixel_budget) {
            Ok(shot) => {
                add_diagnostics(&mut metadata, &shot);
                metadata["rendered"] = json!(true);
                rendered_dims.push(Some((shot.image.width.max(1), shot.image.height.max(1))));
                tile_assets.insert(format!("tile_{i}"), shot.image.bytes);
            }
            Err(err) => {
                metadata["rendered"] = json!(false);
                metadata["complete"] = json!(false);
                metadata["error"] = json!(err.0);
                rendered_dims.push(None);
            }
        }
        tile_meta.push(metadata);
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

    let rendered = tile_meta.iter().filter(|tile| tile["rendered"] == true).count();
    let complete = tile_meta.iter().all(|tile| tile["complete"] == true);
    let mut meta = json!({
        "mimeType": "image/png", "width": shot.image.width, "height": shot.image.height,
        "tilesRendered": rendered, "tilesOmitted": tiles_omitted, "tiles": tile_meta,
    });
    add_diagnostics(&mut meta, &shot);
    if !complete || tiles_omitted > 0 { meta["complete"] = json!(false); }
    out["contactSheet"] = meta;
    Ok(png(&shot.image.bytes))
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
        let images = Images::embedded(design_images(self.db, &doc).asset_source());
        let mut explored = play::explore_in(&doc, &options, Some(&|session, live| surface(session, live, &images))).map_err(ToolError)?;
        let mut overflow_states = 0usize;
        for (state, session) in explored
            .result
            .states
            .iter_mut()
            .zip(&explored.state_sessions)
        {
            (state.overflowing_nodes, state.overflow_incomplete, state.overflow_error) = overflow(&doc, session, &images);
            overflow_states += usize::from(!state.overflowing_nodes.is_empty());
        }
        explored.result.summary.overflow_states = overflow_states;

        let mut out = serde_json::to_value(&explored.result)?;
        out["revision"] = json!(revision);

        if contact_sheet {
            let tiles = explored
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
                        session,
                    }
                });
            let sheet = render_contact_sheet(&doc, &images, tiles, &mut out)?;
            return Ok(json!({ CONTENT_KEY: [sheet, { "type": "text", "text": out.to_string() }] }));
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
        let images = Images::embedded(design_images(self.db, &doc).asset_source());
        let options = TraceOptions { root_id, device, steps };
        let mut trace = play::run_trace_in(&doc, &options, Some(&|session, live| surface(session, live, &images))).map_err(ToolError)?;
        let mut overflow_steps = 0usize;
        for (step_res, session) in trace
            .result
            .steps
            .iter_mut()
            .zip(&trace.step_sessions)
        {
            (step_res.overflowing_nodes, step_res.overflow_incomplete, step_res.overflow_error) = overflow(&doc, session, &images);
            overflow_steps += usize::from(!step_res.overflowing_nodes.is_empty());
        }
        trace.result.summary.overflow_steps = overflow_steps;

        let mut out = serde_json::to_value(&trace.result)?;
        out["revision"] = json!(revision);
        if let Some(root) = opt_str(args, "rootId") {
            out["rootId"] = json!(root);
        }

        let mut blocks = Vec::new();
        if contact_sheet {
            let tiles = (0..trace.step_sessions.len() + 1).map(|i| {
                let (session, subtitle) = if i == 0 {
                    (&trace.initial_session, "initial".to_owned())
                } else {
                    let step = &trace.result.steps[i - 1];
                    let mut label = step.step.short_label(&doc);
                    if step.effect == StepEffect::Noop { label.push_str(" [noop]"); }
                    (&trace.step_sessions[i - 1], label)
                };
                TileSpec { badge: i.to_string(), title: doc.layer_name(&session.current_frame), subtitle, session }
            });
            blocks.push(render_contact_sheet(&doc, &images, tiles, &mut out)?);
        }

        let mut captures = Vec::new();
        let mut omitted = Vec::new();
        for step in trace.result.steps.iter().filter(|s| s.step.wants_capture()) {
            if captures.len() == MAX_STEP_CAPTURES {
                omitted.push(step.index);
                continue;
            }
            let session = &trace.step_sessions[step.index];
            let mut metadata = json!({
                "stepIndex": step.index, "frameId": session.current_frame, "label": step.step.short_label(&doc),
            });
            match capture_session(&doc, session, &images, 1_000_000) {
                Ok(shot) => {
                    add_diagnostics(&mut metadata, &shot);
                    metadata["width"] = json!(shot.image.width);
                    metadata["height"] = json!(shot.image.height);
                    metadata["mimeType"] = json!("image/png");
                    metadata["contentIndex"] = json!(blocks.len());
                    blocks.push(png(&shot.image.bytes));
                }
                Err(err) => {
                    metadata["complete"] = json!(false);
                    metadata["error"] = json!(err.0);
                }
            }
            captures.push(metadata);
        }
        if !captures.is_empty() {
            out["captures"] = json!(captures);
            out["omittedCaptureSteps"] = json!(omitted);
        }
        if blocks.is_empty() { return Ok(out); }
        blocks.push(json!({ "type": "text", "text": out.to_string() }));
        Ok(json!({ CONTENT_KEY: blocks }))
    }
}
