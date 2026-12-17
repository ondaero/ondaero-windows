// SPDX-License-Identifier: GPL-3.0-or-later

//! This computer's token at the hub, kept with Windows' own data protection (DPAPI): only this Windows user, on
//! this computer, can read it back; a copied file is useless elsewhere.

use std::path::Path;

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::w;

const FILE: &str = "sync-token.dat";
/// The first version kept it in plain text.
const PLAIN: &str = "sync-token.txt";

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr().cast_mut(),
    }
}

fn taken(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
    unsafe {
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
    }
    bytes
}

fn protect(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(
            &blob(bytes),
            w!("Ondaero"),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
        .ok()?;
    }
    Some(taken(out))
}

fn unprotect(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(
            &blob(bytes),
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
        .ok()?;
    }
    Some(taken(out))
}

/// The token, or empty; one in the first version's plain file is moved into the protected one.
pub fn token(dir: &Path) -> String {
    if let Ok(plain) = std::fs::read_to_string(dir.join(PLAIN)) {
        let plain = plain.trim().to_owned();
        if !plain.is_empty() && keep(dir, &plain) {
            let _ = std::fs::remove_file(dir.join(PLAIN));
        }
        return plain;
    }
    std::fs::read(dir.join(FILE))
        .ok()
        .and_then(|bytes| unprotect(&bytes))
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_default()
}

/// Kept; whether it was.
pub fn keep(dir: &Path, token: &str) -> bool {
    protect(token.as_bytes()).is_some_and(|sealed| std::fs::write(dir.join(FILE), sealed).is_ok())
}

/// Test for existing credentials without decrypting or migrating them.
pub fn present(dir: &Path) -> bool {
    dir.join(FILE).exists() || dir.join(PLAIN).exists()
}

/// A fresh pairing never overwrites an existing protected token.
pub fn keep_new(dir: &Path, token: &str) -> bool {
    use std::io::Write;
    let Some(sealed) = protect(token.as_bytes()) else {
        return false;
    };
    let Ok(mut file) = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join(FILE))
    else {
        return false;
    };
    if file
        .write_all(&sealed)
        .and_then(|_| file.sync_all())
        .is_err()
    {
        drop(file);
        forget_new(dir);
        return false;
    }
    true
}

pub fn forget_new(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(FILE));
}

pub fn forget(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(FILE));
    let _ = std::fs::remove_file(dir.join(PLAIN));
}
