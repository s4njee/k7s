//! Convert xxplorer design units to GPUI logical pixels.

use std::sync::OnceLock;

use gpui::Pixels;

const DEFAULT: f32 = 0.85;

pub fn get() -> f32 {
    static SCALE: OnceLock<f32> = OnceLock::new();
    *SCALE.get_or_init(|| {
        std::env::var("K7S_UI_SCALE")
            .ok()
            .and_then(|value| value.trim().parse::<f32>().ok())
            .filter(|percent| percent.is_finite())
            .map_or(DEFAULT, |percent| (percent / 100.).clamp(0.8, 1.6))
    })
}

pub fn px(design: f32) -> Pixels {
    gpui::px(design * get())
}
