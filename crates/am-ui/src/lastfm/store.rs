//! The connection and its queue form a single private, atomic file. No
//! credentials or track names in config.toml, ui-state.json or diagnostics.

use std::fs;
use std::io::{self, Write};
use std::path::Path;

use super::Profile;

pub(super) fn read(path: &Path) -> io::Result<Option<Profile>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    #[cfg(windows)]
    let bytes = protect(bytes, false)?;
    let mut profile: Profile = serde_json::from_slice(&bytes)?;
    if path.with_extension("off").try_exists()? {
        profile.session.clear();
    }
    Ok(Some(profile))
}

pub(super) fn save(path: &Path, profile: &Profile) -> io::Result<()> {
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let bytes = serde_json::to_vec(profile)?;
    #[cfg(windows)]
    let bytes = protect(bytes, true)?;
    // A new, random file with mode 0600 on Unix, even before the first write.
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(&bytes)?;
    tmp.persist(path)?;
    remove_if_present(&path.with_extension("off"))
}

/// Even if a damaged connection file becomes readable after signing out,
/// a future launch must not send the old queue without fresh approval.
pub(super) fn require_reconnect(path: &Path) {
    let _ = fs::File::create_new(path.with_extension("off"));
}

pub(super) fn remove(path: &Path) -> io::Result<()> {
    if let Err(error) = remove_if_present(path) {
        require_reconnect(path);
        return Err(error);
    }
    remove_if_present(&path.with_extension("off"))
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// DPAPI under the current Windows user, with no machine-wide fallback.
#[cfg(windows)]
fn protect(mut bytes: Vec<u8>, encrypt: bool) -> io::Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(bytes.len()).map_err(io::Error::other)?,
        pbData: bytes.as_mut_ptr(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    let flags = CRYPTPROTECT_UI_FORBIDDEN;
    // SAFETY: input borrows bytes for this synchronous call. On success
    // DPAPI allocates out, which we copy before returning it with LocalFree.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(&input, null(), null(), null(), null(), flags, &mut out)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), flags, &mut out)
        };
        if ok == 0 || out.pbData.is_null() {
            return Err(io::Error::last_os_error());
        }
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Ok(result)
    }
}
