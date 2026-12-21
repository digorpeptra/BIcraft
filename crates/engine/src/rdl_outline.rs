//! `rdl.outline` (G210): the read-only outline of a paginated report file (`.rdl`), read by
//! `bicraft-rdl` (data sources with secrets masked, datasets, report parameters, report items).
//! Role: describe report (legacy)

use std::io::Read as _;
use std::path::Path;

use serde_json::Value;

use crate::Session;
use crate::params::{allow, str_param};

/// `rdl.outline {path}`: the outline of the report definition at `path`; changes nothing.
pub(crate) fn rdl_outline(_s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["path"])?;
    let path = str_param(p, "path")?;
    let bytes = read_capped(Path::new(path)).map_err(|e| format!("{path}: {e}"))?;
    let outline = bicraft_rdl::outline(&bytes).map_err(|e| format!("{path}: {e}"))?;
    serde_json::to_value(outline).map_err(|e| format!("{path}: {e}"))
}

/// The file's bytes, refused past `bicraft_rdl::MAX_BYTES` without reading the rest.
fn read_capped(path: &Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let cap = u64::try_from(bicraft_rdl::MAX_BYTES).unwrap_or(u64::MAX);
    let mut bytes = Vec::new();
    file.take(cap.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > bicraft_rdl::MAX_BYTES {
        return Err(format!(
            "the file is over the {}-byte limit of a report definition",
            bicraft_rdl::MAX_BYTES
        ));
    }
    Ok(bytes)
}
