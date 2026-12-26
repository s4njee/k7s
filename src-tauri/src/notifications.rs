//! Native problem notifications and their resource targets.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

const TARGET: &str = "problemTarget";
const OPEN_EVENT: &str = "problem-notification-open";

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct ProblemTarget {
    pub cid: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    pub name: String,
}

pub(crate) fn listen(app: &AppHandle) -> tauri_plugin_notification::Result<()> {
    let handle = app.clone();
    app.notification().on_action(move |action| {
        if action.action_id() != "tap" {
            return;
        }
        let Some(target) = action.notification().and_then(|notification| notification.extra().get(TARGET)) else {
            return;
        };
        let Ok(target) = serde_json::from_value::<ProblemTarget>(target.clone()) else {
            return;
        };
        let Some(window) = handle.get_webview_window("main") else {
            return;
        };
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        let _ = window.emit(OPEN_EVENT, target);
    })
}

pub(crate) fn show(app: &AppHandle, target: ProblemTarget, reason: String) {
    let result = app
        .notification()
        .builder()
        .title(format!("{}: {}", target.kind, target.name))
        .body(reason)
        .extra(TARGET, target)
        .show();
    if let Err(error) = result {
        tracing::warn!("problem notification failed to show: {error}");
    }
}
