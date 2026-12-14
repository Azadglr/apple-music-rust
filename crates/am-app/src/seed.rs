//! Optional first-run ADI state for private test builds.
//!
//! A normal build has no embedded state: login requires the provisioned
//! `auth_device.json` and `store_device.json`. With the
//! `bundled-device-state` feature those two files can be copied into the
//! gitignored `seed/` directory at build time and are written to the data
//! directory only when neither file exists yet.

use std::path::Path;

#[cfg(feature = "bundled-device-state")]
const AUTH_DEVICE: &[u8] = include_bytes!("../../../seed/auth_device.json");
#[cfg(feature = "bundled-device-state")]
const STORE_DEVICE: &[u8] = include_bytes!("../../../seed/store_device.json");

/// Writes the embedded device profiles to a fresh data directory.
///
/// Both files are treated as a pair: if either already exists nothing is
/// overwritten, so user-provisioned states and re-runs are never mixed.
#[cfg(feature = "bundled-device-state")]
pub fn seed_device_state(data_dir: &Path) -> std::io::Result<bool> {
    let auth = data_dir.join("auth_device.json");
    let store = data_dir.join("store_device.json");
    if auth.exists() || store.exists() {
        return Ok(false);
    }
    std::fs::create_dir_all(data_dir)?;
    std::fs::write(&auth, AUTH_DEVICE)?;
    std::fs::write(&store, STORE_DEVICE)?;
    Ok(true)
}

#[cfg(not(feature = "bundled-device-state"))]
pub fn seed_device_state(_data_dir: &Path) -> std::io::Result<bool> {
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "bundled-device-state")]
    #[test]
    fn seeds_only_when_both_files_are_missing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = seed_device_state(dir.path()).expect("seed");
        assert!(first);
        assert_eq!(
            std::fs::read(dir.path().join("auth_device.json")).unwrap(),
            AUTH_DEVICE
        );
        assert_eq!(
            std::fs::read(dir.path().join("store_device.json")).unwrap(),
            STORE_DEVICE
        );
        assert!(!seed_device_state(dir.path()).expect("second seed"));
        std::fs::write(dir.path().join("auth_device.json"), b"custom").unwrap();
        assert!(!seed_device_state(dir.path()).expect("third seed"));
        assert_eq!(
            std::fs::read(dir.path().join("auth_device.json")).unwrap(),
            b"custom"
        );
    }

    #[cfg(not(feature = "bundled-device-state"))]
    #[test]
    fn does_not_seed_without_the_feature() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(!seed_device_state(dir.path()).expect("seed"));
        assert!(!dir.path().join("auth_device.json").exists());
    }
}
