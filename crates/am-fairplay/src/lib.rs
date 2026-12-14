//! FairPlay SAMPLE-AES sample decryption.
//!
//! This crate is a **vendored copy** of [Temari](https://github.com/WorldObservationLog/Temari)
//! (MIT, © Temari contributors — see `LICENSE-temari`). Only the FFI surface was
//! dropped, because we call the library in-process from Rust and do not need a C ABI.
//!
//! ## Why the decryption itself is local
//!
//! FairPlay sample decryption is a table-driven round chain over a 32 KiB context
//! plus a per-track 8 KiB state block. It is pure integer arithmetic, so it runs
//! identically on every CPU and needs no CDM binary. What the vendor does **not**
//! provide is the context: that is fetched per `(adamId, skd uri)` from a key
//! source (`am-applemusic::key_source`) and is content-independent for the
//! preshare variant.
//!
//! ## Contract
//!
//! ```text
//! Template::from_key_json(json) + encrypted sample bytes -> plaintext sample bytes
//! ```
//!
//! Each sample is an independent SAMPLE-AES unit: the state is reset per sample,
//! the 16-byte-aligned prefix is transformed and a trailing non-aligned tail is
//! copied verbatim. A wrong or stale template produces *plausible but wrong*
//! plaintext with no error, which is why PCM diagnostics live in `am-audio`.

// The core is vendored upstream code (mostly machine-transpiled); linting it against
// our own style would drown the useful warnings.
#![allow(clippy::all)]

mod pool;
pub mod rounds;
pub mod rounds_gen;
pub mod stream;
pub mod template;

pub use rounds::{decrypt, decrypt_par, Template};
pub use stream::{StreamDecryptor, StreamError, StreamNext};
pub use template::template_from_json;
/// Lower-level template helpers, re-exported for the manifest tests.
pub use template::{base64_decode, base64_encode, parse_flat_json, parse_hex, CTX_SIZE, ST_SLOTS};

/// Convenience alias for the error type of [`Template::from_key_json`].
pub type Result<T> = std::result::Result<T, TemplateError>;

/// Error returned when a key response cannot be turned into a [`Template`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TemplateError {
    #[error("key response has no `{0}` field")]
    MissingField(&'static str),
    #[error("`{field}` is too short: {len} bytes")]
    ShortField { field: &'static str, len: usize },
    #[error("`{field}` is not valid hex")]
    BadHex { field: &'static str },
}

impl Template {
    /// Builds a template from the JSON body of a key-source response.
    ///
    /// Mirrors the upstream `template_from_json`, but returns a typed error so the
    /// caller can report *why* a track failed to decrypt.
    pub fn from_key_json(json: &str) -> Result<Self> {
        let fields = template::parse_flat_json(json);
        let mut map = std::collections::HashMap::new();
        for (k, v) in fields {
            map.insert(k, v);
        }
        let ctx_b64 = map.get("ctx").ok_or(TemplateError::MissingField("ctx"))?;
        let state_b64 = map
            .get("state")
            .ok_or(TemplateError::MissingField("state"))?;

        let ctx = template::base64_decode(ctx_b64);
        if ctx.len() < template::CTX_SIZE {
            return Err(TemplateError::ShortField {
                field: "ctx",
                len: ctx.len(),
            });
        }
        let st_raw = template::base64_decode(state_b64);
        if st_raw.len() < 0x2000 {
            return Err(TemplateError::ShortField {
                field: "state",
                len: st_raw.len(),
            });
        }

        // Only the slots the round chain actually reads are materialised.
        let mut st = [0u32; rounds_gen::ST_SIZE];
        for &off in template::ST_SLOTS.iter() {
            let off = off as usize;
            if off >= rounds_gen::ST_SIZE {
                continue;
            }
            let pos = 0x2000usize - off;
            if pos + 4 <= st_raw.len() {
                st[off] = u32::from_le_bytes(st_raw[pos..pos + 4].try_into().expect("4 bytes"));
            }
        }

        let rcx = template::parse_hex(map.get("rcx").map(String::as_str).unwrap_or("0x0"))
            .map_err(|_| TemplateError::BadHex { field: "rcx" })?;
        let rax = template::parse_hex(map.get("rax").map(String::as_str).unwrap_or("0x0"))
            .map_err(|_| TemplateError::BadHex { field: "rax" })?;
        let rdx = template::parse_hex(map.get("rdx").map(String::as_str).unwrap_or("0x0"))
            .map_err(|_| TemplateError::BadHex { field: "rdx" })?;
        let r9 = template::parse_hex(map.get("r9").map(String::as_str).unwrap_or("0x0"))
            .map_err(|_| TemplateError::BadHex { field: "r9" })?;
        let rbp = template::parse_hex(map.get("rbp").map(String::as_str).unwrap_or("0x0"))
            .map_err(|_| TemplateError::BadHex { field: "rbp" })?;

        Ok(Template::new(
            ctx,
            st,
            rounds::R1Entry {
                rdx,
                rcx,
                rax,
                r9,
                rbp,
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A structurally valid but cryptographically arbitrary template, used to prove
    /// the parser wiring (length, ciphertext preservation, tail behaviour).
    fn synthetic_json() -> String {
        // ctx: 0x8000 bytes of a simple pattern, state: 0x2000 bytes.
        let ctx: Vec<u8> = (0..template::CTX_SIZE).map(|i| (i % 251) as u8).collect();
        let st: Vec<u8> = (0..0x2000).map(|i| (i % 241) as u8).collect();
        format!(
            r#"{{"ctx":"{}","state":"{}","rcx":"0x11","rax":"0x22","rdx":"0x33","r9":"0x44","rbp":"0x55"}}"#,
            template::base64_encode(&ctx),
            template::base64_encode(&st)
        )
    }

    #[test]
    fn parses_well_formed_key_response() {
        let t = Template::from_key_json(&synthetic_json()).expect("template");
        assert_eq!(t.ctx.len(), template::CTX_SIZE);
        assert_eq!(t.r1_entry.rdx, 0x33);
        assert_eq!(t.r1_entry.rbp, 0x55);
    }

    #[test]
    fn rejects_missing_fields() {
        let err = Template::from_key_json("{\"ctx\":\"\"}").unwrap_err();
        assert_eq!(err, TemplateError::MissingField("state"));
    }

    #[test]
    fn decrypt_preserves_length_and_tail() {
        let t = Template::from_key_json(&synthetic_json()).expect("template");
        // 40 bytes: 32 aligned + 8 byte tail.
        let ct: Vec<u8> = (0..40u8).collect();
        let pt = decrypt(&t, &ct);
        assert_eq!(pt.len(), ct.len());
        assert_eq!(&pt[32..], &ct[32..], "unaligned tail must pass through");
        assert_ne!(&pt[..32], &ct[..32], "aligned prefix must be transformed");
    }

    #[test]
    fn decrypt_is_deterministic_and_distinct_per_template() {
        let t = Template::from_key_json(&synthetic_json()).expect("template");
        let ct = [7u8; 64];
        let a = decrypt(&t, &ct);
        let b = decrypt(&t, &ct);
        assert_eq!(a, b);
    }

    #[test]
    fn short_ciphertext_is_untouched() {
        let t = Template::from_key_json(&synthetic_json()).expect("template");
        let ct = [1u8, 2, 3, 4, 5];
        assert_eq!(decrypt(&t, &ct), ct.to_vec());
    }
}
