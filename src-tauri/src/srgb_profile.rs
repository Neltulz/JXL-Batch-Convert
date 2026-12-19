//! Recognition of the exact Windows sRGB profile, with bounded intent variants.
use sha2::{Digest, Sha256};

pub(crate) fn is_windows_srgb(profile: &[u8]) -> bool {
    const HASH: [u8; 32] = [
        0x2b, 0x3a, 0xa1, 0x64, 0x57, 0x79, 0xa9, 0xe6, 0x34, 0x74, 0x4f, 0xaf,
        0x9b, 0x01, 0xe9, 0x10, 0x2b, 0x0c, 0x9b, 0x88, 0xfd, 0x6d, 0xec, 0xed,
        0x79, 0x34, 0xdf, 0x86, 0xb9, 0x49, 0xaf, 0x7e,
    ];
    if profile.len() != 3144 || !matches!(&profile[64..68], [0, 0, 0, 0] | [0, 0, 0, 1]) {
        return false;
    }
    let mut normalized = profile.to_vec();
    normalized[67] = 0;
    Sha256::digest(&normalized).as_slice() == HASH
}
