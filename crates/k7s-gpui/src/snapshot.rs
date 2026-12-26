//! `K7S_SNAPSHOT=out.png`: render the window offscreen once it has settled,
//! write the frame and quit. Uses GPUI's own renderer, so it needs no
//! screen-recording permission. Built only with `--features snapshot`.

use std::time::Duration;

use gpui::{App, WindowHandle};

use crate::ui::Workspace;

pub fn schedule(handle: WindowHandle<Workspace>, cx: &mut App) {
    let Some(path) = std::env::var_os("K7S_SNAPSHOT") else { return };
    let delay = std::env::var("K7S_SNAPSHOT_DELAY").ok().and_then(|s| s.parse().ok()).unwrap_or(2.0);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_secs_f64(delay)).await;
        let image = handle.update(cx, |_, window, _| window.render_to_image());
        match image {
            Ok(Ok(image)) => match image.save(&path) {
                Ok(()) => eprintln!("k7s: wrote {}", path.to_string_lossy()),
                Err(e) => eprintln!("k7s: couldn't write the snapshot: {e}"),
            },
            Ok(Err(e)) | Err(e) => eprintln!("k7s: couldn't render the snapshot: {e}"),
        }
        cx.update(|cx| cx.quit());
    })
    .detach();
}
