use std::collections::BTreeMap;

use serde_json::{Value, json};
use sheet_model::ops::NodePatch;
use sheet_model::{Document, ElementNode, Namespace, Node, Operation, new_id};

use crate::tools::{Ctx, Out, ToolError, apply_ops, load, opt_str, str_arg};

fn params(args: &Value, styles: &mut BTreeMap<String, Option<String>>) -> Result<(), ToolError> {
    let Some(params) = args.get("params") else {
        return Ok(());
    };
    let fields = params
        .as_object()
        .ok_or("Pass glass params as an object.")?;
    for (key, value) in fields {
        let number = |max: f64| {
            value
                .as_f64()
                .filter(|v| *v >= 0.0 && *v <= max)
                .ok_or_else(|| ToolError(format!("`{key}` must be between 0 and {max}.")))
        };
        let css = match key.as_str() {
            "tint" => value
                .as_str()
                .filter(|v| sheet_css::color::parse_color(v).is_some())
                .ok_or("Pass tint as a CSS color.")?
                .to_owned(),
            "depth" => format!("{}px", number(80.0)?),
            "frost" | "refraction" | "rim" | "shadow" => number(1.0)?.to_string(),
            _ => return Err(ToolError(format!("Unknown glass parameter `{key}`."))),
        };
        styles.insert(format!("--glass-{key}"), Some(css));
    }
    Ok(())
}

fn element(
    doc: &Document,
    args: &Value,
    label: &str,
    size: (f64, f64),
) -> Result<ElementNode, ToolError> {
    let parent = opt_str(args, "parentId");
    let page = opt_str(args, "pageId");
    if parent.is_some_and(|p| doc.element(p).is_none()) {
        return Err(ToolError(
            "parentId must be an element in this design.".into(),
        ));
    }
    if page.is_some_and(|p| !doc.is_page_node(p)) {
        return Err(ToolError("pageId must be a page of this design.".into()));
    }
    let target = parent.or(page);
    let free = doc.free_frame_spot(target);
    let dim = |name, default| {
        args.get(name)
            .and_then(Value::as_f64)
            .filter(|v| *v > 0.0 && *v <= 8192.0)
            .unwrap_or(default)
    };
    let mut styles = BTreeMap::from([
        ("width".into(), format!("{}px", dim("width", size.0))),
        ("height".into(), format!("{}px", dim("height", size.1))),
    ]);
    if parent.is_none() || args.get("left").is_some() || args.get("top").is_some() {
        styles.insert("position".into(), "absolute".into());
        styles.insert(
            "left".into(),
            format!(
                "{}px",
                args.get("left")
                    .and_then(Value::as_f64)
                    .unwrap_or(if parent.is_some() { 0.0 } else { free.0 })
            ),
        );
        styles.insert(
            "top".into(),
            format!(
                "{}px",
                args.get("top")
                    .and_then(Value::as_f64)
                    .unwrap_or(if parent.is_some() { 0.0 } else { free.1 })
            ),
        );
    }
    Ok(ElementNode {
        id: new_id("element"),
        parent_id: target.map(str::to_owned),
        order: doc.next_order(target),
        namespace: Namespace::Html,
        tag: "div".into(),
        attributes: BTreeMap::from([("data-name".into(), label.into())]),
        styles,
    })
}

fn glass_styles(
    args: &Value,
    inserting: bool,
) -> Result<BTreeMap<String, Option<String>>, ToolError> {
    let mut styles = BTreeMap::new();
    if let Some(preset) = opt_str(args, "preset").or(inserting.then_some("regular")) {
        let declarations = sheet_model::glass::preset(preset)
            .ok_or("Use the regular, clear, tinted, dark, frosted, or none preset.")?;
        styles.extend(declarations.into_iter().map(|(k, v)| (k, Some(v))));
    }
    if let Some(shape) = opt_str(args, "shape") {
        let radius = match shape {
            "capsule" => "999px",
            "circle" => "50%",
            "card" => "20px",
            _ => {
                return Err(ToolError(
                    "Use the capsule, circle, or card glass shape.".into(),
                ));
            }
        };
        styles.insert("border-radius".into(), Some(radius.into()));
    } else if inserting {
        styles.insert("border-radius".into(), Some("999px".into()));
    }
    params(args, &mut styles)?;
    Ok(styles)
}

pub(crate) fn run(ctx: &Ctx<'_>, name: &str, args: &Value) -> Out {
    if name == "upload3dAsset" {
        let filename = str_arg(args, "name")?;
        let ext = filename
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .unwrap_or_default();
        let media =
            sheet_3d::Kind::media_type(&ext).ok_or("Use a GLB, glTF, PLY, SPLAT, or SPZ file.")?;
        let kind = sheet_3d::Kind::from_media(media).ok_or("Unknown 3D asset type.")?;
        let bytes = crate::base64_decode(str_arg(args, "data")?)
            .ok_or("Pass the file as base64 in data.")?;
        sheet_3d::Scene::read(kind, &bytes)?;
        let id = ctx.db.create_asset(opt_str(args, "designId"), filename, media, &bytes)?;
        return Ok(json!({ "id": id, "url": format!("/api/asset/{id}"), "mediaType": media }));
    }
    let design = str_arg(args, "designId")?;
    let draft = opt_str(args, "draftId");
    let (doc, revision) = load(ctx.db, design, draft)?;
    let (node_id, label, op) = match name {
        "insertGlass" => {
            let size = if opt_str(args, "shape") == Some("circle") {
                (96.0, 96.0)
            } else {
                (200.0, 64.0)
            };
            let mut node = element(&doc, args, "Liquid Glass", size)?;
            node.styles.extend(
                glass_styles(args, true)?
                    .into_iter()
                    .filter_map(|(k, v)| v.map(|v| (k, v))),
            );
            (
                node.id.clone(),
                "Insert Liquid Glass",
                Operation::NodeInsert {
                    node: Node::Element(node),
                },
            )
        }
        "styleGlass" => {
            let id = str_arg(args, "nodeId")?;
            let styles = glass_styles(args, false)?;
            if styles.is_empty() {
                return Err(ToolError("Pass a glass preset, shape, or params.".into()));
            }
            (
                id.into(),
                "Style Liquid Glass",
                Operation::NodePatch {
                    id: id.into(),
                    patch: NodePatch::Element {
                        tag: None,
                        styles,
                        attributes: BTreeMap::new(),
                    },
                },
            )
        }
        "insertModel" | "insertSplat" => {
            let id = str_arg(args, "assetId")?;
            let kind = if name == "insertModel" {
                sheet_3d::Kind::Model
            } else {
                sheet_3d::Kind::Splat
            };
            let item = ctx
                .db
                .assets(sheet_db::AssetScope::All)?
                .into_iter()
                .find(|(key, _, media, _)| {
                    key == id && sheet_3d::Kind::from_media(media) == Some(kind)
                })
                .ok_or("Use listAssets to find an uploaded asset of the requested 3D type.")?;
            let mut node = element(&doc, args, &item.1, (320.0, 240.0))?;
            let params = args
                .get("params")
                .cloned()
                .map(serde_json::from_value::<sheet_3d::Params>)
                .transpose()?
                .unwrap_or_default()
                .bound();
            sheet_3d::Asset {
                id: id.into(),
                kind,
                params,
            }
            .write(&mut node);
            (
                node.id.clone(),
                "Insert 3D asset",
                Operation::NodeInsert {
                    node: Node::Element(node),
                },
            )
        }
        "style3d" => {
            let id = str_arg(args, "nodeId")?;
            let asset =
                sheet_3d::Asset::of(doc.nodes.get(id)).ok_or("Select a model or splat layer.")?;
            let mut value = serde_json::to_value(asset.params)?;
            let patch = args
                .get("params")
                .and_then(Value::as_object)
                .ok_or("Pass 3D params as an object.")?;
            for (key, next) in patch {
                if value.get(key).is_none() {
                    return Err(ToolError(format!("Unknown 3D parameter `{key}`.")));
                }
                if key == "camera" {
                    let camera = next.as_object().ok_or("Pass camera as an object.")?;
                    for (part, next) in camera {
                        if value["camera"].get(part).is_none() {
                            return Err(ToolError(format!("Unknown camera parameter `{part}`.")));
                        }
                        value["camera"][part] = next.clone();
                    }
                } else {
                    value[key] = next.clone();
                }
            }
            let value = serde_json::from_value::<sheet_3d::Params>(value)?.bound();
            let attributes = BTreeMap::from([(
                sheet_3d::PARAMS.into(),
                Some(serde_json::to_string(&value)?),
            )]);
            (
                id.into(),
                "Style 3D asset",
                Operation::NodePatch {
                    id: id.into(),
                    patch: NodePatch::Element {
                        tag: None,
                        styles: BTreeMap::new(),
                        attributes,
                    },
                },
            )
        }
        _ => return Err(ToolError("Unknown surface tool.".into())),
    };
    let (revision, changed) = apply_ops(
        ctx.db,
        design,
        draft,
        revision,
        label,
        vec![op],
        &ctx.agent.name,
    )?;
    Ok(
        json!({ "nodeId": node_id, "applied": true, "revision": revision, "changedNodeIds": changed }),
    )
}
