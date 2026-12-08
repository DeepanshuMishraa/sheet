//! Copy 3D resources alongside a web export. Large sidecars stream directly from disk.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::Path;

use sheet_db::Db;

pub struct WebAssets {
    files: std::collections::HashMap<String, (String, String)>,
}

impl WebAssets {
    /// Rewrites stored 3D references in the export document before markup is generated.
    pub fn prepare(db: &Db, doc: &mut sheet_model::Document) -> Result<Self, String> {
        use sheet_3d::{Kind, SOURCE};
        let ids: std::collections::HashSet<String> = doc.nodes.values().filter_map(|node| {
            let source = node.as_element()?.attributes.get(SOURCE)?;
            sheet_model::assets::id(source).map(str::to_owned)
        }).collect();
        let mut files = std::collections::HashMap::new();
        if ids.is_empty() {
            return Ok(Self { files });
        }
        for (id, name, media, _) in db.assets(sheet_db::AssetScope::All).map_err(|e| e.to_string())? {
            if !ids.contains(&id) {
                continue;
            }
            let Some(kind) = Kind::from_media(&media) else { continue };
            let extension = match kind {
                Kind::Model if media == "model/gltf-binary" => "glb",
                Kind::Model => "gltf",
                Kind::Splat => match name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).as_deref() {
                    Some("spz") => "spz",
                    Some("ply") => "ply",
                    _ => "splat",
                },
            };
            let filename = format!("{id}.{extension}");
            files.insert(id, (name, filename));
        }
        for node in doc.nodes.values_mut() {
            let sheet_model::Node::Element(element) = node else { continue };
            if let Some(source) = element.attributes.get_mut(SOURCE)
                && let Some(id) = sheet_model::assets::id(source)
                && let Some((_, filename)) = files.get(id)
            {
                *source = format!("./sheet-assets/{filename}");
            }
        }
        Ok(Self { files })
    }

    pub fn save(&self, db: &Db, output: &Path, content: &str) -> Result<(), String> {
        let folder = output.parent().unwrap_or_else(|| Path::new(".")).join("sheet-assets");
        for (id, (name, filename)) in &self.files {
            if !content.contains(&format!("data-3d-src=\"./sheet-assets/{filename}\"")) {
                continue;
            }
            let Some((_, size, mut data)) = db.asset_reader(id).map_err(|e| e.to_string())? else {
                return Err(format!("The file for “{name}” is missing from the asset library."));
            };
            if filename.ends_with(".spz") {
                let Some((_, _, header)) = db.asset_reader(id).map_err(|e| e.to_string())? else {
                    return Err(format!("The file for “{name}” is missing from the asset library."));
                };
                sheet_3d::check_web_spz(header).map_err(|error| format!("Could not export “{name}”: {error}"))?;
            }
            let mut finish = || -> io::Result<()> {
                fs::create_dir_all(&folder)?;
                let path = folder.join(&filename);
                let temp = folder.join(sheet_model::new_id(".export"));
                let result = (|| {
                    let mut file =
                        BufWriter::new(File::options().create_new(true).write(true).open(&temp)?);
                    let written = io::copy(&mut data, &mut file)?;
                    if written != size as u64 {
                        return Err(io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "the 3D asset is incomplete",
                        ));
                    }
                    file.flush()?;
                    drop(file);
                    fs::rename(&temp, &path)?;
                    Ok(())
                })();
                if result.is_err() {
                    let _ = fs::remove_file(temp);
                }
                result
            };
            finish().map_err(|e| format!("Could not export “{name}” ({e})."))?;
        }
        if content.contains("./sheet-assets/render-scenes.mjs") {
            fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            let runtime = sheet_model::SCENE_RUNTIME
                .replace("import(\"@google/model-viewer\")", "import(\"https://esm.sh/@google/model-viewer@4.1.0?target=es2022\")")
                .replace("import(\"three\")", "import(\"https://esm.sh/three@0.180.0?target=es2022\")")
                .replace("import(\"@sparkjsdev/spark\")", "import(\"https://esm.sh/@sparkjsdev/spark@2.4.0?deps=three@0.180.0&target=es2022\")");
            fs::write(folder.join("render-scenes.mjs"), format!("{runtime}\nexport {{ mountSheetScenes }};\n")).map_err(|e| e.to_string())?;
            fs::write(
                folder.join("render-scenes.d.mts"),
                "export function mountSheetScenes(root: ParentNode, base?: string): () => void;\n",
            ).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheet_model::{Document, Transaction, html::Target};

    #[test]
    fn rewrites_3d_attributes_but_preserves_authored_text() {
        let db = Db::in_memory().expect("database");
        let id = db.create_asset(None, "Model.glb", "model/gltf-binary", b"fixture").expect("asset");
        let doc = Document::empty("d", "Design", 1.0);
        let html = format!(r#"<div data-3d="model" data-3d-src="asset:{id}"></div><p>"/api/asset/{id}"</p>"#);
        let import = doc.import_html(&html, Target::Append { parent: None }).expect("import");
        let mut exported = doc.apply(&Transaction::new("Import", import.operations)).expect("apply").document;
        let assets = WebAssets::prepare(&db, &mut exported).expect("prepare");
        let html = exported.to_page();
        assert!(html.contains(&format!(r#"data-3d-src="./sheet-assets/{id}.glb""#)));
        assert!(html.contains(&format!(r#">"/api/asset/{id}"</p>"#)));
        let folder = std::env::temp_dir().join(sheet_model::new_id("web-export-test"));
        assets.save(&db, &folder.join("index.html"), &html).expect("write asset");
        assert_eq!(fs::read(folder.join(format!("sheet-assets/{id}.glb"))).expect("read exported asset"), b"fixture");
        fs::remove_dir_all(folder).expect("remove fixture");
    }
}
