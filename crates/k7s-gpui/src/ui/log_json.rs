//! The expanded JSON for one selected log line.

use std::collections::HashSet;

use gpui::{AnyElement, Context, Role, SharedString, div, prelude::*};
use serde_json::Value;

use super::{Workspace, widgets};
use crate::scale::px;
use crate::theme::{self, Palette};

pub(super) struct JsonTree {
    value: serde_json::Result<Value>,
    expanded: HashSet<Vec<String>>,
}

impl JsonTree {
    pub(super) fn new(message: &str) -> Self {
        Self { value: serde_json::from_str(message), expanded: HashSet::from([Vec::new()]) }
    }

    pub(super) fn toggle(&mut self, path: Vec<String>) {
        if !self.expanded.remove(&path) {
            self.expanded.insert(path);
        }
    }

    pub(super) fn render(&self, p: Palette, cx: &mut Context<Workspace>) -> AnyElement {
        let content = match &self.value {
            Ok(value) => self.node("root", value, &[], p, cx),
            Err(_) => {
                div().text_color(p.text_muted).child("This log line is incomplete or invalid JSON.").into_any_element()
            }
        };
        div()
            .flex_none()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(p.border_default)
            .child(
                div().flex().items_center().justify_between().p(px(theme::SPACE_8)).child("Structured log").child(
                    widgets::icon_button("close-log-json", "close", "Close structured log", false, p)
                        .on_click(cx.listener(|this, _, _, cx| this.close_log_json(cx))),
                ),
            )
            .child(
                div()
                    .id("structured-log")
                    .max_h(px(230.))
                    .overflow_scroll()
                    .p(px(theme::SPACE_8))
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::TEXT_MONO))
                    .child(content),
            )
            .into_any_element()
    }

    fn node(&self, label: &str, value: &Value, path: &[String], p: Palette, cx: &mut Context<Workspace>) -> AnyElement {
        let (summary, values): (String, Vec<(String, &Value)>) = match value {
            Value::Array(values) => (
                format!("[{} items]", values.len()),
                values.iter().enumerate().map(|(index, value)| (index.to_string(), value)).collect(),
            ),
            Value::Object(fields) => {
                (format!("{{{} keys}}", fields.len()), fields.iter().map(|(key, value)| (key.clone(), value)).collect())
            }
            value => {
                return div()
                    .py(px(theme::SPACE_2))
                    .whitespace_nowrap()
                    .text_color(p.text_secondary)
                    .child(format!("{label}: {value}"))
                    .into_any_element();
            }
        };
        let expanded = self.expanded.contains(path);
        let key = SharedString::from(format!("log-json-key-{}", serde_json::to_string(path).unwrap_or_default()));
        let target = path.to_vec();
        let toggle = widgets::keyboard_control(widgets::row(key, false, p), Role::Button, p)
            .aria_expanded(expanded)
            .child(widgets::icon(
                if expanded { "chevron-down" } else { "chevron-right" },
                theme::ICON_SMALL,
                p.text_muted,
            ))
            .child(format!("{label} {summary}"))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_log_json_key(target.clone(), cx)));
        div()
            .flex()
            .flex_col()
            .child(toggle)
            .when(expanded, |group| {
                group.child(div().pl(px(theme::SPACE_12)).flex().flex_col().children(values.into_iter().map(
                    |(name, value)| {
                        let mut child_path = path.to_vec();
                        child_path.push(name.clone());
                        self.node(&name, value, &child_path, p, cx)
                    },
                )))
            })
            .into_any_element()
    }
}
