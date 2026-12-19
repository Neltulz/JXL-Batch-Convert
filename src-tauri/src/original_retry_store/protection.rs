//! Windows DPAPI binds the exact policy and verification outcome to this user.
//! Domain separation prevents unrelated protected data being treated as a retry.
use std::{
    io,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    },
};
pub(super) fn seal(bytes: Vec<u8>) -> io::Result<Vec<u8>> {
    transform(bytes, true)
}
pub(super) fn open(bytes: Vec<u8>) -> io::Result<Vec<u8>> {
    transform(bytes, false)
}
fn transform(mut bytes: Vec<u8>, seal: bool) -> io::Result<Vec<u8>> {
    let mut context = *b"JXL Batch Convert / verified original retry / v1";
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: context.len() as u32,
        pbData: context.as_mut_ptr(),
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into().map_err(io::Error::other)?,
        pbData: bytes.as_mut_ptr(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // Both input buffers outlive the call. DPAPI returns a LocalAlloc buffer.
    unsafe {
        let ok = if seal {
            CryptProtectData(
                &input,
                null(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 || output.pbData.is_null() {
            return Err(io::Error::last_os_error());
        }
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}
