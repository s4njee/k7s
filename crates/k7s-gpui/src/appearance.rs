//! Native appearance preferences, stored alongside the platform's app configuration.

use std::{fs, io, path::PathBuf};

fn tint_path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("k7s-gpui").join("background-tint"))
}

pub fn load_tint() -> bool {
    tint_path().and_then(|path| fs::read_to_string(path).ok()).is_some_and(|value| value.trim() == "on")
}

pub fn save_tint(enabled: bool) -> io::Result<()> {
    let path = tint_path().ok_or_else(|| io::Error::other("no configuration directory"))?;
    if enabled {
        fs::create_dir_all(path.parent().expect("tint preference has a parent directory"))?;
        fs::write(path, "on\n")
    } else {
        match fs::remove_file(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}
