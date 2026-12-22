//! Content access is separate from both format decoding and GPU resource creation.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

pub struct TextureBytes {
    pub key: String,
    pub extension: String,
    pub bytes: Vec<u8>,
}

/// An archive, mod package, or in-memory provider can implement this without changing rendering.
pub trait TextureSource {
    fn read(&self, name: &str) -> Result<TextureBytes, String>;
}

pub struct FileTextures {
    directory: PathBuf,
}
impl FileTextures {
    pub fn new(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
        }
    }
}

fn case_insensitive_file(directory: &Path, name: &str) -> Option<PathBuf> {
    let direct = directory.join(name);
    if direct.is_file() {
        return Some(direct);
    }
    std::fs::read_dir(directory)
        .ok()?
        .flatten()
        .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
        .map(|e| e.path())
}

impl TextureSource for FileTextures {
    fn read(&self, name: &str) -> Result<TextureBytes, String> {
        let name = base_name(name);
        let path = case_insensitive_file(&self.directory.join("maps"), name)
            .or_else(|| case_insensitive_file(&self.directory, name))
            .ok_or_else(|| {
                format!(
                    "Texture {name} not found beside {}",
                    self.directory.display()
                )
            })?;
        let path = path.canonicalize().map_err(|e| e.to_string())?;
        Ok(TextureBytes {
            key: path.to_string_lossy().into_owned(),
            extension: texture_extension(&path.to_string_lossy()),
            bytes: std::fs::read(&path).map_err(|e| e.to_string())?,
        })
    }
}

/// Max exporters frequently store machine-specific absolute Windows paths.
fn base_name(name: &str) -> &str {
    name.rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .trim_matches('"')
}

/// The name under which a model's texture is found on every machine.
pub fn texture_name(name: &str) -> String {
    base_name(name).to_lowercase()
}

pub fn texture_extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("bmp")
        .to_ascii_lowercase()
}

/// Images to use instead of files, by component and `texture_name`.
pub type TextureOverrides = BTreeMap<(String, String), Arc<[u8]>>;

/// Textures of one component of a robot that may come from another machine.
pub struct ComponentTextures<'a> {
    pub files: FileTextures,
    pub component: &'a str,
    pub overrides: &'a TextureOverrides,
}
impl TextureSource for ComponentTextures<'_> {
    fn read(&self, name: &str) -> Result<TextureBytes, String> {
        let key = (self.component.to_string(), texture_name(name));
        let Some(bytes) = self.overrides.get(&key) else {
            return self.files.read(name);
        };
        Ok(TextureBytes {
            extension: texture_extension(&key.1),
            key: format!("override:{}/{}", key.0, key.1),
            bytes: bytes.to_vec(),
        })
    }
}
