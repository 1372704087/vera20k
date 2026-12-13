//! The standalone `POSTPROCESS.INI` presentation configuration.
//!
//! Post-processing is a client presentation choice, not a rule: it never
//! reaches the simulation, the rules digest or a network agreement. The file
//! is read from the selected mod folder first, then from the retail game
//! folder. Its modification time is checked periodically so an author can
//! tune the effect without restarting a match.
//!
//! A missing file leaves every effect off. An empty file is a valid
//! `[PostProcess]` set and therefore also leaves every effect off.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::rules::ini_parser::IniFile;
use crate::rules::post_process::PostProcessRules;
use crate::util::time::{Duration, Instant};

/// The file VERA reads for post-processing; case-insensitive on Windows.
pub(crate) const FILE_NAME: &str = "POSTPROCESS.INI";

/// How often the file's metadata is checked. Parsing only happens when the
/// path, modification time or length changes.
const POLL_INTERVAL: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
}

/// The active `POSTPROCESS.INI` and the rules its last successful read
/// produced. `None` means no file (or a file that has not loaded yet), so the
/// caller keeps the retail presentation path.
pub(crate) struct PostProcessFile {
    candidates: Vec<PathBuf>,
    active_path: Option<PathBuf>,
    active_stamp: Option<FileStamp>,
    rules: Option<PostProcessRules>,
    last_check: Instant,
}

impl PostProcessFile {
    /// Locate the loose file in the mod folder first, then the game folder.
    /// `mod_dir` is the selected mod's folder, when a mod is active.
    pub(crate) fn new(game_dir: Option<&Path>, mod_dir: Option<&Path>) -> Self {
        let mut candidates = Vec::new();
        for directory in mod_dir.into_iter().chain(game_dir) {
            if directory.as_os_str().is_empty() {
                continue;
            }
            let path = directory.join(FILE_NAME);
            if !candidates.contains(&path) {
                candidates.push(path);
            }
        }
        let mut file = Self {
            candidates,
            active_path: None,
            active_stamp: None,
            rules: None,
            last_check: Instant::now(),
        };
        file.refresh(true);
        file
    }

    /// Check for an edit. Called once per rendered match frame; the stat is
    /// throttled by [`POLL_INTERVAL`].
    pub(crate) fn poll(&mut self) {
        if self.last_check.elapsed() >= POLL_INTERVAL {
            self.refresh(false);
        }
    }

    /// The active rules, or `None` while no readable file exists.
    pub(crate) fn rules(&self) -> Option<&PostProcessRules> {
        self.rules.as_ref()
    }

    fn refresh(&mut self, force: bool) {
        self.last_check = Instant::now();
        let path = self.candidates.iter().find(|path| path.is_file()).cloned();
        let stamp = path.as_deref().and_then(file_stamp);
        if !force && path == self.active_path && stamp == self.active_stamp {
            return;
        }

        let Some(path) = path else {
            if self.active_path.is_some() {
                log::info!("{FILE_NAME} removed; post-processing is off");
            }
            self.active_path = None;
            self.active_stamp = None;
            self.rules = None;
            return;
        };

        match read_rules(&path) {
            Ok(rules) => {
                log::info!(
                    "Post-processing configuration loaded from {}",
                    path.display()
                );
                self.active_path = Some(path);
                self.active_stamp = stamp;
                self.rules = Some(rules);
            }
            Err(error) => {
                // Keep the last good rules while the author is mid-edit; the
                // next write changes the stamp and tries again.
                log::warn!(
                    "Post-processing configuration {} was not read: {error}",
                    path.display()
                );
                self.active_path = Some(path);
                self.active_stamp = stamp;
            }
        }
    }

    #[cfg(test)]
    fn from_candidates(candidates: Vec<PathBuf>) -> Self {
        let mut file = Self {
            candidates,
            active_path: None,
            active_stamp: None,
            rules: None,
            last_check: Instant::now(),
        };
        file.refresh(true);
        file
    }

    #[cfg(test)]
    fn refresh_now(&mut self) {
        self.refresh(true);
    }
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(FileStamp {
        modified: metadata.modified().ok(),
        len: metadata.len(),
    })
}

fn read_rules(path: &Path) -> Result<PostProcessRules, String> {
    let mut bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    // The native INI reader drops a last line without a line break.
    if !bytes.is_empty() && !bytes.ends_with(b"\n") {
        bytes.push(b'\n');
    }
    let ini = IniFile::from_bytes(&bytes).map_err(|error| error.to_string())?;
    Ok(PostProcessRules::from_ini(&ini))
}

#[cfg(all(test, tests_app))]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("vera-postprocess-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp folder");
        dir
    }

    #[test]
    fn an_empty_file_is_valid_and_keeps_every_effect_off() {
        let dir = temp_dir("empty");
        let path = dir.join(FILE_NAME);
        std::fs::write(&path, b"").expect("write empty file");
        let mut file = PostProcessFile::from_candidates(vec![path]);
        let rules = file.rules().expect("empty file is a valid empty set");
        assert_eq!(rules, &PostProcessRules::default());
        assert!(rules.water.is_none());
        file.refresh_now();
        assert_eq!(file.rules(), Some(&PostProcessRules::default()));
    }

    #[test]
    fn a_later_edit_reloads_without_rebuilding_the_process() {
        let dir = temp_dir("reload");
        let path = dir.join(FILE_NAME);
        std::fs::write(&path, b"[PostProcess]\nWater=yes\nWater.Sigma=24\n")
            .expect("write initial file");
        let mut file = PostProcessFile::from_candidates(vec![path.clone()]);
        assert_eq!(
            file.rules().and_then(|rules| rules.water.clone()),
            Some(crate::rules::post_process::WaterSurfaceRules::default())
        );

        let mut edited = std::fs::File::create(&path).expect("rewrite file");
        edited
            .write_all(b"[PostProcess]\nWater=yes\nWater.Sigma=8\n")
            .expect("write edited file");
        drop(edited);
        file.refresh_now();
        assert!((file.rules().unwrap().water.clone().unwrap().sigma - 8.0).abs() < 1e-6);

        std::fs::remove_file(&path).expect("remove file");
        file.refresh_now();
        assert!(file.rules().is_none());
    }

    #[test]
    fn the_mod_folder_wins_and_the_game_folder_is_the_fallback() {
        let dir = temp_dir("folders");
        let mod_dir = dir.join("Mod");
        let game_dir = dir.join("Game");
        std::fs::create_dir_all(&mod_dir).expect("mod folder");
        std::fs::create_dir_all(&game_dir).expect("game folder");
        std::fs::write(
            mod_dir.join(FILE_NAME),
            b"[PostProcess]\nWater=yes\nWater.Sigma=10\n",
        )
        .expect("mod file");
        std::fs::write(
            game_dir.join(FILE_NAME),
            b"[PostProcess]\nWater=yes\nWater.Sigma=20\n",
        )
        .expect("game file");

        let mut file = PostProcessFile::new(Some(&game_dir), Some(&mod_dir));
        assert!((file.rules().unwrap().water.clone().unwrap().sigma - 10.0).abs() < 1e-6);

        std::fs::remove_file(mod_dir.join(FILE_NAME)).expect("remove mod file");
        file.refresh_now();
        assert!((file.rules().unwrap().water.clone().unwrap().sigma - 20.0).abs() < 1e-6);
    }
}
