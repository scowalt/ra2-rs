//! Optional room password. Only an answer to the host's one-time challenge crosses the wire.
use crate::lobby::Digest;
use serde::{Deserialize, Serialize};

/// The original settings screen accepts this many characters.
pub const MAX_PASSWORD_CHARS: usize = 16;

/// Key derived from the password. Keep it out of `Settings`, which every guest receives.
#[derive(Clone)]
pub struct RoomPassword([u8; 32]);
impl RoomPassword {
    /// A blank password means an open room.
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        (!text.is_empty()).then(|| {
            Self(blake3::derive_key(
                "ra2-rs 2026 room password",
                text.as_bytes(),
            ))
        })
    }
    /// `nonce` identifies the join attempt, so an answer cannot be replayed by another client.
    pub fn answer(&self, challenge: u128, nonce: u64) -> Answer {
        Answer {
            challenge,
            proof: self.proof(challenge, nonce).into(),
        }
    }
    pub fn accepts(&self, answer: &Answer, nonce: u64) -> bool {
        // blake3::Hash compares in constant time.
        self.proof(answer.challenge, nonce) == answer.proof
    }
    fn proof(&self, challenge: u128, nonce: u64) -> blake3::Hash {
        let mut message = challenge.to_le_bytes().to_vec();
        message.extend(nonce.to_le_bytes());
        blake3::keyed_hash(&self.0, &message)
    }
}
impl std::fmt::Debug for RoomPassword {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RoomPassword(..)")
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Answer {
    pub challenge: u128,
    pub proof: Digest,
}
