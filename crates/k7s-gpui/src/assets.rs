//! Bundled assets: the design system's line icons (24-unit viewBox, 2-unit
//! round strokes, drawn black and tinted through `text_color`).

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        &[$((concat!("icons/", $name, ".svg"),
             include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/", $name, ".svg")) as &[u8])),*]
    };
}

const FILES: &[(&str, &[u8])] = icons!(
    "archive",
    "check",
    "chevron-down",
    "chevron-left",
    "chevron-right",
    "chevron-up",
    "circle-check",
    "clock",
    "close",
    "columns",
    "copy",
    "drive",
    "file-text",
    "folder-tree",
    "globe",
    "grid",
    "keyboard",
    "link",
    "list",
    "lock",
    "monitor",
    "more",
    "palette",
    "plus",
    "search",
    "sidebar",
    "sliders",
    "tag",
    "terminal",
    "users",
);

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(FILES.iter().find(|(p, _)| *p == path).map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(FILES.iter().filter(|(p, _)| p.starts_with(path)).map(|(p, _)| SharedString::from(*p)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An icon missing from [`FILES`] silently draws nothing.
    #[test]
    fn every_icon_in_the_folder_is_bundled() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons");
        for entry in std::fs::read_dir(folder).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if name.ends_with(".svg") {
                let path = format!("icons/{name}");
                assert!(FILES.iter().any(|(file, _)| *file == path), "{path}");
            }
        }
    }
}
