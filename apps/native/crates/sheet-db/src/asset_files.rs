use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::DbError;

pub(crate) const INLINE_LIMIT: usize = 8 * 1024 * 1024;

pub(crate) fn io(error: io::Error) -> DbError {
    DbError::Invalid(format!(
        "Could not read or write asset storage ({error}). Check the Sheet data folder and disk space."
    ))
}

pub(crate) fn write(dir: &Path, id: &str, bytes: &[u8]) -> Result<String, DbError> {
    let key = format!("{:x}", Sha256::digest(bytes));
    let path = dir.join(&key);
    if path.is_file() {
        return Ok(key);
    }
    fs::create_dir_all(dir).map_err(io)?;
    let temp = dir.join(format!(".{id}.tmp"));
    let result = (|| {
        let mut file = File::options().write(true).create_new(true).open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        // The published name only ever resolves to a complete file. A concurrent writer
        // with the same hash has the same bytes.
        match fs::rename(&temp, &path) {
            Err(_) if path.is_file() => Ok(()),
            result => result,
        }
    })();
    if temp.is_file() {
        let _ = fs::remove_file(&temp);
    }
    result.map_err(io)?;
    Ok(key)
}

pub(crate) fn is_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn read(
    dir: &Path,
    key: &str,
    media: String,
) -> Result<Option<(String, usize, Box<dyn Read + Send>)>, DbError> {
    // Legacy databases may hold other kinds of storage keys.
    if !is_key(key) {
        return Ok(None);
    }
    let f = File::open(dir.join(key)).map_err(io)?;
    let len = f.metadata().map_err(io)?.len();
    if len > crate::Db::MAX_ASSET_BYTES as u64 {
        return Err(DbError::Invalid(
            "The asset file exceeds the 1 GiB limit.".into(),
        ));
    }
    Ok(Some((media, len as usize, Box::new(f.take(len)))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolled_back_import_reclaims_staged_asset_files() {
        let dir = std::env::temp_dir().join(sheet_model::new_id("sheet-import-asset-test"));
        let db = crate::Db::open(&dir.join("sheet.db")).expect("database");
        let design = db.create("Import").expect("design");
        let bytes = vec![42; INLINE_LIMIT + 1];
        let staged = crate::ImportAsset::new("model.glb".into(), "model/gltf-binary", &bytes);
        let bad = crate::ImportAsset::new("rejected".into(), "application/octet-stream", &[0]);
        let tx = sheet_model::Transaction::new("Import", Vec::new());
        assert!(db.apply_import(&design.id, None, 0, &tx, &[staged, bad]).is_err());
        assert_eq!(db.revision(&design.id).expect("revision"), Some(0));
        assert_eq!(fs::read_dir(dir.join("assets")).expect("asset directory").count(), 0);
        drop(db);
        fs::remove_dir_all(dir).expect("remove fixture");
    }

    #[test]
    fn deduplicated_files_survive_reopening_and_deleting_one_asset() {
        let dir = std::env::temp_dir().join(sheet_model::new_id("sheet-asset-test"));
        let path = dir.join("sheet.db");
        let bytes = vec![42; INLINE_LIMIT + 1];
        let db = crate::Db::open(&path).expect("database opens");
        let a = db.create_asset(None, "one.glb", "model/gltf-binary", &bytes).expect("store bytes");
        let b = db.create_asset(None, "two.glb", "model/gltf-binary", &bytes).expect("store same bytes");
        assert_eq!(fs::read_dir(dir.join("assets")).expect("asset dir").count(), 1);
        db.delete_asset(&a).expect("delete one reference");
        drop(db);
        let db = crate::Db::open(&path).expect("reopen");
        assert!(db.asset_reader(&a).expect("query").is_none());
        assert_eq!(db.asset_bytes(&b).expect("read").expect("asset").1, bytes);
        db.delete_asset(&b).expect("delete last reference");
        assert_eq!(fs::read_dir(dir.join("assets")).expect("asset dir").count(), 0);
        drop(db);
        fs::remove_dir_all(dir).expect("remove fixture folder");
    }
}
