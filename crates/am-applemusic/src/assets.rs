//! Build-time assets.
//!
//! `prefetch_template.json` is the preshare FairPlay context captured from a real key
//! exchange. It is content-independent, so it is the correct fallback when the key
//! service is unreachable — but a per-song context is still the preferred source.

/// Preshare template captured from the audio wrapper.
pub const PREFETCH_TEMPLATE_JSON: &str = include_str!("../../../assets/prefetch_template.json");

/// Size of the preshare asset, for the settings screen.
pub fn prefetch_template_bytes() -> usize {
    PREFETCH_TEMPLATE_JSON.len()
}

/// Whether the compiled-in context is structurally usable.
pub fn prefetch_looks_valid() -> bool {
    let fields = am_fairplay::parse_flat_json(PREFETCH_TEMPLATE_JSON);
    let has_ctx = fields.iter().any(|(k, _)| k == "ctx");
    let has_state = fields.iter().any(|(k, _)| k == "state");
    has_ctx && has_state
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preshare_asset_is_embedded() {
        assert!(prefetch_template_bytes() > 10_000);
        assert!(prefetch_looks_valid());
    }
}
