//! Where the backend's live data goes.
//!
//! Watchers, log pumps, shells and pollers push their output as named events
//! (the channel names in [`crate::kube::events`]). The backend doesn't know who
//! listens: the Tauri app forwards each event to its webview, and the GPUI app
//! hands it to its window. Both plug in an [`EventSink`] behind an [`Events`].

use std::sync::Arc;

use serde::Serialize;

/// A receiver for backend events. Implementations must be cheap to call from
/// any thread: watchers emit from tokio tasks.
pub trait EventSink: Send + Sync + 'static {
    /// Deliver one event. `payload` is the event's JSON form, exactly as the
    /// webview receives it.
    fn emit_value(&self, event: &str, payload: serde_json::Value);
}

/// A cloneable handle on an [`EventSink`], passed to every task that emits.
#[derive(Clone)]
pub struct Events {
    sink: Arc<dyn EventSink>,
}

impl Events {
    pub fn new(sink: impl EventSink) -> Self {
        Self { sink: Arc::new(sink) }
    }

    /// A sink that drops everything, for tests and harnesses that only
    /// observe the manager's own state.
    pub fn noop() -> Self {
        Self::new(Noop)
    }

    /// Serialize `payload` and deliver it. Fails only if the payload can't be
    /// represented as JSON, which no backend DTO does.
    pub fn emit<S: Serialize>(&self, event: &str, payload: S) -> Result<(), serde_json::Error> {
        let value = serde_json::to_value(payload)?;
        self.sink.emit_value(event, value);
        Ok(())
    }
}

impl std::fmt::Debug for Events {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Events")
    }
}

struct Noop;

impl EventSink for Noop {
    fn emit_value(&self, _event: &str, _payload: serde_json::Value) {}
}

/// Any closure taking `(event, payload)` is a sink.
impl<F> EventSink for F
where
    F: Fn(&str, serde_json::Value) + Send + Sync + 'static,
{
    fn emit_value(&self, event: &str, payload: serde_json::Value) {
        self(event, payload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn emit_delivers_the_json_form() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let events = Events::new(move |event: &str, payload: serde_json::Value| {
            log.lock().unwrap().push((event.to_string(), payload));
        });
        events.emit("resource-update:ctx", serde_json::json!({ "kind": "pods" })).unwrap();
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, "resource-update:ctx");
        assert_eq!(seen[0].1["kind"], "pods");
    }
}
