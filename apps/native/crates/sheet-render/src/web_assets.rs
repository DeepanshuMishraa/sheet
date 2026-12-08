//! Copy 3D resources alongside a web export. Large sidecars stream directly from disk.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::Path;

use sheet_db::Db;

/// Prepares a web file's relative 3D URLs and writes the resources it references. Fetching these
/// files requires serving the export's folder over HTTP.
pub fn save_web_assets(db: &Db, output: &Path, content: &str) -> Result<String, String> {
    if !content.contains("data-3d-src") {
        return Ok(content.into());
    }
    let folder = output
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("sheet-assets");
    let mut content = content.to_owned();
    for (id, name, media, _) in db.assets(sheet_db::AssetScope::All).map_err(|e| e.to_string())? {
        let Some(kind) = sheet_3d::Kind::from_media(&media) else {
            continue;
        };
        if id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            continue;
        }
        let from = format!("\"/api/asset/{id}\"");
        if !content.contains(&from) {
            continue;
        }
        let extension = match kind {
            sheet_3d::Kind::Model => {
                if media == "model/gltf-binary" {
                    "glb"
                } else {
                    "gltf"
                }
            }
            sheet_3d::Kind::Splat => match name
                .rsplit_once('.')
                .map(|(_, ext)| ext.to_ascii_lowercase())
                .as_deref()
            {
                Some("spz") => "spz",
                Some("ply") => "ply",
                _ => "splat",
            },
        };
        let filename = format!("{id}.{extension}");
        let Some((_, size, mut data)) = db.asset_reader(&id).map_err(|e| e.to_string())? else {
            return Err(format!(
                "The file for “{name}” is missing from the asset library."
            ));
        };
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
        content = content.replace(&from, &format!("\"./sheet-assets/{filename}\""));
    }
    if content.contains("./sheet-assets/render-scenes.mjs") {
        fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let runtime = format!("{}\nexport {{ mountSheetScenes }};\n", sheet_model::SCENE_RUNTIME);
        fs::write(folder.join("render-scenes.mjs"), runtime).map_err(|e| e.to_string())?;
        fs::write(
            folder.join("render-scenes.d.mts"),
            "export function mountSheetScenes(root: ParentNode, base?: string): () => void;\n",
        ).map_err(|e| e.to_string())?;
    }
    Ok(content)
}
