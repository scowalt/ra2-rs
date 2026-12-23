//! Component textures that a robot's owner sees, identified by content.
//!
//! The chassis paint is part of the BOT. The parts bolted to it are drawn with image files
//! from each player's own game folder, and those files may differ: they do not affect
//! physics, so the compatibility manifest ignores them.
use crate::{lobby::Digest, *};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub const MAX_TEXTURE_BYTES: usize = crate::lobby::MAX_BOT_BYTES;
/// Distinct image content of one robot.
pub const MAX_ROBOT_TEXTURE_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_ROBOT_TEXTURES: usize = 256;
/// Component and file names of one robot. Keeps its list inside one control message.
const MAX_NAME_BYTES: usize = 32 * 1024;

/// One image used by one component of a robot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextureRef {
    /// Normalized path of the component definition.
    pub component: String,
    /// Lowercase file name, without folders.
    pub file: String,
    pub digest: Digest,
    pub size: u32,
}

/// A robot's textures together with their content.
pub type Paint = Vec<(TextureRef, Arc<[u8]>)>;

pub fn validate(textures: &[TextureRef]) -> Result<()> {
    let mut names = BTreeSet::new();
    let mut content = BTreeMap::new();
    let mut name_bytes = 0;
    if textures.len() > MAX_ROBOT_TEXTURES {
        return Err(Error::Limit);
    }
    for t in textures {
        name_bytes += t.component.len() + t.file.len();
        if t.component.is_empty()
            || t.file.is_empty()
            || t.file.contains(['/', '\\'])
            || t.size == 0
            || t.size as usize > MAX_TEXTURE_BYTES
        {
            return Err(Error::Limit);
        }
        if !names.insert((&t.component, &t.file))
            || content
                .insert(t.digest, t.size)
                .is_some_and(|size| size != t.size)
        {
            return Err(Error::Conflict);
        }
    }
    if name_bytes > MAX_NAME_BYTES
        || content.values().map(|n| *n as usize).sum::<usize>() > MAX_ROBOT_TEXTURE_BYTES
    {
        return Err(Error::Limit);
    }
    Ok(())
}
