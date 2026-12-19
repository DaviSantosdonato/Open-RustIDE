//! Web view panels of extensions (`vscode.window.createWebviewPanel`): the page runs in the
//! system's web view (WebView2 on Windows, WKWebView on macOS) laid over the tab's area.
//! `acquireVsCodeApi().postMessage` reaches the extension and `webview.postMessage` reaches the
//! page; `asWebviewUri` files are served from the extension's folder, the workspace and the
//! panel's `localResourceRoots`, nothing else. Linux needs WebKitGTK, which is not wired yet.
// Linux builds draw only the notice; the web view helpers serve the other platforms.
#![cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]

use super::Workbench;
use eframe::egui;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

/// Whether this build can show web views.
pub const SUPPORTED: bool = cfg!(any(windows, target_os = "macos"));

/// Where pages reach local files, as the platform's web view names custom protocols.
pub const BASE: &str = if cfg!(windows) { "http://rustide.localhost/" } else { "rustide://localhost/" };

pub struct Panel {
    pub id: String,
    pub title: String,
    html: String,
    roots: Vec<PathBuf>,
    /// Scripts for the page sent before the view existed.
    queued: Vec<String>,
    #[cfg(any(windows, target_os = "macos"))]
    view: Option<wry::WebView>,
}

pub struct Webviews {
    pub panels: Vec<Panel>,
    /// Tabs drawn this frame: (panel, area in points).
    shown: Vec<(String, egui::Rect)>,
    tx: Sender<(String, String)>,
    rx: Receiver<(String, String)>,
}

impl Default for Webviews {
    fn default() -> Self {
        let (tx, rx) = channel();
        Webviews { panels: Vec::new(), shown: Vec::new(), tx, rx }
    }
}

/// The script that delivers a message to the page, as VS Code does (`window` "message" event).
pub fn post_script(msg: &Value) -> String {
    format!("window.dispatchEvent(new MessageEvent('message', {{ data: {msg} }}));")
}

/// Turns `%XX` escapes back into bytes.
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The file a request asks for, if it lies inside one of the allowed folders.
pub fn allowed_file(url_path: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    let p = PathBuf::from(percent_decode(url_path.trim_start_matches('/')));
    let p = std::fs::canonicalize(&p).ok()?;
    roots.iter().filter_map(|r| std::fs::canonicalize(r).ok()).any(|r| p.starts_with(&r)).then_some(p)
}

fn mime(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html",
        "js" | "mjs" => "text/javascript",
        "css" => "text/css",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

impl Workbench {
    fn ext_notify(&self, method: &str, params: Value) {
        if let Some(h) = self.ext_host.as_ref().filter(|h| h.alive) {
            h.notify(method, params);
        }
    }

    /// Messages of the extension host about panels.
    pub fn on_webview_message(&mut self, method: &str, p: &Value) {
        let id = p["id"].as_str().unwrap_or("").to_string();
        match method {
            "webviewCreate" => {
                let mut roots: Vec<PathBuf> = p["roots"].as_array().into_iter().flatten().filter_map(|r| r.as_str().map(PathBuf::from)).collect();
                roots.extend(super::ext_host::runnable(self).into_iter().map(|e| e.path));
                roots.extend(self.folder.iter().cloned());
                self.webviews.panels.push(Panel {
                    id: id.clone(),
                    title: p["title"].as_str().unwrap_or("").to_string(),
                    html: String::new(),
                    roots,
                    queued: Vec::new(),
                    #[cfg(any(windows, target_os = "macos"))]
                    view: None,
                });
                self.show_tab(super::Tab::Web(id), false);
            }
            "webviewHtml" => {
                let html = p["html"].as_str().unwrap_or("").to_string();
                if let Some(w) = self.webviews.panels.iter_mut().find(|w| w.id == id) {
                    #[cfg(any(windows, target_os = "macos"))]
                    if let Some(v) = &w.view {
                        let _ = v.load_html(&html);
                    }
                    w.html = html;
                }
            }
            "webviewPost" => {
                let script = post_script(&p["msg"]);
                if let Some(w) = self.webviews.panels.iter_mut().find(|w| w.id == id) {
                    #[cfg(any(windows, target_os = "macos"))]
                    if let Some(v) = &w.view {
                        let _ = v.evaluate_script(&script);
                        return;
                    }
                    w.queued.push(script);
                }
            }
            "webviewTitle" => {
                if let Some(w) = self.webviews.panels.iter_mut().find(|w| w.id == id) {
                    w.title = p["title"].as_str().unwrap_or("").to_string();
                }
            }
            "webviewReveal" => self.show_tab(super::Tab::Web(id), false),
            "webviewDispose" => {
                self.webviews.panels.retain(|w| w.id != id);
                self.close_web_tabs(&id);
            }
            _ => {}
        }
    }

    fn close_web_tabs(&mut self, id: &str) {
        let tab = super::Tab::Web(id.to_string());
        while let Some((gi, ti)) = self.groups.iter().enumerate().find_map(|(gi, g)| g.tabs.iter().position(|t| *t == tab).map(|ti| (gi, ti))) {
            self.close_tab(gi, ti, true);
        }
    }

    /// Draws a panel's tab: the web view goes over `body` after the frame.
    pub fn webview_tab(&mut self, ui: &mut egui::Ui, body: egui::Rect, id: &str) {
        let pal = self.pal.clone();
        ui.painter().rect_filled(body, 0.0, pal.editor_bg);
        if !SUPPORTED {
            ui.painter().text(
                body.center(),
                egui::Align2::CENTER_CENTER,
                "Painéis web de extensões ainda não funcionam no Linux.",
                egui::FontId::proportional(14.0),
                pal.desc,
            );
            return;
        }
        self.webviews.shown.push((id.to_string(), body));
    }

    /// After the frame: places each web view over its tab, hides the rest (and all of them while
    /// a menu, dialog or picker is open, since the web view would cover it), and forwards what
    /// pages sent.
    pub fn webview_sync(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let _ = frame;
        // Panels whose tab was closed in the editor are closed for the extension too.
        let open: Vec<String> =
            self.groups.iter().flat_map(|g| g.tabs.iter()).filter_map(|t| if let super::Tab::Web(id) = t { Some(id.clone()) } else { None }).collect();
        let gone: Vec<String> = self.webviews.panels.iter().filter(|w| !open.contains(&w.id)).map(|w| w.id.clone()).collect();
        for id in gone {
            self.webviews.panels.retain(|w| w.id != id);
            self.ext_notify("webviewClosed", json!({ "id": id }));
        }
        let msgs: Vec<(String, String)> = self.webviews.rx.try_iter().collect();
        for (id, body) in msgs {
            let msg: Value = serde_json::from_str(&body).unwrap_or(Value::String(body));
            self.ext_notify("webviewMessage", json!({ "id": id, "msg": msg }));
        }
        let covered = self.quick.is_some() || self.dialog.is_some() || ctx.memory(|m| m.any_popup_open());
        let shown = std::mem::take(&mut self.webviews.shown);
        #[cfg(any(windows, target_os = "macos"))]
        {
            let zoom = ctx.zoom_factor();
            let theme = self.webview_theme_script();
            let mut errors = Vec::new();
            for w in &mut self.webviews.panels {
                let area = shown.iter().find(|(id, _)| *id == w.id).map(|(_, r)| *r).filter(|_| !covered);
                let Some(r) = area else {
                    if let Some(v) = &w.view {
                        let _ = v.set_visible(false);
                    }
                    continue;
                };
                let bounds = wry::Rect {
                    position: wry::dpi::LogicalPosition::new(r.min.x * zoom, r.min.y * zoom).into(),
                    size: wry::dpi::LogicalSize::new(r.width() * zoom, r.height() * zoom).into(),
                };
                if w.view.is_none() {
                    let tx = self.webviews.tx.clone();
                    let id = w.id.clone();
                    let roots = w.roots.clone();
                    let built = wry::WebViewBuilder::new()
                        .with_bounds(bounds)
                        .with_initialization_script(format!("{ACQUIRE_API}\n{theme}"))
                        .with_ipc_handler(move |req: wry::http::Request<String>| {
                            let _ = tx.send((id.clone(), req.body().clone()));
                        })
                        .with_custom_protocol("rustide".into(), move |_, req| {
                            let resp = wry::http::Response::builder();
                            match allowed_file(req.uri().path(), &roots).and_then(|p| std::fs::read(&p).ok().map(|b| (mime(&p), b))) {
                                Some((m, bytes)) => resp.header("Content-Type", m).body(std::borrow::Cow::Owned(bytes)).unwrap(),
                                None => resp.status(404).body(std::borrow::Cow::Borrowed(&b""[..])).unwrap(),
                            }
                        })
                        .with_html(w.html.clone())
                        .build_as_child(frame);
                    match built {
                        Ok(v) => {
                            for s in w.queued.drain(..) {
                                let _ = v.evaluate_script(&s);
                            }
                            w.view = Some(v);
                        }
                        Err(e) => {
                            errors.push(crate::tf!("Não deu para abrir o painel web: {e}", "Couldn't open the web panel: {e}"));
                            continue;
                        }
                    }
                }
                if let Some(v) = &w.view {
                    let _ = v.set_bounds(bounds);
                    let _ = v.set_visible(true);
                }
            }
            for e in errors {
                self.log("Extensões", &e);
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        let _ = (covered, shown);
    }

    /// CSS variables pages built for VS Code read (`--vscode-*`), from the current theme.
    fn webview_theme_script(&self) -> String {
        let c = |c: egui::Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
        let p = &self.pal;
        let vars = [
            ("--vscode-editor-background", c(p.editor_bg)),
            ("--vscode-editor-foreground", c(p.editor_fg)),
            ("--vscode-foreground", c(p.fg)),
            ("--vscode-descriptionForeground", c(p.desc)),
            ("--vscode-button-background", c(p.accent)),
            ("--vscode-button-foreground", "#ffffff".into()),
            ("--vscode-focusBorder", c(p.accent)),
            ("--vscode-input-background", c(p.surface)),
            ("--vscode-input-foreground", c(p.fg)),
            ("--vscode-panel-border", c(p.card_border)),
            ("--vscode-font-family", "'Segoe UI', system-ui, sans-serif".into()),
            ("--vscode-font-size", "13px".into()),
            ("--vscode-editor-font-family", "Consolas, monospace".into()),
        ];
        let css: String = vars.iter().map(|(k, v)| format!("{k}: {v}; ")).collect();
        let kind = if p.dark { "vscode-dark" } else { "vscode-light" };
        format!(
            "document.addEventListener('DOMContentLoaded', () => {{ document.documentElement.style.cssText += \"{css}\"; document.body.classList.add('{kind}'); document.body.style.background = 'var(--vscode-editor-background)'; document.body.style.color = 'var(--vscode-editor-foreground)'; document.body.style.fontFamily = 'var(--vscode-font-family)'; }});"
        )
    }
}

/// `acquireVsCodeApi()` for pages, over the web view's IPC channel.
const ACQUIRE_API: &str = r#"(function () {
  let state = undefined, given = false;
  const api = {
    postMessage: (m) => window.ipc.postMessage(JSON.stringify(m)),
    getState: () => state,
    setState: (s) => { state = s; return s; },
  };
  window.acquireVsCodeApi = () => {
    if (given) throw new Error('acquireVsCodeApi já foi chamado nesta página');
    given = true;
    return api;
  };
})();"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_and_limits_files_to_the_roots() {
        assert_eq!(percent_decode("C%3A%5Cx%20y%2Fa.js"), "C:\\x y/a.js");
        assert_eq!(percent_decode("sem%escape%"), "sem%escape%");
        let dir = std::env::temp_dir().join(format!("rustide-web-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("ext")).unwrap();
        std::fs::write(dir.join("ext").join("a.js"), "1").unwrap();
        std::fs::write(dir.join("fora.txt"), "x").unwrap();
        let enc = |p: &Path| p.to_string_lossy().bytes().map(|b| format!("%{b:02X}")).collect::<String>();
        let roots = vec![dir.join("ext")];
        assert!(allowed_file(&format!("/{}", enc(&dir.join("ext").join("a.js"))), &roots).is_some());
        assert!(allowed_file(&format!("/{}", enc(&dir.join("fora.txt"))), &roots).is_none());
        assert!(allowed_file(&format!("/{}", enc(&dir.join("ext").join("..").join("fora.txt"))), &roots).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn messages_reach_the_page_as_message_events() {
        assert_eq!(post_script(&json!({"n": 1})), "window.dispatchEvent(new MessageEvent('message', { data: {\"n\":1} }));");
    }
}
