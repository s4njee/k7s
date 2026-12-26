//! The bridge to `k7s-core`. The backend runs on its own tokio runtime; GPUI
//! runs on its executor. Backend events arrive on an unbounded channel, and
//! one-shot calls hand their result back through a oneshot.

use std::future::Future;
use std::sync::Arc;

use futures::channel::{mpsc, oneshot};
use gpui::Global;
use k7s_core::Events;
use k7s_core::kube::ClientManager;
use serde_json::Value;

/// One backend event: its channel name and JSON payload.
pub type Event = (String, Value);

/// An interactive stream belongs to the pane holding this handle.
pub struct AbortTask(pub tokio::task::AbortHandle);

impl Drop for AbortTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub struct Backend {
    runtime: Arc<tokio::runtime::Runtime>,
    pub manager: Arc<ClientManager>,
}

impl Global for Backend {}

impl Backend {
    /// Start the runtime and the client manager. The receiver yields every
    /// event the backend emits, from any cluster.
    pub fn start() -> std::io::Result<(Self, mpsc::UnboundedReceiver<Event>)> {
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().thread_name("k7s-backend").build()?;
        let (tx, rx) = mpsc::unbounded();
        let events = Events::new(move |event: &str, payload: Value| {
            // The window closing drops the receiver; late events go nowhere.
            let _ = tx.unbounded_send((event.to_string(), payload));
        });
        let manager = Arc::new(ClientManager::new(events));
        Ok((Self { runtime: Arc::new(runtime), manager }, rx))
    }

    /// Run `f(manager)` on the backend runtime. The returned future resolves
    /// on whichever executor awaits it; `None` means the task was dropped.
    pub fn call<F, Fut, T>(&self, f: F) -> impl Future<Output = Option<T>> + 'static + use<F, Fut, T>
    where
        F: FnOnce(Arc<ClientManager>) -> Fut,
        Fut: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let (_, rx) = self.start_call(f);
        async move { rx.await.ok() }
    }

    /// A read owned by a view. Dropping it also stops the Tokio request.
    pub fn query<F, Fut, T>(&self, f: F) -> impl Future<Output = Option<T>> + 'static + use<F, Fut, T>
    where
        F: FnOnce(Arc<ClientManager>) -> Fut,
        Fut: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let (abort, rx) = self.start_call(f);
        let request = AbortTask(abort);
        async move {
            let _request = request;
            rx.await.ok()
        }
    }

    fn start_call<F, Fut, T>(&self, f: F) -> (tokio::task::AbortHandle, oneshot::Receiver<T>)
    where
        F: FnOnce(Arc<ClientManager>) -> Fut,
        Fut: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let (tx, rx) = oneshot::channel();
        let fut = f(self.manager.clone());
        let task = self.runtime.spawn(async move {
            let _ = tx.send(fut.await);
        });
        (task.abort_handle(), rx)
    }
}

/// Read recorded events: a JSON array of `[name, payload]` pairs.
pub fn load_events(path: &std::path::Path) -> Result<Vec<Event>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}
