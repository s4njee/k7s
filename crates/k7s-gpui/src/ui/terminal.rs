//! A native terminal surface for Pod exec and the context-bound kubectl shell.

use std::io::Write;

use gpui::{
    AnyElement, Context, Div, FocusHandle, FontWeight, KeyDownEvent, Keystroke, Rgba, Role, SharedString, Window,
    canvas, div, font, prelude::*, rgb,
};
use k7s_core::kube::{events, exec, objects, session, terminal};
use serde_json::Value;
use tokio::sync::mpsc;
use vt100::{Color, Parser, Screen};

use super::{Workspace, widgets};
use crate::backend::{AbortTask, Backend};
use crate::scale::px;
use crate::theme::{self, Palette};

const ROWS: u16 = 12;
const COLS: u16 = 80;
const SCROLLBACK: usize = 1000;
const LINE_HEIGHT: f32 = 16.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Pod,
    Kubectl,
}

enum Request {
    Pod { namespace: String, pod: String, container: String },
    Kubectl,
}

pub(super) struct Pane {
    id: String,
    output_event: String,
    closed_event: String,
    status: SharedString,
    closed: bool,
    parser: Parser,
    input: mpsc::Sender<Vec<u8>>,
    resize: mpsc::Sender<(u16, u16)>,
    task: Option<AbortTask>,
    focus: FocusHandle,
    title: SharedString,
    container: Option<String>,
}

impl Pane {
    #[cfg(all(feature = "snapshot", target_os = "macos"))]
    pub(super) fn capture_command(&self, command: &[u8]) -> Result<(), String> {
        self.input.try_send(command.to_vec()).map_err(|error| error.to_string())
    }

    #[cfg(all(feature = "snapshot", target_os = "macos"))]
    pub(super) fn contains_output(&self, text: &str) -> bool {
        self.parser.screen().contents().contains(text)
    }

    fn update(&mut self, name: &str, payload: &Value) {
        if name == self.output_event {
            if let Some(text) = payload.get("data").and_then(Value::as_str) {
                self.parser.process(text.as_bytes());
                self.status = "Connected".into();
            }
        } else if name == self.closed_event {
            self.closed = true;
            self.status = payload.as_str().unwrap_or("Terminal closed.").to_owned().into();
        }
    }

    fn scroll(&mut self, older: bool) {
        let screen = self.parser.screen_mut();
        let offset = screen.scrollback();
        let page = usize::from(screen.size().0);
        screen.set_scrollback(if older { offset + page } else { offset.saturating_sub(page) });
    }
}

impl Workspace {
    pub(super) fn toggle_kubectl_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.kubectl_terminal.take().is_some() {
            self.focus.focus(window, cx);
            cx.notify();
            return;
        }
        let Some(cid) = self.active.clone() else { return };
        self.start_terminal(cid, Request::Kubectl, window, cx);
    }

    pub(super) fn open_pod_shell(&mut self, container: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(cid), Some(uid)) = (self.active.clone(), self.selected.as_ref()) else { return };
        let Some(row) = self.cluster().and_then(|cluster| cluster.rows.get("pods")).and_then(|rows| rows.get(uid))
        else {
            return;
        };
        let Some(namespace) = &row.namespace else { return };
        let Some(container) = container.or_else(|| row.containers.first().map(ToString::to_string)) else { return };
        self.start_terminal(
            cid,
            Request::Pod { namespace: namespace.to_string(), pod: row.name.to_string(), container },
            window,
            cx,
        );
    }

    fn start_terminal(&mut self, cid: String, request: Request, window: &mut Window, cx: &mut Context<Self>) {
        if self.demo_yaml.is_some() {
            return;
        }
        self.terminal_seq += 1;
        let id = format!("gpui-terminal-{}", self.terminal_seq);
        let (mode, title, container) = match &request {
            Request::Pod { container, .. } => (Mode::Pod, format!("Shell · {container}"), Some(container.clone())),
            Request::Kubectl => (Mode::Kubectl, format!("kubectl · {cid}"), None),
        };
        let (input, input_rx) = mpsc::channel(64);
        let (resize, resize_rx) = mpsc::channel(8);
        let _ = resize.try_send((COLS, ROWS));
        let pane = Pane {
            output_event: events::stream_channel(events::SHELL_OUT_PREFIX, &cid, &id),
            closed_event: events::stream_channel(events::SHELL_CLOSED_PREFIX, &cid, &id),
            id: id.clone(),
            status: "Connecting…".into(),
            closed: false,
            parser: Parser::new(ROWS, COLS, SCROLLBACK),
            input,
            resize,
            task: None,
            focus: cx.focus_handle(),
            title: title.into(),
            container,
        };
        pane.focus.focus(window, cx);
        match mode {
            Mode::Pod => self.pod_shell = Some(pane),
            Mode::Kubectl => self.kubectl_terminal = Some(pane),
        }

        let shell_command = self.preferences.shell_command.clone().unwrap_or_default();
        let call = cx.global::<Backend>().call({
            let id = id.clone();
            move |manager| async move {
                let sink = manager.events();
                let task = match request {
                    Request::Pod { namespace, pod, container } => {
                        let client = objects::require_client(&manager, &cid).await?;
                        tokio::spawn(exec::run_shell(
                            client,
                            sink,
                            cid,
                            id,
                            namespace,
                            pod,
                            container,
                            shell_command,
                            input_rx,
                            resize_rx,
                        ))
                    }
                    Request::Kubectl => {
                        let yaml = session::single_context_yaml(&cid, &manager).await?;
                        // GPUI can run alongside Tauri, which sweeps its own
                        // terminal files at launch. Keep session ownership here.
                        let mut isolated = tempfile::Builder::new()
                            .prefix("k7s-gpui-kubeconfig-")
                            .suffix(".yaml")
                            .tempfile()
                            .map_err(|error| {
                                k7s_core::AppError::Other(format!("Could not create terminal kubeconfig: {error}"))
                            })?;
                        isolated.write_all(yaml.as_bytes()).map_err(|error| {
                            k7s_core::AppError::Other(format!("Could not write terminal kubeconfig: {error}"))
                        })?;
                        let kubeconfig_path = isolated.path().to_owned();
                        let login_path = terminal::login_shell_path();
                        let argv = terminal::default_shell_command(&shell_command);
                        tokio::spawn(async move {
                            terminal::run_terminal(
                                sink,
                                cid,
                                id,
                                argv,
                                kubeconfig_path,
                                login_path,
                                input_rx,
                                resize_rx,
                            )
                            .await;
                            drop(isolated);
                        })
                    }
                };
                Ok::<_, k7s_core::AppError>(AbortTask(task.abort_handle()))
            }
        });

        cx.spawn(async move |this, cx| {
            let result = call.await;
            let _ = this.update(cx, |workspace, cx| {
                let Some(pane) = workspace.terminal_mut(mode).filter(|pane| pane.id == id) else { return };
                match result {
                    Some(Ok(task)) => pane.task = Some(task),
                    Some(Err(error)) => {
                        pane.closed = true;
                        pane.status = error.envelope().message.into();
                    }
                    None => {
                        pane.closed = true;
                        pane.status = "The terminal session was cancelled.".into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn handle_terminal_event(&mut self, name: &str, payload: &Value) {
        if let Some(pane) = self.pod_shell.as_mut() {
            pane.update(name, payload);
        }
        if let Some(pane) = self.kubectl_terminal.as_mut() {
            pane.update(name, payload);
        }
    }

    fn terminal_mut(&mut self, mode: Mode) -> Option<&mut Pane> {
        match mode {
            Mode::Pod => self.pod_shell.as_mut(),
            Mode::Kubectl => self.kubectl_terminal.as_mut(),
        }
    }

    pub(super) fn close_missing_shell(&mut self) {
        if self.pod_shell.is_some()
            && !self.selected.as_ref().is_some_and(|uid| {
                self.cluster().and_then(|cluster| cluster.rows.get("pods")).is_some_and(|rows| rows.contains_key(uid))
            })
        {
            self.pod_shell = None;
        }
    }

    pub(super) fn render_terminal(&self, mode: Mode, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let pane = match mode {
            Mode::Pod => self.pod_shell.as_ref(),
            Mode::Kubectl => self.kubectl_terminal.as_ref(),
        };
        let Some(pane) = pane else {
            return div()
                .p(px(theme::SPACE_12))
                .text_color(palette.text_muted)
                .child("Select a container in a connected cluster to open a shell.")
                .into_any_element();
        };
        let screen = pane.parser.screen();
        let current_size = screen.size();
        let session_id = pane.id.clone();
        let workspace = cx.entity().downgrade();
        let terminals = canvas(
            move |bounds, window, cx| {
                let font_size = px(theme::TEXT_MONO);
                let widths = window.text_system();
                let font_id = widths.resolve_font(&font(theme::FONT_MONO));
                let cell = widths.ch_advance(font_id, font_size).unwrap_or(font_size * 0.6);
                let inset = px(theme::SPACE_8) * 2.;
                let rows =
                    (f32::from(bounds.size.height - inset) / f32::from(px(LINE_HEIGHT))).floor().clamp(2., 120.) as u16;
                let cols = (f32::from(bounds.size.width - inset) / f32::from(cell)).floor().clamp(12., 300.) as u16;
                if current_size != (rows, cols) {
                    cx.defer(move |cx| {
                        let _ = workspace.update(cx, |workspace, cx| {
                            let Some(pane) =
                                workspace.terminal_mut(mode).filter(|pane| pane.id == session_id && !pane.closed)
                            else {
                                return;
                            };
                            if pane.resize.try_send((cols, rows)).is_ok() {
                                pane.parser.screen_mut().set_size(rows, cols);
                                cx.notify();
                            }
                        });
                    });
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0();
        let scroll = move |this: &mut Self, older, cx: &mut Context<Self>| {
            if let Some(pane) = this.terminal_mut(mode) {
                pane.scroll(older);
                cx.notify();
            }
        };

        let header = div()
            .flex()
            .items_center()
            .flex_none()
            .gap(px(theme::SPACE_6))
            .p(px(theme::SPACE_8))
            .border_b_1()
            .border_color(palette.border_default)
            .child(div().flex_1().min_w_0().truncate().child(pane.title.clone()))
            .child(div().min_w_0().truncate().text_color(palette.text_muted).child(pane.status.clone()))
            .child(
                widgets::keyboard_control(
                    widgets::segment("terminal-older", "Older", false, palette),
                    Role::Button,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| scroll(this, true, cx))),
            )
            .child(
                widgets::keyboard_control(
                    widgets::segment("terminal-newer", "Newer", false, palette),
                    Role::Button,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| scroll(this, false, cx))),
            )
            .children((mode == Mode::Kubectl).then(|| {
                widgets::icon_button("close-kubectl-terminal", "close", "Close kubectl terminal", false, palette)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_kubectl_terminal(window, cx)))
            }));

        let containers = match mode {
            Mode::Pod => self
                .selected
                .as_ref()
                .and_then(|uid| self.cluster()?.rows.get("pods")?.get(uid))
                .map(|row| row.containers.as_slice())
                .unwrap_or_default(),
            Mode::Kubectl => &[],
        };
        let choices = (containers.len() > 1).then(|| {
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .gap(px(theme::SPACE_4))
                .p(px(theme::SPACE_8))
                .border_b_1()
                .border_color(palette.border_default)
                .children(containers.iter().enumerate().map(|(index, name)| {
                    let active = pane.container.as_deref() == Some(name.as_ref());
                    let container = name.to_string();
                    widgets::keyboard_control(
                        widgets::segment(("shell-container", index), name.clone(), active, palette),
                        Role::Button,
                        palette,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !active {
                            this.open_pod_shell(Some(container.clone()), window, cx);
                        }
                    }))
                }))
        });

        let panel = div()
            .id(if mode == Mode::Pod { "pod-shell" } else { "kubectl-terminal" })
            .role(Role::Terminal)
            .key_context("TerminalInput")
            .aria_label(if mode == Mode::Pod { "Pod shell" } else { "kubectl terminal" })
            .focusable()
            .tab_index(0)
            .track_focus(&pane.focus)
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(pane) = this.terminal_mut(mode) {
                    pane.focus.focus(window, cx);
                }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let Some(pane) = this.terminal_mut(mode).filter(|pane| !pane.closed) else { return };
                let key = &event.keystroke;
                let screen = pane.parser.screen();
                let data = if is_paste(key) {
                    cx.read_from_clipboard().and_then(|item| item.text()).map(|text| {
                        if screen.bracketed_paste() {
                            format!("\x1b[200~{text}\x1b[201~").into_bytes()
                        } else {
                            text.into_bytes()
                        }
                    })
                } else {
                    terminal_key(key, screen.application_cursor())
                };
                if let Some(data) = data {
                    if pane.input.try_send(data).is_err() {
                        pane.status = "Input queue unavailable".into();
                    }
                    pane.parser.screen_mut().set_scrollback(0);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_x_scroll()
            .overflow_y_scroll()
            .bg(palette.console_background)
            .font_family(theme::FONT_MONO)
            .text_size(px(theme::TEXT_MONO))
            .line_height(px(LINE_HEIGHT))
            .p(px(theme::SPACE_8))
            .children((0..screen.size().0).map(|row| terminal_row(screen, row, palette)));

        div()
            .when(mode == Mode::Kubectl, |panel| {
                panel.h(px(270.)).flex_none().border_t_1().border_color(palette.border_default)
            })
            .when(mode == Mode::Pod, |panel| panel.flex_1().min_h_0())
            .flex()
            .flex_col()
            .child(header)
            .children(choices)
            .child(div().relative().flex().flex_1().min_h_0().min_w_0().child(terminals).child(panel))
            .into_any_element()
    }
}

fn is_paste(key: &Keystroke) -> bool {
    key.key == "v" && (key.modifiers.platform || (key.modifiers.control && key.modifiers.shift))
}

fn terminal_key(key: &Keystroke, application_cursor: bool) -> Option<Vec<u8>> {
    if key.modifiers.platform {
        return None;
    }
    let name = key.key.as_str();
    if key.modifiers.control && name.len() == 1 {
        let character = name.as_bytes()[0].to_ascii_uppercase();
        if (b'@'..=b'_').contains(&character) {
            return Some(vec![character - b'@']);
        }
    }
    let encoded = match name {
        "enter" => "\r",
        "escape" => "\x1b",
        "tab" if key.modifiers.shift => "\x1b[Z",
        "tab" => "\t",
        "backspace" => "\x7f",
        "delete" => "\x1b[3~",
        "insert" => "\x1b[2~",
        "home" => "\x1b[H",
        "end" => "\x1b[F",
        "pageup" => "\x1b[5~",
        "pagedown" => "\x1b[6~",
        "up" if application_cursor => "\x1bOA",
        "down" if application_cursor => "\x1bOB",
        "right" if application_cursor => "\x1bOC",
        "left" if application_cursor => "\x1bOD",
        "up" => "\x1b[A",
        "down" => "\x1b[B",
        "right" => "\x1b[C",
        "left" => "\x1b[D",
        _ => key.key_char.as_deref()?,
    };
    Some(encoded.as_bytes().to_vec())
}

#[derive(Clone, Copy, PartialEq)]
struct Style {
    foreground: Rgba,
    background: Rgba,
    bold: bool,
}

fn terminal_row(screen: &Screen, row: u16, p: Palette) -> Div {
    let mut runs: Vec<(Style, String)> = Vec::new();
    let cursor = (!screen.hide_cursor() && screen.scrollback() == 0).then(|| screen.cursor_position());

    for col in 0..screen.size().1 {
        let Some(cell) = screen.cell(row, col) else { continue };
        if cell.is_wide_continuation() {
            continue;
        }
        let mut foreground = color(cell.fgcolor(), p.console_text);
        let mut background = color(cell.bgcolor(), p.console_background);
        if cell.inverse() != (cursor == Some((row, col))) {
            std::mem::swap(&mut foreground, &mut background);
        }
        let style = Style { foreground, background, bold: cell.bold() };
        let text = if cell.contents().is_empty() { " " } else { cell.contents() };
        if let Some((previous, run)) = runs.last_mut()
            && *previous == style
        {
            run.push_str(text);
        } else {
            runs.push((style, text.to_owned()));
        }
    }

    div().h(px(LINE_HEIGHT)).flex().whitespace_nowrap().children(runs.into_iter().map(|(style, text)| {
        div()
            .flex_none()
            .text_color(style.foreground)
            .bg(style.background)
            .when(style.bold, |run| run.font_weight(FontWeight::BOLD))
            .child(text)
    }))
}

fn color(color: Color, default: Rgba) -> Rgba {
    const ANSI: [u32; 16] = [
        0x222222, 0xf47878, 0x72c782, 0xe4bc68, 0x799cf2, 0xd49bf3, 0x71c2cf, 0xdddddd, 0x888888, 0xffa0a0, 0x91df9e,
        0xffd992, 0x9db8ff, 0xeabfff, 0x99e0ec, 0xffffff,
    ];
    let channels =
        |red: u8, green: u8, blue: u8| rgb((u32::from(red) << 16) | (u32::from(green) << 8) | u32::from(blue));

    match color {
        Color::Default => default,
        Color::Rgb(red, green, blue) => channels(red, green, blue),
        Color::Idx(index) if index < 16 => rgb(ANSI[usize::from(index)]),
        Color::Idx(index) if index < 232 => {
            let cube = [0, 95, 135, 175, 215, 255];
            let value = usize::from(index - 16);
            channels(cube[value / 36], cube[(value / 6) % 6], cube[value % 6])
        }
        Color::Idx(index) => {
            let grey = 8 + (index - 232) * 10;
            channels(grey, grey, grey)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_input_preserves_terminal_modes_and_control_bytes() {
        let ctrl_c = Keystroke::parse("ctrl-c").unwrap();
        let up = Keystroke::parse("up").unwrap();
        let enter = Keystroke::parse("enter").unwrap();
        assert_eq!(terminal_key(&ctrl_c, false).unwrap(), b"\x03");
        assert_eq!(terminal_key(&up, true).unwrap(), b"\x1bOA");
        assert_eq!(terminal_key(&up, false).unwrap(), b"\x1b[A");
        assert_eq!(terminal_key(&enter, false).unwrap(), b"\r");
        assert!(terminal_key(&Keystroke::parse("cmd-q").unwrap(), false).is_none());
    }
}
