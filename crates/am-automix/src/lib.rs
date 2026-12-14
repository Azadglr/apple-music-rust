//! Automix.
//!
//! Two responsibilities, kept apart on purpose:
//!
//! * [`plan`] decides *what* the transition is (positions, length, tempo), with the
//!   hard constraints separated from the taste-based scoring;
//! * [`stretch`] renders the tempo part with WSOLA.
//!
//! The engine already knows how to crossfade two decks, so the automix crate never
//! touches the output device: it produces a plan that the engine executes.

pub mod plan;
pub mod stretch;

pub use plan::{plan, Curve, PlanError, PlanRequest, Profile, Transition};
pub use stretch::Wsola;

/// Short profile description for the settings screen.
pub fn profile_label(profile: Profile) -> &'static str {
    match profile {
        Profile::Smooth => "Smooth — dissolvenze lunghe, tempo intatto",
        Profile::Dj => "DJ — beat matching e tagli strutturati",
        Profile::Harmonic => "Harmonic — priorità alla compatibilità di tonalità",
        Profile::Energetic => "Energetic — continuità di energia",
        Profile::Intelligent => "Intelligent — valuta tutti i parametri",
    }
}

/// All profiles in display order.
pub fn all_profiles() -> [Profile; 5] {
    [
        Profile::Smooth,
        Profile::Intelligent,
        Profile::Dj,
        Profile::Harmonic,
        Profile::Energetic,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_profile_has_a_label() {
        for p in all_profiles() {
            assert!(!profile_label(p).is_empty());
        }
    }

    #[test]
    fn profiles_are_distinct_in_listing() {
        let list = all_profiles();
        for (i, a) in list.iter().enumerate() {
            for b in list.iter().skip(i + 1) {
                assert_ne!(a, b);
            }
        }
    }
}
