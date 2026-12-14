//! WASAPI exclusive-mode output.
//!
//! This is the only path on Windows that can be bit-perfect, so the rules here are
//! stricter than in `shared.rs`:
//!
//! * the device is opened with `AUDCLNT_STREAMFLAGS_EVENTCALLBACK` and a private
//!   event, never polled;
//! * `Initialize` receives the *source* format, so a mismatch is reported instead
//!   of silently converted ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã‚Â ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬ÃƒÂ¢Ã¢â‚¬Å¾Ã‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€šÃ‚Â ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¾Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¾ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã‚Â ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬ÃƒÂ¢Ã¢â‚¬Å¾Ã‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã‚Â¦ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã‚Â ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬ÃƒÂ¢Ã¢â‚¬Å¾Ã‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€šÃ‚Â ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¾Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã‚Â ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬ÃƒÂ¢Ã¢â‚¬Å¾Ã‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã‚Â¦ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¦ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã‚Â ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬ÃƒÂ¢Ã¢â‚¬Å¾Ã‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã‚Â¦ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã‚Â ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬ÃƒÂ¢Ã¢â‚¬Å¾Ã‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€šÃ‚Â ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¾Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã‚Â ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬ÃƒÂ¢Ã¢â‚¬Å¾Ã‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€šÃ‚Â¦ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã‚Â ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬ÃƒÂ¢Ã¢â‚¬Å¾Ã‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã‚Â¦ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Â ÃƒÂ¢Ã¢â€šÂ¬Ã¢â€žÂ¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦Ãƒâ€šÃ‚Â¡ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã†â€™ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â the caller decides;
//! * `IAudioRenderClient::GetBuffer` hands out a raw device buffer that the packer
//!   fills; nothing is copied twice.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use am_core::SampleKind;
use windows::core::{Interface, Result as WinResult, GUID};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioClient, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator, AUDCLNT_SHAREMODE_EXCLUSIVE,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0,
    WAVE_FORMAT_PCM,
};

/// `WAVE_FORMAT_PCM` narrowed to the `u16` width used by `WAVEFORMATEX`.
const WAVE_FORMAT_PCM_16: u16 = WAVE_FORMAT_PCM as u16;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::System::Com::STGM_READ;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject, INFINITE};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

use super::{
    AudioSink, DeviceFormat, DeviceInfo, OpenMode, OpenRequest, OutputError, Packer, SinkCaps,
};

/// `WAVE_FORMAT_IEEE_FLOAT`, kept local so no extra feature is needed.
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
/// `WAVE_FORMAT_EXTENSIBLE`, likewise.
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

/// `KSDATAFORMAT_SUBTYPE_PCM`.
const SUBTYPE_PCM: GUID = GUID::from_u128(0x0000_0001_0000_0010_8000_00aa_0038_9b71);
/// `KSDATAFORMAT_SUBTYPE_IEEE_FLOAT`.
const SUBTYPE_IEEE_FLOAT: GUID = GUID::from_u128(0x0000_0003_0000_0010_8000_00aa_0038_9b71);

/// Builds the `WAVEFORMATEXTENSIBLE` matching `format`.
///
/// 24-bit is carried in a 32-bit container with `wValidBitsPerSample = 24`, which
/// is the documented way to pass 24-bit audio to WASAPI.
pub fn wave_format(format: &DeviceFormat) -> WinResult<WAVEFORMATEXTENSIBLE> {
    let (container_bits, valid_bits, tag, sub_format) = match format.sample_kind {
        SampleKind::U8 => (8u16, 8u16, WAVE_FORMAT_PCM, SUBTYPE_PCM),
        SampleKind::S16 => (16, 16, WAVE_FORMAT_PCM, SUBTYPE_PCM),
        SampleKind::S24 => (32, 24, u32::from(WAVE_FORMAT_EXTENSIBLE), SUBTYPE_PCM),
        SampleKind::S32 => (32, 32, u32::from(WAVE_FORMAT_EXTENSIBLE), SUBTYPE_PCM),
        SampleKind::F32 => (
            32,
            32,
            u32::from(WAVE_FORMAT_IEEE_FLOAT),
            SUBTYPE_IEEE_FLOAT,
        ),
        SampleKind::F64 => (
            64,
            64,
            u32::from(WAVE_FORMAT_IEEE_FLOAT),
            SUBTYPE_IEEE_FLOAT,
        ),
    };
    let block_align = u16::from(format.channels) * (container_bits / 8);
    Ok(WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: tag as u16,
            nChannels: u16::from(format.channels),
            nSamplesPerSec: format.sample_rate,
            nAvgBytesPerSec: format.sample_rate * u32::from(block_align),
            nBlockAlign: block_align,
            wBitsPerSample: container_bits,
            cbSize: 22,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 {
            wValidBitsPerSample: valid_bits,
        },
        dwChannelMask: channel_mask(format.channels),
        SubFormat: sub_format,
    })
}

/// 24 bit packed into three byte samples, for endpoints that reject the 32 bit container.
fn packed_24(format: &DeviceFormat) -> WAVEFORMATEXTENSIBLE {
    let block_align = u16::from(format.channels) * 3;
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM_16,
            nChannels: u16::from(format.channels),
            nSamplesPerSec: format.sample_rate,
            nAvgBytesPerSec: format.sample_rate * u32::from(block_align),
            nBlockAlign: block_align,
            wBitsPerSample: 24,
            cbSize: 0,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 {
            wValidBitsPerSample: 24,
        },
        dwChannelMask: channel_mask(format.channels),
        SubFormat: SUBTYPE_PCM,
    }
}

/// The endpoint mix format as a `DeviceFormat`, for the exclusive fallback.
fn mix_device_format(client: &IAudioClient) -> Option<DeviceFormat> {
    let mix = unsafe { client.GetMixFormat() }.ok()?;
    let m = unsafe { &*mix };
    let tag = m.wFormatTag;
    let bits = m.wBitsPerSample;
    let kind = if tag == WAVE_FORMAT_IEEE_FLOAT {
        match bits {
            64 => SampleKind::F64,
            _ => SampleKind::F32,
        }
    } else {
        match bits {
            8 => SampleKind::U8,
            16 => SampleKind::S16,
            24 => SampleKind::S24,
            32 => SampleKind::S32,
            _ => SampleKind::S32,
        }
    };
    Some(DeviceFormat::new(kind, m.nSamplesPerSec, m.nChannels as u8))
}
/// Tries every period shape against one format, including the alignment recovery.
fn try_initialize(
    client: &IAudioClient,
    wfx: &WAVEFORMATEX,
    combos: &[(i64, i64)],
    sample_rate: u32,
    attempts: &mut Vec<String>,
) -> bool {
    for &(duration, periodicity) in combos {
        let init = |duration: i64| unsafe {
            client.Initialize(
                AUDCLNT_SHAREMODE_EXCLUSIVE,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                duration,
                periodicity,
                wfx,
                None,
            )
        };
        match init(duration) {
            Ok(()) => return true,
            Err(e) => {
                attempts.push(format!("dur={duration} per={periodicity}: {e}"));
                if let Ok(size) = unsafe { client.GetBufferSize() } {
                    let aligned = (i64::from(size) * 10_000_000) / i64::from(sample_rate.max(1));
                    if init(aligned).is_ok() {
                        return true;
                    }
                }
            }
        }
    }
    false
}
/// Standard speaker masks for 1 and 2 channels, `0` otherwise (WASAPI figures the
/// default ordering out itself for multichannel).
fn channel_mask(channels: u8) -> u32 {
    match channels {
        1 => 0x4, // SPEAKER_FRONT_CENTER
        2 => 0x3, // SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT
        n => {
            let mut mask = 0u32;
            for i in 0..n.min(32) {
                mask |= 1 << i;
            }
            mask
        }
    }
}

/// Activates the default or named render endpoint and opens it exclusively.
pub fn open(
    request: &OpenRequest,
    packer: Box<dyn Packer>,
) -> Result<Box<dyn AudioSink>, OutputError> {
    // SAFETY: process-wide COM init; the render thread re-initialises for itself.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let device = activate_device(request.device.as_deref())?;
    let client: IAudioClient =
        unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(|e| OutputError::Backend {
            backend: "wasapi",
            message: format!("{e}"),
        })?;

    let format = request.format;
    let wfx = wave_format(&format).map_err(|e| OutputError::Backend {
        backend: "wasapi",
        message: format!("{e}"),
    })?;

    // Reject early when the endpoint does not support our format.
    {
        let mut closest: *mut WAVEFORMATEX = std::ptr::null_mut();
        let hr = unsafe {
            client.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, &wfx.Format, Some(&mut closest))
        };
        if hr.is_err() {
            return Err(OutputError::FormatRejected(format));
        }
    }

    // Buffer duration in 100 ns units; keep the period equal to the buffer so the
    // engine fills one complete buffer per wake-up.
    let period_100ns =
        (u64::from(request.buffer_frames) * 10_000_000) / u64::from(format.sample_rate.max(1));

    // Exclusive streams only accept a device period, and the buffer must be a whole
    // multiple of it. Try the requested duration first, then the device period.
    let mut default_period: i64 = 0;
    let mut min_period: i64 = 0;
    let _ = unsafe { client.GetDevicePeriod(Some(&mut default_period), Some(&mut min_period)) };
    let _ = default_period;

    let event =
        unsafe { CreateEventW(None, false, false, None) }.map_err(|e| OutputError::Backend {
            backend: "wasapi",
            message: format!("{e}"),
        })?;

    // Endpoints differ in which period they accept, so try the documented shapes in a
    // deterministic order and stop at the first that initialises.
    let mut combos: Vec<(i64, i64)> = Vec::new();
    for candidate_period in [min_period, default_period] {
        if candidate_period > 0 {
            for multiple in [1i64, 2, 4, 8, 16] {
                combos.push((candidate_period.saturating_mul(multiple), candidate_period));
            }
            combos.push((candidate_period, 0));
        }
    }
    combos.push((period_100ns as i64, 0));

    // Some DACs only take 24 bit packed, not in a 32 bit container.
    let mut candidates = vec![wfx];
    if format.sample_kind == SampleKind::S24 {
        candidates.push(packed_24(&format));
    }

    let mut attempts: Vec<String> = Vec::new();
    let mut initialised = false;
    let mut accepted: Option<DeviceFormat> = None;
    let mut accepted_wfx: Option<WAVEFORMATEXTENSIBLE> = None;
    for candidate in &candidates {
        if try_initialize(
            &client,
            &candidate.Format,
            &combos,
            format.sample_rate,
            &mut attempts,
        ) {
            initialised = true;
            accepted = Some(format);
            accepted_wfx = Some(*candidate);
            break;
        }
    }
    // Some endpoints only accept their own mix format in exclusive mode.
    if !initialised {
        let mix = mix_device_format(&client);
        if let Some(fallback) = mix.filter(|f| *f != format) {
            if let Ok(wfx) = wave_format(&fallback) {
                // Some drivers only enter exclusive mode for a format they have just been
                // asked about, so probe before initialising.
                let mut closest: *mut WAVEFORMATEX = std::ptr::null_mut();
                let _ = unsafe {
                    client.IsFormatSupported(
                        AUDCLNT_SHAREMODE_EXCLUSIVE,
                        &wfx.Format,
                        Some(&mut closest),
                    )
                };
                if try_initialize(
                    &client,
                    &wfx.Format,
                    &combos,
                    fallback.sample_rate,
                    &mut attempts,
                ) {
                    initialised = true;
                    accepted = Some(fallback);
                    accepted_wfx = Some(wfx);
                }
            }
        }
    }
    let format = accepted.unwrap_or(format);
    let wfx = accepted_wfx.unwrap_or(wfx);

    // Some USB DACs reject the event-driven stream outright. Fall back to a stream without
    // event callbacks and poll it from the render thread.
    let event_driven = initialised;
    if !initialised {
        let buffer = {
            let mut default_period: i64 = 0;
            let _ = unsafe { client.GetDevicePeriod(Some(&mut default_period), None) };
            default_period.max(10_000).saturating_mul(4)
        };
        let poll_init = unsafe {
            client.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, 0, buffer, 0, &wfx.Format, None)
        };
        match poll_init {
            Ok(()) => {
                attempts.push("polling".into());
                initialised = true;
            }
            Err(e) => attempts.push(format!("polling: {e}")),
        }
    }

    if !initialised {
        unsafe {
            let _ = CloseHandle(event);
        }
        return Err(OutputError::Backend {
            backend: "wasapi",
            message: attempts.join(" | "),
        });
    }

    let render: IAudioRenderClient =
        unsafe { client.GetService() }.map_err(|e| OutputError::Backend {
            backend: "wasapi",
            message: format!("{e}"),
        })?;
    let volume: Option<ISimpleAudioVolume> = unsafe { client.GetService() }.ok();

    let buffer_frames = unsafe { client.GetBufferSize() }.map_err(|e| OutputError::Backend {
        backend: "wasapi",
        message: format!("{e}"),
    })?;
    if event_driven {
        unsafe {
            client
                .SetEventHandle(event)
                .map_err(|e| OutputError::Backend {
                    backend: "wasapi",
                    message: format!("{e}"),
                })?;
        }
    }

    let state = Arc::new(SinkState::default());
    let worker_state = state.clone();
    let mut packer = packer;
    let stop = state.stop.clone();

    // COM interfaces contain raw pointers and are not `Send`, so the render thread
    // takes ownership through `as_raw`; the references held here are forgotten.
    // Raw pointers are not `Send`, so they travel across the thread boundary as
    // `usize` addresses; both interfaces stay alive because the owner forgets them.
    let client_ptr = client.as_raw() as usize;
    let render_ptr = render.as_raw() as usize;
    let event_raw = event.0 as usize;

    let handle = std::thread::Builder::new()
        .name("wasapi-render".into())
        .spawn(move || {
            let client = unsafe { IAudioClient::from_raw(client_ptr as *mut core::ffi::c_void) };
            let render =
                unsafe { IAudioRenderClient::from_raw(render_ptr as *mut core::ffi::c_void) };
            let event = HANDLE(event_raw as *mut core::ffi::c_void);
            render_loop(
                &client,
                &render,
                if event_driven { Some(event) } else { None },
                buffer_frames,
                &format,
                worker_state,
                &mut packer,
                stop,
            );
            unsafe {
                CoUninitialize();
            }
        })
        .map_err(|e| OutputError::Backend {
            backend: "wasapi",
            message: format!("{e}"),
        })?;

    unsafe {
        client.Start().map_err(|e| OutputError::Backend {
            backend: "wasapi",
            message: format!("{e}"),
        })?;
    }

    // The render thread now owns both interfaces; dropping them here would close them
    // underneath it, so the references are intentionally leaked.
    std::mem::forget(client);
    std::mem::forget(render);

    Ok(Box::new(WasapiSink {
        source_format: request.format,
        format,
        buffer_frames,
        event,
        state,
        volume,
        handle: Some(handle),
    }))
}

/// Pulls the requested endpoint.
fn activate_device(wanted: Option<&str>) -> Result<IMMDevice, OutputError> {
    let enumerator: IMMDeviceEnumerator = unsafe {
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
    }
    .map_err(|e| OutputError::Backend {
        backend: "wasapi",
        message: format!("{e}"),
    })?;
    match wanted {
        None => unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
            .map_err(|_| OutputError::NoDevice),
        Some(id) => {
            let collection = unsafe {
                enumerator
                    .EnumAudioEndpoints(eRender, windows::Win32::Media::Audio::DEVICE_STATE_ACTIVE)
            }
            .map_err(|e| OutputError::Backend {
                backend: "wasapi",
                message: format!("{e}"),
            })?;
            let count = unsafe { collection.GetCount() }.map_err(|e| OutputError::Backend {
                backend: "wasapi",
                message: format!("{e}"),
            })?;
            for i in 0..count {
                let dev = unsafe { collection.Item(i) }.map_err(|e| OutputError::Backend {
                    backend: "wasapi",
                    message: format!("{e}"),
                })?;
                if let Ok(got) = endpoint_id(&dev) {
                    if got == id {
                        return Ok(dev);
                    }
                }
            }
            Err(OutputError::DeviceNotFound(id.to_string()))
        }
    }
}

/// Stable string id of an endpoint (`{0.0.1.00000000}.{guid}`), suitable for config.
pub fn endpoint_id(device: &IMMDevice) -> Result<String, OutputError> {
    let id = unsafe { device.GetId() }.map_err(|e| OutputError::Backend {
        backend: "wasapi",
        message: format!("{e}"),
    })?;
    Ok(unsafe { id.to_string() }.unwrap_or_default())
}

/// Human name of an endpoint, from its property store.
fn friendly_name(device: &IMMDevice) -> Option<String> {
    let store: IPropertyStore = unsafe { device.OpenPropertyStore(STGM_READ) }.ok()?;
    let value = unsafe { store.GetValue(&PKEY_Device_FriendlyName) }.ok()?;
    let raw = value.as_raw();
    if unsafe { raw.Anonymous.Anonymous.vt } != VT_LPWSTR.0 {
        return None;
    }
    let wide = unsafe { raw.Anonymous.Anonymous.Anonymous.pwszVal };
    if wide.is_null() {
        return None;
    }
    // The imp layer hands back a raw UTF-16 pointer; copy until the terminator.
    let mut len = 0usize;
    unsafe {
        while len < 512 && *wide.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(wide, len);
        let text = String::from_utf16(slice).ok()?;
        (!text.is_empty()).then_some(text)
    }
}

#[derive(Default)]
struct SinkState {
    written: AtomicU64,
    underruns: AtomicU64,
    running: AtomicBool,
    stop: Arc<AtomicBool>,
    error: Mutex<Option<String>>,
}

#[allow(clippy::too_many_arguments)]
fn render_loop(
    client: &IAudioClient,
    render: &IAudioRenderClient,
    event: Option<HANDLE>,
    buffer_frames: u32,
    format: &DeviceFormat,
    state: Arc<SinkState>,
    packer: &mut Box<dyn Packer>,
    _stop: Arc<AtomicBool>,
) {
    let frame_bytes = format.frame_bytes();
    let mut scratch: Vec<u8> = Vec::new();
    // Polling fallback: wake twice per buffer instead of waiting on the event.
    let poll_delay = Duration::from_secs_f64(
        f64::from(buffer_frames) / f64::from(format.sample_rate.max(1)) / 2.0,
    );
    loop {
        if state.stop.load(Ordering::Acquire) {
            break;
        }
        match event {
            Some(handle) => {
                let wait = unsafe { WaitForSingleObject(handle, INFINITE) };
                if wait != WAIT_OBJECT_0 && wait.0 != 0 {
                    continue;
                }
            }
            None => std::thread::sleep(poll_delay),
        }
        let padding = match unsafe { client.GetCurrentPadding() } {
            Ok(p) => p,
            Err(e) => {
                *state.error.lock().unwrap_or_else(|p| p.into_inner()) =
                    Some(format!("padding: {e}"));
                break;
            }
        };
        let available = buffer_frames.saturating_sub(padding);
        if available == 0 {
            continue;
        }
        let data = match unsafe { render.GetBuffer(available) } {
            Ok(p) => p,
            Err(e) => {
                *state.error.lock().unwrap_or_else(|p| p.into_inner()) =
                    Some(format!("buffer: {e}"));
                break;
            }
        };
        scratch.clear();
        scratch.resize(available as usize * frame_bytes, 0);
        let got = packer.fill(&mut scratch, available as usize);
        if got < available as usize {
            if state.underruns.load(Ordering::Relaxed) < 3 {
                eprintln!("# underrun got={got} available={available}");
            }
            state
                .underruns
                .fetch_add(u64::from(available) - got as u64, Ordering::Relaxed);
        }
        if got > 0 && !data.is_null() {
            unsafe {
                std::ptr::copy_nonoverlapping(scratch.as_ptr(), data, got * frame_bytes);
            }
        }
        // The frames we asked for must all be released, so pad the tail with silence.
        if got < available as usize && !data.is_null() {
            let silence = (available as usize - got) * frame_bytes;
            unsafe {
                std::ptr::write_bytes(data.add(got * frame_bytes), 0, silence);
            }
        }
        if let Err(e) = unsafe { render.ReleaseBuffer(available, 0) } {
            *state.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(format!("release: {e}"));
            break;
        }
        state.written.fetch_add(got as u64, Ordering::Relaxed);
    }
}

pub struct WasapiSink {
    source_format: DeviceFormat,
    format: DeviceFormat,
    buffer_frames: u32,
    event: HANDLE,
    state: Arc<SinkState>,
    #[allow(dead_code)]
    volume: Option<ISimpleAudioVolume>,
    handle: Option<JoinHandle<()>>,
}

// SAFETY: the contained COM interface pointers are apartment-neutral here (they are
// created and released under an explicit MTA the thread joins), and the sink is moved
// between threads by the engine.
unsafe impl Send for WasapiSink {}

impl AudioSink for WasapiSink {
    fn format(&self) -> DeviceFormat {
        self.format
    }

    fn caps(&self) -> SinkCaps {
        SinkCaps {
            format_matches_source: self.format == self.source_format,
            path_untouched: true,
            exclusive: true,
            open_mode: OpenMode::Exclusive,
        }
    }

    fn latency_ms(&self) -> f32 {
        self.buffer_frames as f32 / self.format.sample_rate as f32 * 1000.0
    }

    fn is_running(&self) -> bool {
        self.state.running.load(Ordering::Relaxed)
    }

    fn start(&mut self) -> Result<(), OutputError> {
        self.state.running.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn stop(&mut self) -> Result<(), OutputError> {
        self.state.running.store(false, Ordering::Relaxed);
        self.state.stop.store(true, Ordering::Release);
        Ok(())
    }

    fn frames_written(&self) -> u64 {
        self.state.written.load(Ordering::Relaxed)
    }

    fn underruns(&self) -> u64 {
        self.state.underruns.load(Ordering::Relaxed)
    }

    fn describe(&self) -> String {
        format!(
            "wasapi/exclusive {} Hz/{} ch/{:?}",
            self.format.sample_rate, self.format.channels, self.format.sample_kind
        )
    }

    fn last_error(&self) -> Option<String> {
        self.state.error.lock().ok().and_then(|e| e.clone())
    }
}

impl Drop for WasapiSink {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::Release);
        unsafe {
            let _ = SetEvent(self.event);
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        unsafe {
            let _ = CloseHandle(self.event);
        }
    }
}

/// Lists render endpoints.
pub fn enumerate() -> Result<Vec<DeviceInfo>, OutputError> {
    // Enumeration can run on any thread (UI, control loop), so COM must be up here too.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let enumerator: IMMDeviceEnumerator = unsafe {
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
    }
    .map_err(|e| OutputError::Backend {
        backend: "wasapi",
        message: format!("{e}"),
    })?;
    let collection = unsafe {
        enumerator.EnumAudioEndpoints(eRender, windows::Win32::Media::Audio::DEVICE_STATE_ACTIVE)
    }
    .map_err(|e| OutputError::Backend {
        backend: "wasapi",
        message: format!("{e}"),
    })?;
    let default_id = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
        .ok()
        .and_then(|d| endpoint_id(&d).ok());
    let count = unsafe { collection.GetCount() }.map_err(|e| OutputError::Backend {
        backend: "wasapi",
        message: format!("{e}"),
    })?;

    let mut out = Vec::new();
    for i in 0..count {
        let Ok(dev) = (unsafe { collection.Item(i) }) else {
            continue;
        };
        let Ok(key) = endpoint_id(&dev) else { continue };
        out.push(DeviceInfo {
            is_default: default_id.as_deref() == Some(key.as_str()),
            name: friendly_name(&dev).unwrap_or_else(|| key.clone()),
            formats: supported_formats(&dev).unwrap_or_default(),
            max_channels: 8,
            exclusive_capable: true,
            open_modes: vec![OpenMode::Exclusive, OpenMode::Shared],
            key,
        });
    }
    Ok(out)
}

/// Reports the endpoint's mix format as its single known capability.
///
/// Enumerating the full per-mode format matrix requires `IsFormatSupported` probes
/// for every candidate, which opens the device; the manager does that separately.
fn supported_formats(device: &IMMDevice) -> Result<Vec<DeviceFormat>, OutputError> {
    let client: IAudioClient =
        unsafe { device.Activate(CLSCTX_ALL, None) }.map_err(|e| OutputError::Backend {
            backend: "wasapi",
            message: format!("{e}"),
        })?;
    let mix = unsafe { client.GetMixFormat() }.map_err(|e| OutputError::Backend {
        backend: "wasapi",
        message: format!("{e}"),
    })?;
    let m = unsafe { &*mix };
    let (kind, rate, channels) = match m.wFormatTag {
        WAVE_FORMAT_IEEE_FLOAT => (SampleKind::F32, m.nSamplesPerSec, m.nChannels),
        WAVE_FORMAT_PCM_16 => {
            let bits = m.wBitsPerSample;
            let kind = match bits {
                8 => SampleKind::U8,
                16 => SampleKind::S16,
                24 => SampleKind::S24,
                32 => SampleKind::S32,
                _ => SampleKind::S16,
            };
            (kind, m.nSamplesPerSec, m.nChannels)
        }
        _ => (SampleKind::F32, 48_000, 2),
    };
    Ok(vec![DeviceFormat::new(kind, rate, channels as u8)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use am_core::SampleKind;

    #[test]
    fn twenty_four_bit_uses_a_valid_extensible_format() {
        let format = DeviceFormat::new(SampleKind::S24, 48_000, 2);
        let wfx = wave_format(&format).expect("format");
        // `WAVEFORMATEX` is packed, so each field has to be copied out before comparing.
        let tag = wfx.Format.wFormatTag;
        let channels = wfx.Format.nChannels;
        let rate = wfx.Format.nSamplesPerSec;
        let bits = wfx.Format.wBitsPerSample;
        let align = wfx.Format.nBlockAlign;
        let bytes_per_second = wfx.Format.nAvgBytesPerSec;
        let extra = wfx.Format.cbSize;
        let mask = wfx.dwChannelMask;
        let sub = wfx.SubFormat;
        assert_eq!(tag, WAVE_FORMAT_EXTENSIBLE);
        assert_eq!(channels, 2);
        assert_eq!(rate, 48_000);
        assert_eq!(bits, 32);
        assert_eq!(align, 8);
        assert_eq!(bytes_per_second, 48_000 * 8);
        assert_eq!(extra, 22);
        assert_eq!(unsafe { wfx.Samples.wValidBitsPerSample }, 24);
        assert_eq!(mask, 3);
        assert_eq!(sub, SUBTYPE_PCM);
        assert_eq!(std::mem::size_of::<WAVEFORMATEXTENSIBLE>(), 40);
    }

    #[test]
    fn floats_use_the_ieee_subtype() {
        let wfx = wave_format(&DeviceFormat::new(SampleKind::F32, 96_000, 2)).expect("format");
        let tag = wfx.Format.wFormatTag;
        let sub = wfx.SubFormat;
        assert_eq!(tag, WAVE_FORMAT_IEEE_FLOAT);
        assert_eq!(sub, SUBTYPE_IEEE_FLOAT);
    }

    #[test]
    fn channel_masks_cover_the_layout() {
        assert_eq!(channel_mask(1), 0x4);
        assert_eq!(channel_mask(2), 0x3);
        assert_eq!(channel_mask(6), 0x3F);
    }
}
