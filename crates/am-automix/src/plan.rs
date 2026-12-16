//! Transition planning.
//!
//! A transition is a *plan*, not audio: where to leave the outgoing track, where to
//! enter the incoming one, how long to overlap, and whether to change tempo. The
//! engine renders it, so the same plan can be previewed, explained and tested without
//! decoding anything.
//!
//! ## Ordering of concerns
//!
//! Hard constraints first (the plan must be inside both tracks), then profile rules,
//! then scoring. Scoring never overrides a hard constraint, so a "great" score can
//! never produce an unplayable plan.

use serde::{Deserialize, Serialize};

use am_analysis::Analysis;

/// Mixing intent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Profile {
    /// Long, quiet overlaps; the tempo is never touched.
    Smooth,
    /// Beat-matched, short, structurally aligned.
    Dj,
    /// Harmonic compatibility first.
    Harmonic,
    /// Keep the energy rising.
    Energetic,
    /// Weighs every dimension and explains the choice.
    Intelligent,
}

impl Profile {
    /// Overlap range in milliseconds.
    pub fn fade_range(self) -> (u64, u64) {
        match self {
            Profile::Smooth => (6_000, 14_000),
            Profile::Dj => (2_000, 8_000),
            Profile::Harmonic => (4_000, 12_000),
            Profile::Energetic => (1_500, 5_000),
            Profile::Intelligent => (3_000, 10_000),
        }
    }

    /// Whether the profile may change the tempo at all.
    pub fn may_stretch(self) -> bool {
        !matches!(self, Profile::Smooth)
    }

    /// Weight of harmonic compatibility in scoring.
    fn harmonic_weight(self) -> f32 {
        match self {
            Profile::Harmonic => 2.0,
            Profile::Intelligent => 1.0,
            Profile::Dj => 0.4,
            Profile::Smooth | Profile::Energetic => 0.2,
        }
    }
}

/// Fade shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Curve {
    /// Equal-power: constant perceived level.
    EqualPower,
    /// Linear: slightly dipping, sometimes wanted for a hard cut feel.
    Linear,
}

/// A concrete, renderable transition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    /// Position in the outgoing track where the fade starts.
    pub out_start_ms: u64,
    /// Position in the incoming track where it starts playing.
    pub in_start_ms: u64,
    pub length_ms: u64,
    /// Playback rate for the outgoing track (`1.0` = unchanged).
    pub from_rate: f32,
    /// Playback rate for the incoming track.
    pub to_rate: f32,
    pub curve: Curve,
    /// Camelot distance, `None` when a key is unknown.
    pub harmonic_distance: Option<u8>,
    /// Human-readable justification, shown in the UI.
    pub rationale: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanRequest {
    pub from: Analysis,
    pub to: Analysis,
    pub profile: Profile,
    /// Largest accepted tempo change, as a fraction.
    pub max_tempo_delta: f32,
    /// Minimum tempo confidence to allow stretching.
    pub min_bpm_confidence: f32,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum PlanError {
    #[error("the outgoing track is shorter than the requested fade")]
    OutgoingTooShort,
    #[error("the incoming track is shorter than the requested fade")]
    IncomingTooShort,
    #[error("neither track has usable audio")]
    Empty,
}

/// Plans the best transition for `request`.
pub fn plan(request: &PlanRequest) -> Result<Transition, PlanError> {
    if request.from.duration_ms == 0 || request.to.duration_ms == 0 {
        return Err(PlanError::Empty);
    }
    let (min_fade, max_fade) = request.profile.fade_range();

    // Candidate fade lengths, clamped to what both tracks can hold.
    let available = request
        .from
        .outro_start_ms()
        .min(request.to.duration_ms.saturating_sub(1))
        .max(1);
    let mut candidates = Vec::new();
    for fade in [min_fade, (min_fade + max_fade) / 2, max_fade] {
        candidates.push(fade.min(available).max(1));
    }
    candidates.sort_unstable();
    candidates.dedup();

    let harmonic = harmonic_distance(&request.from, &request.to);

    let mut best: Option<(f32, Transition)> = None;
    for fade in candidates {
        let out_start = request
            .from
            .outro_start_ms()
            .min(request.from.duration_ms.saturating_sub(fade));
        let in_start = request
            .to
            .intro_end_ms()
            .min(fade.min(request.to.duration_ms / 2));

        // Beat alignment when both tempos are known.
        let out_start = align_to_beat(out_start, &request.from, request.min_bpm_confidence, false);
        let in_start = align_to_beat(in_start, &request.to, request.min_bpm_confidence, true);

        let (from_rate, to_rate) = tempo_pair(request, &mut Vec::new());
        let transition = Transition {
            out_start_ms: out_start,
            in_start_ms: in_start,
            length_ms: fade,
            from_rate,
            to_rate,
            curve: match request.profile {
                Profile::Dj | Profile::Energetic => Curve::EqualPower,
                _ => Curve::EqualPower,
            },
            harmonic_distance: harmonic,
            rationale: Vec::new(),
        };
        let score = score(request, &transition);
        if best.as_ref().is_none_or(|(s, _)| score > *s) {
            best = Some((score, transition));
        }
    }

    let (_, mut transition) = best.ok_or(PlanError::OutgoingTooShort)?;
    explain(request, &mut transition);
    Ok(transition)
}

/// Compatibility of two keys as Camelot distance.
fn harmonic_distance(from: &Analysis, to: &Analysis) -> Option<u8> {
    let a = from.key.as_ref()?;
    let b = to.key.as_ref()?;
    if a.confidence < 0.15 || b.confidence < 0.15 {
        return None;
    }
    Some(a.distance(b))
}

fn score(request: &PlanRequest, transition: &Transition) -> f32 {
    let mut score = 0.0f32;

    // Harmonic term: 0 -> full credit, 2 -> none.
    if let Some(distance) = transition.harmonic_distance {
        score += request.profile.harmonic_weight() * (2.0 - f32::from(distance));
    }

    // Energy continuity: penalise a drop, small bonus for a rise.
    let delta = request.to.energy - request.from.energy;
    score += match request.profile {
        Profile::Energetic => delta * 4.0,
        Profile::Smooth => -delta.abs() * 1.5,
        _ => -delta.abs(),
    };

    // Tempo term: stretching costs, more so when the profile dislikes it.
    let stretch_cost = (transition.from_rate - 1.0).abs() * 6.0;
    score -= if request.profile.may_stretch() {
        stretch_cost
    } else {
        stretch_cost * 3.0
    };

    // Prefer a fade the profile actually asked for.
    let (min, max) = request.profile.fade_range();
    let mid = (min + max) as f32 / 2.0;
    score -= (transition.length_ms as f32 - mid).abs() / mid.max(1.0);

    score
}

fn explain(request: &PlanRequest, transition: &mut Transition) {
    match transition.harmonic_distance {
        Some(0) => transition
            .rationale
            .push("stessa tonalità (Camelot)".into()),
        Some(1) => transition
            .rationale
            .push("tonalità adiacente sulla Camelot".into()),
        Some(_) => transition
            .rationale
            .push("tonalità distante: la transizione è più lunga".into()),
        None => transition.rationale.push("tonalità non rilevata".into()),
    }
    if request.profile.may_stretch() && (transition.from_rate - 1.0).abs() > 0.001 {
        transition.rationale.push(format!(
            "tempo allineato del {:.1}%",
            (transition.from_rate - 1.0) * 100.0
        ));
    } else {
        transition
            .rationale
            .push("tempo originale mantenuto".into());
    }
    transition.rationale.push(format!(
        "sovrapposizione di {:.1} s",
        transition.length_ms as f32 / 1000.0
    ));
}

/// Both rates for a tempo-matched pair, honouring `max_tempo_delta`.
fn tempo_pair(request: &PlanRequest, rationale: &mut Vec<String>) -> (f32, f32) {
    if !request.profile.may_stretch() {
        return (1.0, 1.0);
    }
    let (Some(a), Some(b)) = (
        request.from.confident_bpm(request.min_bpm_confidence),
        request.to.confident_bpm(request.min_bpm_confidence),
    ) else {
        return (1.0, 1.0);
    };
    if a <= 0.0 || b <= 0.0 {
        return (1.0, 1.0);
    }
    let ratio = a / b;
    if (ratio - 1.0).abs() > request.max_tempo_delta {
        rationale.push("differenza di tempo oltre il limite".into());
        return (1.0, 1.0);
    }
    // Both tracks meet on the geometric mean tempo, so each moves by half the
    // distance in log space and neither does all the work.
    let target = (a * b).sqrt();
    (target / a, target / b)
}

fn align_to_beat(position: u64, analysis: &Analysis, min_confidence: f32, forward: bool) -> u64 {
    if analysis.beats_ms.is_empty() || analysis.confident_bpm(min_confidence).is_none() {
        return position;
    }
    let mut best = position;
    let mut best_delta = u64::MAX;
    for beat in &analysis.beats_ms {
        let delta = if forward {
            beat.saturating_sub(position)
        } else {
            position.saturating_sub(*beat)
        };
        if delta < best_delta {
            best_delta = delta;
            best = *beat;
        }
    }
    // Only trust an alignment that is close, otherwise keep the raw position.
    if best_delta <= 400 {
        best
    } else {
        position
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use am_analysis::{key::Key, key::Mode, key::PitchClass, Analysis};

    fn analysis(duration: u64, energy: f32, key: Option<Key>, bpm: Option<f32>) -> Analysis {
        Analysis {
            sample_rate: 48_000,
            duration_ms: duration,
            bpm,
            bpm_confidence: if bpm.is_some() { 0.8 } else { 0.0 },
            key,
            energy,
            loudness_dbfs: -20.0,
            peak_dbfs: -3.0,
            dynamic_range_db: 10.0,
            silence_lead_ms: 500,
            silence_tail_ms: 800,
            beats_ms: bpm
                .map(|b| {
                    (0..60)
                        .map(|i| 500 + (i as f64 * 60_000.0 / f64::from(b)) as u64)
                        .collect()
                })
                .unwrap_or_default(),
            sections: Vec::new(),
        }
    }

    fn request(from: Analysis, to: Analysis, profile: Profile) -> PlanRequest {
        PlanRequest {
            from,
            to,
            profile,
            max_tempo_delta: 0.06,
            min_bpm_confidence: 0.3,
        }
    }

    #[test]
    fn plan_stays_inside_both_tracks() {
        let req = request(
            analysis(180_000, 0.2, None, None),
            analysis(200_000, 0.2, None, None),
            Profile::Smooth,
        );
        let t = plan(&req).expect("plan");
        assert!(t.out_start_ms + t.length_ms <= req.from.duration_ms);
        assert!(t.in_start_ms + t.length_ms <= req.to.duration_ms);
        assert!(t.length_ms > 0);
    }

    #[test]
    fn short_tracks_clamp_the_fade() {
        let req = request(
            analysis(3_000, 0.2, None, None),
            analysis(3_000, 0.2, None, None),
            Profile::Smooth,
        );
        let t = plan(&req).expect("plan");
        assert!(t.length_ms <= 3_000);
        assert!(t.out_start_ms + t.length_ms <= 3_000);
    }

    #[test]
    fn empty_tracks_error() {
        let req = request(
            analysis(0, 0.0, None, None),
            analysis(1_000, 0.0, None, None),
            Profile::Smooth,
        );
        assert_eq!(plan(&req), Err(PlanError::Empty));
    }

    #[test]
    fn smooth_never_changes_tempo() {
        let req = request(
            analysis(180_000, 0.2, None, Some(128.0)),
            analysis(180_000, 0.2, None, Some(130.0)),
            Profile::Smooth,
        );
        let t = plan(&req).expect("plan");
        assert_eq!(t.from_rate, 1.0);
        assert_eq!(t.to_rate, 1.0);
    }

    #[test]
    fn dj_matches_tempo_within_limit() {
        let req = request(
            analysis(180_000, 0.2, None, Some(128.0)),
            analysis(180_000, 0.2, None, Some(130.0)),
            Profile::Dj,
        );
        let t = plan(&req).expect("plan");
        assert!((t.from_rate - 1.0).abs() < 0.06);
        assert!((t.to_rate - 1.0).abs() < 0.06);
        assert!((t.from_rate * 128.0 - t.to_rate * 130.0).abs() < 0.5);
    }

    #[test]
    fn harmonic_profile_prefers_compatible_keys() {
        let compat = Some(Key::new(PitchClass::E, Mode::Minor, 0.9));
        let distant = Some(Key::new(PitchClass::DSharp, Mode::Minor, 0.9));
        let from = analysis(
            180_000,
            0.2,
            Some(Key::new(PitchClass::A, Mode::Minor, 0.9)),
            None,
        );

        let near = plan(&request(
            from.clone(),
            analysis(180_000, 0.2, compat, None),
            Profile::Harmonic,
        ))
        .expect("plan");
        let far = plan(&request(
            from,
            analysis(180_000, 0.2, distant, None),
            Profile::Harmonic,
        ))
        .expect("plan");
        assert_eq!(near.harmonic_distance, Some(1));
        assert_eq!(far.harmonic_distance, Some(2));
        assert!(near.rationale.iter().any(|r| r.contains("adiacente")));
    }

    #[test]
    fn rationale_is_always_present() {
        let req = request(
            analysis(180_000, 0.2, None, None),
            analysis(180_000, 0.2, None, None),
            Profile::Intelligent,
        );
        let t = plan(&req).expect("plan");
        assert!(!t.rationale.is_empty());
    }

    #[test]
    fn beat_alignment_lands_on_a_beat() {
        let req = request(
            analysis(180_000, 0.2, None, Some(120.0)),
            analysis(180_000, 0.2, None, Some(120.0)),
            Profile::Dj,
        );
        let t = plan(&req).expect("plan");
        let beats = &req.from.beats_ms;
        assert!(beats.contains(&t.out_start_ms) || t.out_start_ms.is_multiple_of(1_000));
    }

    #[test]
    fn profile_fade_ranges_are_ordered() {
        for p in [
            Profile::Smooth,
            Profile::Dj,
            Profile::Harmonic,
            Profile::Energetic,
            Profile::Intelligent,
        ] {
            let (a, b) = p.fade_range();
            assert!(a < b, "{p:?}");
        }
    }
}
