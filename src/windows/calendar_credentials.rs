//! User-scoped DPAPI. Never persist a plaintext refresh token.
use windows::{
    Win32::{
        Foundation::{HLOCAL, LocalFree},
        Security::Cryptography::*,
    },
    core::PCWSTR,
};

pub fn random() -> Option<[u8; 32]> {
    let mut buf = [0; 32];
    unsafe {
        BCryptGenRandom(None, &mut buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG)
            .ok()
            .ok()?;
    }
    Some(buf)
}

pub fn transform(bytes: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    if bytes.is_empty() {
        return None;
    }
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into().ok()?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // DPAPI allocates the output with LocalAlloc and only borrows the input.
    unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
        .ok()?;
        if output.pbData.is_null() {
            return None;
        }
        let data = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
        Some(data)
    }
}

#[test]
fn protected_token_round_trip() {
    let token = random().unwrap();
    let protected = transform(&token, true).unwrap();
    assert_ne!(protected, token);
    assert_eq!(transform(&protected, false).unwrap(), token);
    assert!(transform(&protected[1..], false).is_none());
}
