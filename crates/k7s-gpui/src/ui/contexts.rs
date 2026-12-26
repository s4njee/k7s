//! Native kubeconfig import and switching between live cluster views.

use gpui::{Context, PathPromptOptions, ScrollStrategy, SharedString, point};
use k7s_core::kube::session;
use k7s_core::prefs::Prefs;

use super::{ConnectError, DetailTab, Menu, Workspace};
use crate::backend::Backend;
use crate::model::Health;
use crate::scale::px;

pub(super) struct ClusterView {
    kind: String,
    namespace: Option<String>,
    filter: String,
    sort: Option<(usize, bool)>,
}

impl Workspace {
    pub(super) fn discover_contexts(&mut self, cx: &mut Context<Self>) {
        let saved = self.preferences.imported_files.clone().unwrap_or_default();
        let call = cx.global::<Backend>().call({
            let saved = saved.clone();
            move |manager| async move {
                let alive = session::restore_imports(&manager, saved).await;
                (session::list_contexts(&manager).await, alive)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = call.await;
            let _ = this.update(cx, |workspace, cx| {
                workspace.restoring_contexts = false;
                if let Some((contexts, alive)) = result {
                    workspace.contexts = contexts;
                    if saved != alive {
                        workspace.update_context_preferences(|prefs| {
                            if let Some(files) = &mut prefs.imported_files {
                                files.retain(|path| !saved.contains(path) || alive.contains(path));
                            }
                        });
                    }
                    let target = workspace
                        .preferences
                        .context
                        .as_ref()
                        .and_then(|saved| workspace.contexts.iter().find(|context| &context.name == saved))
                        .or_else(|| workspace.contexts.iter().find(|context| context.current))
                        .or_else(|| workspace.contexts.first())
                        .map(|context| context.name.clone());
                    if let Some(target) = target {
                        workspace.connect(target, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn pick_kubeconfig(&mut self, cx: &mut Context<Self>) {
        if self.importing_contexts || self.restoring_contexts || self.demo_yaml.is_some() {
            return;
        }
        self.menu = None;
        self.context_notice = None;
        self.importing_contexts = true;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import kubeconfig".into()),
        });
        cx.spawn(async move |this, cx| {
            let path = match picker.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) => None,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |workspace, cx| {
                        workspace.finish_context_import(Some(error.to_string().into()), cx);
                    });
                    return;
                }
                Err(_) => None,
            };
            let Some(path) = path else {
                let _ = this.update(cx, |workspace, cx| workspace.finish_context_import(None, cx));
                return;
            };
            let Some(path) = path.to_str().map(str::to_owned) else {
                let _ = this.update(cx, |workspace, cx| {
                    workspace.finish_context_import(Some("The kubeconfig path must be valid Unicode.".into()), cx);
                });
                return;
            };
            let call = this.update(cx, |_, cx| {
                cx.global::<Backend>().call({
                    let path = path.clone();
                    move |manager| async move { session::import_kubeconfig(&manager, &path).await }
                })
            });
            let Ok(call) = call else { return };
            let result = call.await;
            let _ = this.update(cx, |workspace, cx| match result {
                Some(Ok(contexts)) => {
                    workspace.contexts = contexts;
                    workspace.finish_context_import(None, cx);
                    workspace.update_context_preferences(|prefs| {
                        let files = prefs.imported_files.get_or_insert_with(Vec::new);
                        if !files.contains(&path) {
                            files.push(path);
                        }
                    });
                    workspace.menu = Some(Menu::Contexts);
                }
                Some(Err(error)) => {
                    let envelope = error.envelope();
                    let message = format!("Couldn’t import kubeconfig. {}", envelope.message);
                    workspace.finish_context_import(Some(message.into()), cx);
                }
                None => workspace.finish_context_import(Some("The import was cancelled.".into()), cx),
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_context_import(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        self.importing_contexts = false;
        self.context_notice = message;
        cx.notify();
    }

    /// Connected clusters keep their watchers and cached rows when another is viewed.
    pub(super) fn connect(&mut self, context: String, cx: &mut Context<Self>) {
        self.menu = None;
        self.connect_error = None;
        if self.demo_yaml.is_some() || self.connected_contexts.contains(&context) {
            self.connecting = None;
            self.set_active(context, cx);
            return;
        }
        self.connecting = Some(context.clone());
        cx.notify();
        if !self.pending_contexts.insert(context.clone()) {
            return;
        }
        let poll = self
            .preferences_path
            .as_deref()
            .and_then(Prefs::load)
            .unwrap_or_else(|| self.preferences.clone())
            .poll_intervals();
        let call =
            cx.global::<Backend>().call({
                let context = context.clone();
                move |manager| async move {
                    session::connect(manager, &context, poll).await.map_err(|error| error.envelope())
                }
            });
        cx.spawn(async move |this, cx| {
            let result = call.await;
            let _ = this.update(cx, |workspace, cx| {
                workspace.pending_contexts.remove(&context);
                if matches!(result, Some(Ok(_))) {
                    workspace.connected_contexts.insert(context.clone());
                }
                if workspace.connecting.as_deref() == Some(context.as_str()) {
                    workspace.connecting = None;
                    match result {
                        Some(Ok(_)) => workspace.set_active(context, cx),
                        Some(Err(error)) => {
                            workspace.connect_error = Some(ConnectError {
                                context,
                                message: error.message.into(),
                                hint: Some(error.action.hint.into()).filter(|hint: &SharedString| !hint.is_empty()),
                            });
                        }
                        None => {
                            workspace.connect_error = Some(ConnectError {
                                context,
                                message: "The connection was cancelled.".into(),
                                hint: None,
                            })
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_active(&mut self, cid: String, cx: &mut Context<Self>) {
        if self.active.as_ref() == Some(&cid) {
            cx.notify();
            return;
        }
        if let Some(previous) = self.active.replace(cid.clone()) {
            self.cluster_views.insert(
                previous,
                ClusterView {
                    kind: self.kind.clone(),
                    namespace: self.namespace.clone(),
                    filter: self.filter.clone(),
                    sort: self.sort,
                },
            );
        }
        if self.preferences.context.as_ref() != Some(&cid) {
            self.update_context_preferences(|prefs| prefs.context = Some(cid.clone()));
        }
        let namespace = self
            .preferences
            .extra
            .get("clusterNamespaces")
            .and_then(|settings| settings.get(&cid))
            .and_then(|value| value.as_str())
            .or_else(|| self.preferences.namespace_on_connect())
            .filter(|ns| !ns.is_empty() && *ns != "all")
            .map(str::to_owned);
        let view = self.cluster_views.remove(&cid).unwrap_or_else(|| ClusterView {
            kind: "pods".into(),
            namespace,
            filter: String::new(),
            sort: None,
        });
        let available = self.cluster().is_some_and(|cluster| {
            cluster.health.get(&view.kind) != Some(&Health::Unsupported)
                && (!view.kind.contains('/') || cluster.custom.iter().any(|kind| kind.id == view.kind))
        });
        self.kind = if available { view.kind } else { "pods".into() };
        self.namespace = view.namespace;
        self.filter = view.filter.clone();
        self.search.update(cx, |search, cx| search.set_query(view.filter, cx));
        self.sort = available.then_some(view.sort).flatten();
        self.selected = None;
        self.pending_navigation = None;
        self.create_yaml = None;
        self.pod_history = None;
        self.detail_tab = DetailTab::Overview;
        self.yaml = None;
        self.yaml_edit = None;
        self.yaml_diff = None;
        self.properties = None;
        self.topology = None;
        self.detail_events = None;
        self.image_reports = None;
        self.log_session = None;
        self.pod_shell = None;
        self.kubectl_terminal = None;
        self.reset_actions();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.column_scroll.set_offset(point(px(0.), px(0.)));
        if self.kind == "overview" {
            self.load_capacity(cx);
        }
        self.watch_selected_kind(cx);
        cx.notify();
    }

    pub(super) fn update_context_preferences(&mut self, change: impl FnOnce(&mut Prefs)) {
        let Some(path) = &self.preferences_path else { return };
        match Prefs::update(path, change) {
            Ok(prefs) => self.preferences = prefs,
            Err(error) => self.context_notice = Some(format!("Couldn’t save cluster preferences. {error}").into()),
        }
    }
}
