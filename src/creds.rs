//! Reuse the user's existing GitHub sign-in for Copilot: environment tokens first, then the
//! Copilot CLI and GitHub CLI logins stored in Windows Credential Manager. Tokens stay in
//! memory only and are never logged or written anywhere.

use std::ffi::c_void;

use windows_sys::Win32::Security::Credentials::{
    CRED_TYPE_GENERIC, CREDENTIALW, CredEnumerateW, CredFree,
};

pub struct TokenCandidate {
    pub source: String,
    pub token: String,
}

const ENV_VARS: [&str; 3] = ["COPILOT_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN"];

/// Credential Manager targets written by `copilot login` and `gh auth login`.
const STORES: [(&str, &str); 2] = [
    ("copilot-cli/https://github.com:*", "Copilot CLI sign-in"),
    ("gh:github.com:*", "GitHub CLI sign-in"),
];

pub fn token_candidates() -> Vec<TokenCandidate> {
    let mut out: Vec<TokenCandidate> = Vec::new();
    let mut push = |source: String, token: String| {
        if !out.iter().any(|c| c.token == token) {
            out.push(TokenCandidate { source, token });
        }
    };
    for var in ENV_VARS {
        if let Ok(value) = std::env::var(var)
            && looks_like_token(value.trim())
        {
            push(format!("{var} environment variable"), value.trim().to_owned());
        }
    }
    for (filter, source) in STORES {
        for token in read_generic_credentials(filter) {
            push(source.to_owned(), token);
        }
    }
    out
}

fn read_generic_credentials(filter: &str) -> Vec<String> {
    let filter: Vec<u16> = filter.encode_utf16().chain(Some(0)).collect();
    let mut count: u32 = 0;
    let mut list: *mut *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: `filter` is NUL-terminated; on success Windows allocates `list` (freed below).
    let ok = unsafe { CredEnumerateW(filter.as_ptr(), 0, &mut count, &mut list) };
    if ok == 0 || list.is_null() {
        return Vec::new();
    }
    let mut tokens = Vec::new();
    for i in 0..count as usize {
        // SAFETY: CredEnumerateW returned `count` valid credential pointers.
        let credential = unsafe { &**list.add(i) };
        if credential.Type != CRED_TYPE_GENERIC || credential.CredentialBlob.is_null() {
            continue;
        }
        // SAFETY: the blob pointer and size come from the same credential record.
        let blob = unsafe {
            std::slice::from_raw_parts(
                credential.CredentialBlob,
                credential.CredentialBlobSize as usize,
            )
        };
        if let Some(token) = blob_to_token(blob) {
            tokens.push(token);
        }
    }
    // SAFETY: `list` was allocated by CredEnumerateW.
    unsafe { CredFree(list as *const c_void) };
    tokens
}

/// Credential blobs are UTF-8 (keytar, go-keyring) or UTF-16 (native Windows tools).
fn blob_to_token(blob: &[u8]) -> Option<String> {
    let utf8 = std::str::from_utf8(blob).ok().map(str::to_owned);
    let utf16 = blob.len().is_multiple_of(2).then(|| {
        let units: Vec<u16> = blob
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        String::from_utf16_lossy(&units)
    });
    [utf8, utf16]
        .into_iter()
        .flatten()
        .map(|text| text.trim().trim_end_matches('\0').to_owned())
        .find(|text| looks_like_token(text))
}

fn looks_like_token(text: &str) -> bool {
    const PREFIXES: [&str; 5] = ["gho_", "ghu_", "ghp_", "ghs_", "github_pat_"];
    text.len() >= 20
        && PREFIXES.iter().any(|prefix| text.starts_with(prefix))
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAKE: &str = "gho_0123456789abcdefghijklmnopqrstuvwxyz";

    #[test]
    fn utf8_and_utf16_blobs_are_read() {
        assert_eq!(blob_to_token(FAKE.as_bytes()).as_deref(), Some(FAKE));
        let utf16: Vec<u8> = FAKE.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(blob_to_token(&utf16).as_deref(), Some(FAKE));
    }

    #[test]
    fn non_tokens_are_rejected() {
        assert!(blob_to_token(b"hunter2").is_none());
        assert!(!looks_like_token("gho_short"));
        assert!(!looks_like_token("gho_0123456789abcdef ghijklmnop"));
    }
}
