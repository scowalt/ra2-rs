//! Unpacks a game-data ZIP on mobile, where there is no installer.
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn unpack(reader: impl Read + io::Seek, destination: &Path) -> Result<(), String> {
    unpack_with_progress(reader, destination, |_| {})
}

/// Like [`unpack`], reporting the fraction of entries written so far.
pub fn unpack_with_progress(
    reader: impl Read + io::Seek,
    destination: &Path,
    mut progress: impl FnMut(f32),
) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(reader).map_err(|e| e.to_string())?;
    let total = zip.len().max(1);
    for index in 0..zip.len() {
        progress(index as f32 / total as f32);
        let mut entry = zip.by_index(index).map_err(|e| e.to_string())?;
        let Some(relative) = entry.enclosed_name() else {
            continue;
        };
        let path = destination.join(relative);
        if entry.is_dir() {
            fs::create_dir_all(&path).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut file = fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        io::copy(&mut entry, &mut file).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}
