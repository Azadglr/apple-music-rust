//! Where the data folder is, when the program has been moved to another disk.
//!
//! The data folder is the one of the system until the user, asked after such a
//! move, has it put beside the program. What was chosen is written in the
//! settings folder, which never moves. No folder is ever removed.

use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Name of the data folder made beside the program.
const BESIDE: &str = "AppleMusicRust-data";

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Location {
    /// Disk the program was last opened from.
    pub disk: Option<String>,
    /// The data folder, when it isn't the one of the system.
    pub data: Option<PathBuf>,
    /// Its name, when it is beside the program: it then moves with it.
    pub beside: Option<String>,
}

/// The disk of a path on Windows, as `D:` or `\\server\share`. Elsewhere disks
/// have no name in the path, and nothing is asked.
pub fn disk_of(path: &Path) -> Option<String> {
    match path.components().next()? {
        Component::Prefix(prefix) => {
            let name = prefix.as_os_str().to_string_lossy().to_ascii_uppercase();
            Some(name.trim_start_matches(r"\\?\").to_string())
        }
        _ => None,
    }
}

impl Location {
    /// Nothing chosen when the file is missing or can't be read.
    pub fn load(file: &Path) -> Self {
        std::fs::read_to_string(file)
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string(self).map_err(std::io::Error::other)?;
        let new = file.with_extension("toml.tmp");
        std::fs::write(&new, text)?;
        std::fs::rename(new, file)
    }

    /// The data folder to use, `usual` being the one of the system. A chosen
    /// folder that isn't there, on a disk that was unplugged, is not made again
    /// empty: the usual one is used until it comes back.
    pub fn data_dir(&self, usual: &Path, program_dir: Option<&Path>) -> PathBuf {
        let beside = self
            .beside
            .as_ref()
            .and_then(|name| program_dir.map(|dir| dir.join(name)));
        beside
            .into_iter()
            .chain(self.data.clone())
            .find(|folder| folder.is_dir())
            .unwrap_or_else(|| usual.to_path_buf())
    }

    /// Looks at where the program and its data are now. True when the user has
    /// to be asked; otherwise what there is to remember is already in `self`.
    pub fn moved(&mut self, disk: &str, data_dir: &Path, usual: &Path) -> bool {
        let chosen = self.data.is_some();
        // The chosen folder is away: nothing to decide, and nothing to forget.
        if chosen && data_dir == usual {
            return false;
        }
        // The first start only takes note. So does a start from the disk where
        // the data already is, as after moving back.
        let here = disk_of(data_dir).as_deref() == Some(disk);
        if self.disk.as_deref() != Some(disk) && self.disk.is_some() && !here {
            return true;
        }
        self.disk = Some(disk.to_string());
        // A folder that travelled with the program is found where it is now.
        if chosen {
            self.data = Some(data_dir.to_path_buf());
        }
        false
    }

    /// The folder the data was in, when it travelled with the program and is
    /// now `data_dir`: the paths written down still point to the old place.
    pub fn travelled_from(&self, data_dir: &Path) -> Option<PathBuf> {
        let name = self.beside.as_deref()?;
        let old = self.data.as_ref()?;
        let travelled = old != data_dir && data_dir.file_name().is_some_and(|n| n == name);
        travelled.then(|| old.clone())
    }

    /// A data folder beside the program that isn't there yet. One left from an
    /// earlier move is not written over.
    pub fn free_folder(program_dir: &Path) -> PathBuf {
        let mut folder = program_dir.join(BESIDE);
        let mut number = 2;
        while folder.exists() {
            folder = program_dir.join(format!("{BESIDE}-{number}"));
            number += 1;
        }
        folder
    }

    /// The choice of a folder made beside the program, on `disk`.
    pub fn beside_program(disk: String, folder: PathBuf) -> Self {
        Self {
            disk: Some(disk),
            beside: folder.file_name().map(|n| n.to_string_lossy().into_owned()),
            data: Some(folder),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_folder_is_used_while_it_is_there() {
        let folder = tempfile::tempdir().unwrap();
        let usual = folder.path().join("usual");
        let program = folder.path().join("program");
        let chosen = Location::free_folder(&program);
        let location = Location::beside_program("D:".into(), chosen.clone());
        assert_eq!(location.data_dir(&usual, Some(&program)), usual);

        std::fs::create_dir_all(&chosen).unwrap();
        assert_eq!(location.data_dir(&usual, Some(&program)), chosen);
        assert_eq!(location.travelled_from(&chosen), None);
        assert_eq!(location.travelled_from(&usual), None);
        let carried = folder.path().join("carried").join("AppleMusicRust-data");
        assert_eq!(location.travelled_from(&carried), Some(chosen.clone()));
        // The program alone moved: the folder stays where it was.
        let elsewhere = folder.path().join("elsewhere");
        assert_eq!(location.data_dir(&usual, Some(&elsewhere)), chosen);
        // An earlier folder is not written over.
        assert_eq!(
            Location::free_folder(&program),
            program.join("AppleMusicRust-data-2")
        );

        let file = folder.path().join("config").join("location.toml");
        location.save(&file).unwrap();
        assert_eq!(Location::load(&file), location);
    }

    #[test]
    fn the_question_comes_only_after_a_move_to_another_disk() {
        // Paths without a disk stand for folders on a disk that is not the program's.
        let usual = Path::new("usual");
        let mut location = Location::default();
        assert!(!location.moved("C:", usual, usual));
        assert_eq!(location.disk.as_deref(), Some("C:"));
        assert!(!location.moved("C:", usual, usual));
        // Asked until it is answered.
        assert!(location.moved("D:", usual, usual));
        assert!(location.moved("D:", usual, usual));

        // A chosen folder on an unplugged disk is not forgotten.
        location.data = Some("gone".into());
        assert!(!location.moved("E:", usual, usual));
        assert_eq!(location.disk.as_deref(), Some("C:"));
        assert_eq!(location.data, Some("gone".into()));
    }

    #[cfg(windows)]
    #[test]
    fn moving_back_to_the_data_asks_nothing() {
        let usual = Path::new(r"C:\data");
        let mut location = Location {
            disk: Some("D:".into()),
            ..Location::default()
        };
        assert!(!location.moved("C:", usual, usual));
        assert_eq!(disk_of(Path::new(r"d:\apps\a.exe")).as_deref(), Some("D:"));
    }
}
