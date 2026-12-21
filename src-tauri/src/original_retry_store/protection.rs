//! Windows DPAPI binds the exact policy and verification outcome to this user.
//! Domain separation prevents unrelated protected data being treated as a retry.
use std::io;
const CONTEXT: &[u8] = b"JXL Batch Convert / verified original retry / v1";

pub(super) fn seal(bytes: Vec<u8>) -> io::Result<Vec<u8>> {
    crate::user_protection::transform(bytes, true, CONTEXT.to_vec())
}
pub(super) fn open(bytes: Vec<u8>) -> io::Result<Vec<u8>> {
    crate::user_protection::transform(bytes, false, CONTEXT.to_vec())
}
