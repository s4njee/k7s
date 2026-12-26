//! Desktop problem notifications, limited to one per affected resource.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui::{Context, SharedString, SystemNotification, SystemNotificationAction, Window};

use super::Workspace;
use crate::dashboard::Target;

const COOLDOWN: Duration = Duration::from_secs(10 * 60);

struct Notice {
    tag: SharedString,
    target: Target,
    body: SharedString,
}

struct Handled {
    at: Instant,
    action: Option<(String, Target)>,
}

#[derive(Default)]
pub(super) struct Notifications {
    observed: Option<(String, u64)>,
    previous: HashMap<String, HashSet<SharedString>>,
    recent: HashMap<SharedString, Handled>,
}

impl Notifications {
    fn due(
        &mut self,
        cid: &str,
        now: Instant,
        focused: bool,
        notices: impl IntoIterator<Item = Notice>,
    ) -> Vec<Notice> {
        self.recent.retain(|_, handled| now.duration_since(handled.at) < COOLDOWN * 2);
        let mut present = HashSet::new();
        let previous = self.previous.get(cid);
        let mut due = Vec::new();
        for notice in notices {
            if !present.insert(notice.tag.clone()) || previous.is_none_or(|keys| keys.contains(&notice.tag))
            {
                continue;
            }
            if self.recent.get(&notice.tag).is_some_and(|handled| now.duration_since(handled.at) < COOLDOWN) {
                continue;
            }
            let action = (!focused).then(|| (cid.to_owned(), notice.target.clone()));
            self.recent.insert(notice.tag.clone(), Handled { at: now, action });
            if !focused {
                due.push(notice);
            }
        }
        self.previous.insert(cid.to_owned(), present);
        due
    }
}

impl Workspace {
    pub(super) fn notify_problems(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.demo_yaml.is_some() || !self.preferences.notifications.unwrap_or(false) {
            if self.notifications.observed.is_some() {
                self.notifications = Notifications::default();
            }
            return;
        }
        let Some(cid) = &self.active else { return };
        let revision = self.problems.revision();
        if self
            .notifications
            .observed
            .as_ref()
            .is_some_and(|(previous_cid, previous_revision)| previous_cid == cid && *previous_revision == revision)
        {
            return;
        }
        self.notifications.observed = Some((cid.clone(), revision));
        let notices = self.problems.rows.iter().filter_map(|row| {
            let target = self.problems.target(&row.uid)?.clone();
            let ns = target.namespace.as_deref().unwrap_or_default();
            let tag = format!("{cid}:{}:{ns}:{}", target.kind, target.name).into();
            let reason = row.cells.get(3)?.text.as_ref();
            Some(Notice { tag, target, body: format!("[{cid}] {reason}").into() })
        });
        for notice in self.notifications.due(cid, Instant::now(), window.is_window_active(), notices) {
            cx.show_system_notification(SystemNotification {
                tag: notice.tag,
                title: format!("{}: {}", notice.target.kind, notice.target.name).into(),
                body: notice.body,
                actions: vec![SystemNotificationAction { id: "open-resource".into(), label: "Open resource".into() }],
            });
        }
    }

    pub(crate) fn open_notification(&mut self, tag: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((cid, target)) = self.notifications.recent.get(tag).and_then(|handled| handled.action.clone())
        else { return };
        if !self.connected_contexts.contains(&cid) {
            return;
        }
        window.activate_window();
        self.focus.focus(window, cx);
        self.settings = None;
        self.connect(cid, cx);
        self.jump_to(target, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn warning(name: &str) -> Notice {
        Notice {
            tag: name.to_owned().into(),
            target: Target { kind: "pods".into(), name: name.to_owned().into(), namespace: None },
            body: "A fixture warning.".into(),
        }
    }

    #[test]
    fn focused_and_repeated_problems_do_not_notify() {
        let mut tracker = Notifications::default();
        let now = Instant::now();
        assert!(tracker.due("fixture", now, true, [warning("one")]).is_empty());
        assert!(tracker.due("fixture", now, false, [warning("one")]).is_empty());
        assert!(tracker.due("fixture", now, true, [warning("foreground")]).is_empty());
        assert!(tracker.due("fixture", now, false, []).is_empty());
        assert!(tracker.due("fixture", now, false, [warning("foreground")]).is_empty());
        assert_eq!(tracker.due("fixture", now, false, [warning("two"), warning("two")]).len(), 1);
        assert!(tracker.due("fixture", now, false, []).is_empty());
        assert!(tracker.due("fixture", now + Duration::from_secs(1), false, [warning("two")]).is_empty());
        assert!(tracker.due("fixture", now + Duration::from_secs(2), false, []).is_empty());
        assert_eq!(tracker.due("fixture", now + COOLDOWN, false, [warning("two")]).len(), 1);
    }
}
