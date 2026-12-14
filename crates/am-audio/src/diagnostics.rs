//! Audio path diagnostics.
//!
//! The point of this module is anti-simulation: the UI must be able to say *why* a
//! path is not bit-perfect, and the engine must say the same thing the UI shows.
//! Both derive it from [`PathReport`], so they cannot disagree.

use am_core::{SampleKind, SourceQuality};
use am_output::{DeviceFormat, DeviceInfo, OpenMode, SinkCaps};

/// A concrete reason the path is not sample-exact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limitation {
    /// The OS mixer sits between us and the device.
    SharedMixer,
    /// Output never claimed the device exclusively.
    NotExclusive,
    /// Sample rate differs between source and device, so a resampler is required.
    Resample,
    /// Channel count differs.
    ChannelMap,
    /// Bit depth differs.
    BitDepth,
    /// Volume is applied digitally.
    Volume,
    /// Crossfade / automix processing is active.
    Automix,
    /// The output backend cannot open the device exclusively on this system.
    NoExclusiveBackend,
    /// The device does not declare this format.
    FormatUnsupported,
}

impl Limitation {
    pub const fn label(self) -> &'static str {
        match self {
            Limitation::SharedMixer => "il mixer di sistema è nel percorso",
            Limitation::NotExclusive => "il dispositivo non è in accesso esclusivo",
            Limitation::Resample => "il sample rate viene ricampionato",
            Limitation::ChannelMap => "il numero di canali viene convertito",
            Limitation::BitDepth => "la profondità in bit viene convertita",
            Limitation::Volume => "il volume digitale è applicato ai campioni",
            Limitation::Automix => "l'Automix elabora i campioni",
            Limitation::NoExclusiveBackend => "nessun backend esclusivo per questa piattaforma",
            Limitation::FormatUnsupported => "il dispositivo non accetta il formato della sorgente",
        }
    }
}

/// The measured, end-to-end description of one playback path.
#[derive(Debug, Clone, PartialEq)]
pub struct PathReport {
    pub source: Option<SourceQuality>,
    pub sink_format: Option<DeviceFormat>,
    pub sink: Option<String>,
    pub caps: Option<SinkCaps>,
    pub limitations: Vec<Limitation>,
}

impl PathReport {
    pub fn empty() -> Self {
        Self {
            source: None,
            sink_format: None,
            sink: None,
            caps: None,
            limitations: Vec::new(),
        }
    }

    /// True only when every stage passes samples through untouched.
    pub fn is_bit_perfect(&self) -> bool {
        self.limitations.is_empty() && self.caps.is_some_and(|c| c.bit_perfect())
    }

    /// One-line summary for the status bar.
    pub fn summary(&self) -> String {
        if self.is_bit_perfect() {
            return "bit-perfect".to_string();
        }
        if self.limitations.is_empty() {
            return "percorso non verificato".to_string();
        }
        self.limitations
            .iter()
            .map(|l| l.label())
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// Computes what opening `mode` on `device` would mean for `source`.
///
/// `volume` is the requested digital gain; `automix` marks that the engine will sum
/// two decks. The result lists every reason the path is not sample-exact, so the UI
/// can explain a downgrade instead of silently applying it.
pub fn plan(
    source: &SourceQuality,
    device: &DeviceInfo,
    mode: OpenMode,
    volume: f32,
    automix: bool,
) -> PathReport {
    let mut limitations = Vec::new();

    if mode == OpenMode::Shared {
        limitations.push(Limitation::SharedMixer);
        limitations.push(Limitation::NotExclusive);
    }
    if !device.exclusive_capable && mode == OpenMode::Exclusive {
        limitations.push(Limitation::NoExclusiveBackend);
    }

    let exact = device.formats.iter().any(|f| {
        f.sample_kind == source.sample_kind
            && f.sample_rate == source.sample_rate
            && f.channels == source.channels.count()
    });
    if !exact {
        limitations.push(Limitation::FormatUnsupported);
    } else {
        let declared = device
            .formats
            .iter()
            .find(|f| f.sample_kind == source.sample_kind && f.sample_rate == source.sample_rate);
        if declared.is_some_and(|f| f.channels != source.channels.count()) {
            limitations.push(Limitation::ChannelMap);
        }
    }
    if (volume - 1.0).abs() > f32::EPSILON {
        limitations.push(Limitation::Volume);
    }
    if automix {
        limitations.push(Limitation::Automix);
    }

    let caps = Some(SinkCaps {
        format_matches_source: exact,
        path_untouched: mode == OpenMode::Exclusive,
        exclusive: mode == OpenMode::Exclusive,
        open_mode: mode,
    });
    PathReport {
        source: Some(*source),
        sink_format: None,
        sink: Some(device.name.clone()),
        caps,
        limitations,
    }
}

/// Names a sample kind for logs and config.
pub fn kind_label(kind: SampleKind) -> &'static str {
    kind.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;
    use am_core::ChannelLayout;

    fn device(formats: Vec<DeviceFormat>) -> DeviceInfo {
        DeviceInfo {
            key: "k".into(),
            name: "dev".into(),
            is_default: true,
            formats,
            max_channels: 2,
            exclusive_capable: true,
            open_modes: vec![OpenMode::Shared, OpenMode::Exclusive],
        }
    }

    fn source() -> SourceQuality {
        SourceQuality::new(
            am_core::Codec::Alac,
            SampleKind::S24,
            96_000,
            ChannelLayout::Stereo,
        )
    }

    #[test]
    fn exact_path_is_bit_perfect() {
        let dev = device(vec![DeviceFormat::new(SampleKind::S24, 96_000, 2)]);
        let report = plan(&source(), &dev, OpenMode::Exclusive, 1.0, false);
        assert!(report.is_bit_perfect(), "{:?}", report.limitations);
    }

    #[test]
    fn shared_mode_is_never_bit_perfect() {
        let dev = device(vec![DeviceFormat::new(SampleKind::S24, 96_000, 2)]);
        assert!(!plan(&source(), &dev, OpenMode::Shared, 1.0, false).is_bit_perfect());
    }

    #[test]
    fn rate_mismatch_is_reported() {
        let dev = device(vec![DeviceFormat::new(SampleKind::S24, 48_000, 2)]);
        let report = plan(&source(), &dev, OpenMode::Exclusive, 1.0, false);
        assert!(report.limitations.contains(&Limitation::FormatUnsupported));
    }

    #[test]
    fn volume_and_automix_are_limitations() {
        let dev = device(vec![DeviceFormat::new(SampleKind::S24, 96_000, 2)]);
        let report = plan(&source(), &dev, OpenMode::Exclusive, 0.5, true);
        assert!(report.limitations.contains(&Limitation::Volume));
        assert!(report.limitations.contains(&Limitation::Automix));
        assert!(!report.is_bit_perfect());
    }

    #[test]
    fn empty_report_is_not_bit_perfect() {
        assert!(!PathReport::empty().is_bit_perfect());
    }
}
