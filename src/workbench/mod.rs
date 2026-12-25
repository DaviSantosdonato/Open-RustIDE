//! The workbench: owns every service and part (VS Code `workbench/browser/workbench.ts`,
//! `layout.ts`). Parts draw themselves in `editor_view`, `sidebar`, `panel`, `quick_input`
//! and `chrome`; commands are dispatched in `commands`. Background work (language servers,
//! debug adapters, shells, search, git, file watching) runs on other threads or processes
//! and is polled once per frame, so the UI thread never waits.

pub mod a11y;
pub mod account;
pub mod ai_edit;
pub mod ai_suggest;
pub mod ai_undo;
pub mod blame;
pub mod chat;
pub mod chat_images;
pub mod chat_view;
pub mod chrome;
pub mod commands;
pub mod containers;
pub mod debug;
pub mod diff_view;
pub mod document;
pub mod editor_view;
pub mod ext_host;
pub mod ext_more;
pub mod ext_ui;
mod file_icons_gen;
pub mod git_more;
pub mod icons;
pub mod layout;
pub mod lsp;
pub mod markdown;
pub mod marketplace;
mod media;
pub mod merge_view;
pub mod modal;
mod more;
pub mod outline;
pub mod panel;
pub mod profiles;
pub mod providers;
pub mod quick_input;
pub mod rattle;
pub mod run_more;
pub mod scm;
pub mod settings_view;
pub mod sidebar;
pub mod snippets;
pub mod ssh;
pub mod style;
pub mod sync;
pub mod testing;
#[cfg(test)]
mod ui_tests;
pub mod unicode_input;
pub mod updates;
pub mod view_map;
pub mod webview;
pub mod wsl;

use document::{detect_indentation, Document};
use eframe::egui::{self, Color32, Context, Event, Key};
use rustide_config::{paths, KeyCombo, Keybindings, Settings};
use rustide_extensions::theme::Theme;
use rustide_extensions::Extension;
use rustide_files::tree::FileTree;
use rustide_files::watcher::{Change, Watcher};
use rustide_text::Position;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use style::Palette;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tab {
    Doc(u64),
    Settings,
    Keybindings,
    Welcome,
    /// "Choose your provider", for the AI.
    Providers,
    Extension(String),
    Diff(u64),
    /// A web view panel of an extension, by its id in the host.
    Web(String),
}

pub struct Group {
    pub tabs: Vec<Tab>,
    pub active: usize,
    /// Index of the preview (italic) tab that the next preview open replaces.
    pub preview: Option<usize>,
    /// Tabs kept at the left; closing many at once leaves them.
    pub pinned: Vec<Tab>,
    /// Under the group before it, in the same column.
    pub below: bool,
    /// Share of the editor area: the width of a column is its first group's.
    pub width: f32,
    pub height: f32,
    /// Scroll and cursors of its file, while another group shows the same one.
    pub view: Option<layout::SavedView>,
}

impl Default for Group {
    fn default() -> Self {
        Group { tabs: Vec::new(), active: 0, preview: None, pinned: Vec::new(), below: false, width: 1.0, height: 1.0, view: None }
    }
}

impl Group {
    pub fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Explorer,
    Search,
    Scm,
    Debug,
    Extensions,
    Testing,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PanelView {
    Problems,
    Output,
    DebugConsole,
    Terminal,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Focus {
    Editor,
    Terminal,
    Other,
}

#[derive(Clone, Debug)]
pub enum Action {
    Run(String, Option<Value>),
    Open { path: PathBuf, pos: Option<Position>, preview: bool },
}

#[derive(Clone, Debug)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

pub struct Notification {
    pub severity: Severity,
    pub text: String,
    pub at: Instant,
    /// Dismissed with its close button; still in the list of the bell.
    pub closed: bool,
    /// Choices an extension offers; the message stays until one is picked or it is closed.
    pub buttons: Vec<String>,
    /// The extension's request waiting for that answer.
    pub reply: Option<serde_json::Value>,
}

/// Small modal inputs (new file, rename, confirm).
pub enum Dialog {
    Input { title: String, value: String, action: String, target: PathBuf },
    Confirm { title: String, detail: String, action: String, target: PathBuf },
    SaveChanges { tab_group: usize, tab_index: usize },
}

pub struct TermTab {
    pub term: rustide_terminal::Terminal,
    pub title: String,
    /// The name the person, or the task, gave it.
    pub name: Option<String>,
    pub task: Option<run_more::TaskWatch>,
    pub scroll_offset: usize,
    /// Selected text, from where the mouse went down to where it is: (line, column) positions
    /// that keep pointing at the same text while the terminal scrolls.
    pub selection: Option<((usize, usize), (usize, usize))>,
    /// Shown beside the terminal before it (split terminals).
    pub split: bool,
    /// The extension terminal this tab is (`window.createTerminal`), by the host's id.
    pub ext_id: Option<String>,
}

/// Line comment and block comment (open, close) of a language.
type CommentTokens = (Option<String>, Option<(String, String)>);

pub struct Workbench {
    pub settings: Settings,
    pub keybindings: Keybindings,
    pub theme: Theme,
    pub pal: Palette,
    pub extensions: Vec<Extension>,
    /// Languages and grammars of the VS Code installed here, read apart after the window opens.
    pub base_languages: Vec<Extension>,
    base_rx: Option<std::sync::mpsc::Receiver<Vec<Extension>>>,
    pub folder: Option<PathBuf>,
    pub tree: Option<FileTree>,
    watcher: Option<Watcher>,
    pub docs: BTreeMap<u64, Document>,
    next_doc: u64,
    pub groups: Vec<Group>,
    pub active_group: usize,
    /// The group whose scroll and cursors the documents have now.
    pub shown_group: usize,
    pub closed: Vec<PathBuf>,
    pub sidebar_visible: bool,
    /// The activity bar and side bar of this frame, outlined together as one card.
    pub side_card: Option<egui::Rect>,
    pub chat: chat::Chat,
    pub suggest: ai_suggest::Suggest,
    pub inline_edit: Option<ai_edit::Edit>,
    pub providers: providers::Page,
    pub view: View,
    pub sidebar_width: f32,
    pub panel_visible: bool,
    pub panel_view: PanelView,
    pub panel_height: f32,
    pub panel_maximized: bool,
    pub quick: Option<quick_input::QuickInput>,
    pub modal: modal::Modal,
    pub find: editor_view::FindState,
    pub search: sidebar::SearchState,
    pub scm: scm::ScmState,
    pub lsp: lsp::LspManager,
    pub debug: debug::DebugState,
    pub testing: testing::Testing,
    shot_wait_tests: Option<Instant>,
    pub terminals: Vec<TermTab>,
    pub active_terminal: usize,
    pub output: Vec<(String, String)>,
    pub output_channel: String,
    pub notifications: Vec<Notification>,
    pub actions: Vec<Action>,
    chord: Vec<KeyCombo>,
    pub focus: Focus,
    pub completion: Option<editor_view::Completion>,
    pub hover: Option<editor_view::Hover>,
    /// Actions from the last code action request, picked by index.
    pub code_actions: Vec<rustide_lsp::CodeAction>,
    /// Actions available on the cursor line, shown as a light bulb in the gutter.
    pub lightbulb: Option<Lightbulb>,
    bulb_asked: Option<(u64, usize, u64)>,
    bulb_since: Option<((u64, usize, u64), Instant)>,
    /// Where a rename was asked (doc, position) and the edits waiting for confirmation.
    pub rename_at: Option<(u64, Position)>,
    pub pending_rename: Vec<(PathBuf, Vec<rustide_lsp::TextEdit>)>,
    pub pending_file_renames: Vec<(PathBuf, PathBuf)>,
    /// Lines `(file, line)` and file renames `(-1, index)` unmarked in the rename preview.
    pub rename_skip: std::collections::BTreeSet<(i64, usize)>,
    pub diffs: std::collections::HashMap<u64, diff_view::DiffTab>,
    pub ext_host: Option<ext_host::ExtHost>,
    pub ext_host_tried: bool,
    /// Extensions whose code the process was started with.
    pub ext_running: Vec<String>,
    pub blame_rx: Option<std::sync::mpsc::Receiver<blame::BlameResult>>,
    pub market: marketplace::Market,
    pub updater: updates::Updater,
    pub rattle: rattle::Checker,
    pub webviews: webview::Webviews,
    pub snippet_cache: std::collections::HashMap<String, Vec<rustide_lsp::CompletionItem>>,
    /// Diagnostics per file and source (a language server, an extension).
    pub diag_sources: std::collections::HashMap<PathBuf, std::collections::BTreeMap<String, Vec<rustide_lsp::Diagnostic>>>,
    /// Signature help shown while typing a call: (doc, line, help).
    pub signature: Option<(u64, usize, rustide_lsp::SignatureHelp)>,
    pub hover_probe: Option<(u64, Position, Instant, egui::Pos2)>,
    pub dialog: Option<Dialog>,
    pub explorer_selected: Option<PathBuf>,
    pub screenshot: Option<PathBuf>,
    shot_wait_lsp: Option<Instant>,
    /// `acoes` / `renomear` scenes: (start, stage, scene) once the language server is ready.
    shot_wait_code: Option<(Instant, u8, &'static str)>,
    shot_wait_debug: Option<Instant>,
    /// `extensoes` scene: when it started and whether the extension's command already ran.
    shot_wait_ext: Option<(Instant, Option<Instant>)>,
    /// Screenshot scene `arvore`: waits until extension trees have their rows.
    shot_wait_tree: Option<Instant>,
    /// Screenshot scene `painel`: waits for a web view's message round trip.
    shot_wait_web: Option<Instant>,
    shot_web_logged: bool,
    /// `loja` scene: waits for the registry's search results (it installs nothing).
    shot_wait_market: Option<Instant>,
    frame: u64,
    shot_requested: bool,
    pub font_size: f32,
    pub line_height: f32,
    pub char_width: f32,
    pub zoom_level: f32,
    pub last_activity: Instant,
    pub settings_query: String,
    pub keybindings_query: String,
    pub ext_query: String,
    pub selected_extension: Option<String>,
    pub status_message: Option<(String, Instant)>,
    pub symbols: Vec<rustide_lsp::Symbol>,
    fonts_loaded: bool,
    last_title: String,
    pub editor_focus_request: bool,
    last_autosave_check: Instant,
    pub pending_settings_apply: bool,
    /// Theme forced by a `--scene`, so screenshots of it survive the first settings pass.
    scene_theme: Option<String>,
    /// Where Go Back / Go Forward lead: (file, cursor) pairs, most recent last.
    pub nav_back: Vec<(PathBuf, Position)>,
    pub nav_fwd: Vec<(PathBuf, Position)>,
    nav_moving: bool,
    pub cursor_screen: Option<egui::Pos2>,
    pub symbols_doc: Option<u64>,
    pub symbols_picker_pending: bool,
    /// The window has no system frame: the title bar draws the buttons and moves the window.
    pub custom_frame: bool,
    /// When to ask for suggestions after typing (`editor.quickSuggestionsDelay`).
    pub suggest_due: Option<(u64, Instant)>,
    /// Zen mode: only the editor, full screen.
    pub zen: bool,
    /// Folders opened before, most recent first.
    pub recent: Vec<PathBuf>,
    /// What was asked of WSL.
    pub wsl_rx: Option<std::sync::mpsc::Receiver<wsl::Found>>,
    pub ssh: ssh::Remote,
    pub containers: containers::Containers,
    pub sync: sync::Sync,
    pub problems: BTreeMap<PathBuf, Vec<rustide_lsp::Diagnostic>>,
    /// Open sections of the Extensions view: installed, popular, search results.
    pub ext_sections: [bool; 3],
    pub history_open: bool,
    /// Section of the settings editor being shown; empty for all.
    pub settings_group: String,
    /// Tab of the extension page: details or features.
    pub ext_features: bool,
    pub explorer_open_editors: bool,
    pub explorer_outline: bool,
    pub explorer_timeline: bool,
    /// Built-in outline of a document: (doc id, version, items).
    outline_cache: (u64, u64, Vec<outline::Item>),
    /// Commits of the active file: (file, newest repo commit when read, commits).
    timeline_cache: (Option<PathBuf>, String, Vec<rustide_git::Commit>),
    pub terminal_focus_request: bool,
    pub file_undo: Vec<rustide_files::ops::FileOp>,
    pub more: more::More,
    pub ext_more: ext_more::ExtMore,
    pub run: run_more::Run,
}

pub struct Lightbulb {
    pub doc: u64,
    pub line: usize,
    pub version: u64,
    pub actions: Vec<rustide_lsp::CodeAction>,
}

/// Defaults, then what extensions contribute, then the person's `keybindings.json`.
fn load_keybindings(extensions: &[rustide_extensions::Extension]) -> Keybindings {
    let mut k = Keybindings::load(&paths::user_keybindings_file());
    for e in extensions {
        k.add_contributed(&e.keybindings);
    }
    k
}

impl Workbench {
    pub fn new(ctx: &Context, folder: Option<PathBuf>, files: Vec<PathBuf>, shot: Option<(PathBuf, String)>) -> Workbench {
        crate::timing_mark("workbench_new");
        let (screenshot, scene) = match shot {
            Some((p, s)) => (Some(p), s),
            None => (None, String::new()),
        };
        let settings = Settings::load(folder.as_deref());
        let extensions = rustide_extensions::scan(&rustide_extensions::default_dirs());
        let keybindings = load_keybindings(&extensions);
        let theme = Theme::default_dark();
        let pal = Palette::from_theme(&theme);
        let mut wb = Workbench {
            settings,
            keybindings,
            theme,
            pal,
            extensions,
            base_languages: Vec::new(),
            base_rx: None,
            folder: None,
            tree: None,
            watcher: None,
            docs: BTreeMap::new(),
            next_doc: 1,
            groups: vec![Group::default()],
            active_group: 0,
            shown_group: 0,
            closed: Vec::new(),
            sidebar_visible: true,
            side_card: None,
            chat: chat::Chat::new(ctx),
            suggest: Default::default(),
            more: Default::default(),
            ext_more: Default::default(),
            run: Default::default(),
            inline_edit: None,
            providers: Default::default(),
            view: View::Explorer,
            sidebar_width: 320.0,
            panel_visible: false,
            panel_view: PanelView::Terminal,
            panel_height: 250.0,
            panel_maximized: false,
            quick: None,
            find: Default::default(),
            search: Default::default(),
            scm: Default::default(),
            lsp: Default::default(),
            debug: Default::default(),
            testing: Default::default(),
            shot_wait_tests: None,
            terminals: Vec::new(),
            active_terminal: 0,
            output: Vec::new(),
            output_channel: "Open RustIDE".into(),
            notifications: Vec::new(),
            actions: Vec::new(),
            chord: Vec::new(),
            focus: Focus::Editor,
            completion: None,
            hover: None,
            hover_probe: None,
            dialog: None,
            explorer_selected: None,
            screenshot,
            shot_wait_lsp: None,
            shot_wait_code: None,
            shot_wait_debug: None,
            shot_wait_ext: None,
            shot_wait_tree: None,
            shot_wait_web: None,
            shot_web_logged: false,
            shot_wait_market: None,
            frame: 0,
            shot_requested: false,
            font_size: 14.0,
            line_height: 19.0,
            char_width: 8.0,
            zoom_level: 0.0,
            last_activity: Instant::now(),
            settings_query: String::new(),
            keybindings_query: String::new(),
            ext_query: String::new(),
            selected_extension: None,
            status_message: None,
            symbols: Vec::new(),
            fonts_loaded: false,
            last_title: String::new(),
            editor_focus_request: false,
            last_autosave_check: Instant::now(),
            pending_settings_apply: false,
            scene_theme: None,
            nav_back: Vec::new(),
            nav_fwd: Vec::new(),
            nav_moving: false,
            cursor_screen: None,
            code_actions: Vec::new(),
            diffs: std::collections::HashMap::new(),
            ext_host: None,
            ext_host_tried: false,
            ext_running: Vec::new(),
            blame_rx: None,
            market: Default::default(),
            updater: Default::default(),
            rattle: Default::default(),
            webviews: Default::default(),
            lightbulb: None,
            bulb_asked: None,
            bulb_since: None,
            rename_at: None,
            pending_rename: Vec::new(),
            pending_file_renames: Vec::new(),
            rename_skip: Default::default(),
            snippet_cache: Default::default(),
            diag_sources: Default::default(),
            signature: None,
            symbols_doc: None,
            symbols_picker_pending: false,
            custom_frame: false,
            suggest_due: None,
            zen: false,
            recent: recent_folders(),
            wsl_rx: None,
            ssh: ssh::Remote::start(ctx),
            containers: Default::default(),
            sync: Default::default(),
            problems: BTreeMap::new(),
            ext_sections: [true; 3],
            history_open: true,
            settings_group: String::new(),
            modal: Default::default(),
            ext_features: false,
            explorer_open_editors: false,
            explorer_outline: false,
            explorer_timeline: false,
            outline_cache: (0, u64::MAX, Vec::new()),
            timeline_cache: (None, String::new(), Vec::new()),
            terminal_focus_request: false,
            file_undo: Vec::new(),
        };
        wb.log("Open RustIDE", &format!("Open RustIDE {} iniciado; {} extensões lidas", env!("CARGO_PKG_VERSION"), wb.extensions.len()));
        wb.publish_grammars();
        let (tx, rx) = std::sync::mpsc::channel();
        let again = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(rustide_extensions::vscode_languages());
            again.request_repaint();
        });
        wb.base_rx = Some(rx);
        for e in wb.settings.errors() {
            wb.notify(Severity::Error, &e);
        }
        for e in wb.keybindings.errors.clone() {
            wb.notify(Severity::Error, &e);
        }
        wb.apply_settings(ctx);
        let restored = if wb.screenshot.is_none() && folder.is_none() && files.is_empty() { wb.restore_session() } else { false };
        if let Some(f) = folder {
            wb.open_folder(f);
        }
        for f in files {
            wb.open_path(&f, None, false);
        }
        if wb.screenshot.is_some() {
            wb.prepare_screenshot_scene(&scene);
        }
        if !restored && scene != "vazio" && wb.groups[0].tabs.is_empty() && wb.settings.string("workbench.startupEditor") != "none" {
            wb.groups[0].tabs.push(Tab::Welcome);
        }
        wb
    }

    /// The scene the `--screenshot` check captures. Every scene shows Open RustIDE's own
    /// source, so prints never carry anyone's files: `editor` (default), `boas-vindas`,
    /// `busca`, `git`, `paleta`, `configuracoes`, `chat`, `editar`, `provedores` and `claro` (the editor in the light theme).
    fn prepare_screenshot_scene(&mut self, scene: &str) {
        if scene == "boas-vindas" {
            return;
        }
        if scene == "depurar" {
            // A small Python program stopped at a breakpoint (needs debugpy installed).
            let dir = std::env::temp_dir().join("open-rustide-depurar");
            let _ = std::fs::create_dir_all(&dir);
            let file = dir.join("contas.py");
            let src = "def media(valores):\n    total = sum(valores)\n    quantidade = len(valores)\n    return total / quantidade\n\n\nnotas = [7.5, 9.0, 6.0, 8.5]\nresultado = media(notas)\nprint(f\"Média: {resultado:.2f}\")\n";
            let _ = std::fs::write(&file, src);
            self.open_folder(dir);
            self.open_path(&file, None, false);
            self.debug.breakpoints.entry(file).or_default().insert(3);
            self.view = View::Debug;
            self.panel_visible = true;
            self.panel_view = PanelView::DebugConsole;
            self.panel_height = 170.0;
            self.actions.push(Action::Run("workbench.action.debug.start".into(), None));
            self.shot_wait_debug = Some(Instant::now());
            return;
        }
        if scene.starts_with("sincronizar") {
            self.sync_scene(scene);
            return;
        }
        if scene == "conteiner" || scene == "conteiner-pergunta" {
            self.container_scene(scene == "conteiner-pergunta");
            return;
        }
        if scene == "ssh" || scene == "ssh-conflito" {
            self.ssh_scene(scene == "ssh-conflito");
            return;
        }
        if scene == "testes" {
            // A small Rust project with one test that fails, run for real.
            let dir = std::env::temp_dir().join("open-rustide-testes");
            let _ = std::fs::create_dir_all(dir.join("src"));
            let _ = std::fs::create_dir_all(dir.join("tests"));
            let _ = std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"loja\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n");
            let src = "/// O total de uma compra, com desconto em porcentagem.\npub fn total(precos: &[f64], desconto: f64) -> f64 {\n    let soma: f64 = precos.iter().sum();\n    soma - desconto\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn soma_os_precos() {\n        assert_eq!(total(&[10.0, 5.5], 0.0), 15.5);\n    }\n\n    #[test]\n    fn carrinho_vazio() {\n        assert_eq!(total(&[], 0.0), 0.0);\n    }\n\n    #[test]\n    fn desconto_de_dez_por_cento() {\n        assert_eq!(total(&[200.0], 10.0), 180.0);\n    }\n}\n";
            let _ = std::fs::write(dir.join("src").join("lib.rs"), src);
            let _ = std::fs::write(dir.join("tests").join("compra.rs"), "#[test]\nfn compra_simples() {\n    assert_eq!(loja::total(&[1.0, 2.0], 0.0), 3.0);\n}\n\n#[test]\n#[ignore = \"lento\"]\nfn mil_compras() {}\n");
            self.open_folder(dir.clone());
            self.open_path(&self.folder.clone().unwrap_or(dir).join("src").join("lib.rs"), None, false);
            self.view = View::Testing;
            self.panel_visible = false;
            self.shot_wait_tests = Some(Instant::now());
            return;
        }
        let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        if self.folder.is_none() && here.join("src").exists() {
            self.open_folder(here.clone());
            let main = here.join("src").join("workbench").join("document.rs");
            if let Some(t) = self.tree.as_mut() {
                t.reveal(&main);
            }
            self.open_path(&here.join("Cargo.toml"), None, false);
            self.open_path(&main, Some(Position::new(60, 8)), false);
        }
        self.panel_visible = true;
        self.panel_view = PanelView::Problems;
        self.panel_height = 190.0;
        match scene {
            "busca" => {
                self.view = View::Search;
                self.search.query.pattern = "Workbench".into();
            }
            "git" => self.view = View::Scm,
            "paleta" => self.open_quick(">"),
            // Blocks folded, long lines wrapped, more tabs than fit, and the black theme.
            "dobra" => {
                self.scene_theme = Some("Open World Meia-noite".into());
                for f in ["chrome", "commands", "debug", "icons", "lsp", "panel", "quick_input", "sidebar", "style", "document"] {
                    self.open_path(&here.join("src").join("workbench").join(format!("{f}.rs")), None, false);
                }
                self.new_terminal(None);
                if let Some(d) = self.active_doc() {
                    d.wrap = Some(true);
                    let first: Vec<usize> = super::workbench::view_map::all_folds(&d.ed.model, d.ed.options.tab_size).into_iter().take(3).collect();
                    for l in first {
                        d.toggle_fold(l);
                    }
                }
            }
            // Editors split both ways and two terminals side by side.
            "dividido" => {
                self.split_group(false);
                self.open_path(&here.join("extension-host").join("host.js"), Some(Position::new(170, 0)), false);
                self.split_group(true);
                self.open_path(&here.join(".github").join("workflows").join("ci.yml"), None, false);
                self.new_terminal(None);
                self.split_terminal();
            }
            "simbolos" => self.open_quick("@"),
            "projeto" => self.open_quick("#document"),
            "espiar" => {
                let at = |f: &str, line| rustide_lsp::Location {
                    path: here.join("src").join("workbench").join(f),
                    range: rustide_lsp::Range { start: (line, 4), end: (line, 20) },
                };
                self.open_peek(vec![at("view_map.rs", 40), at("more.rs", 90)]);
            }
            // A merge with a conflict, what extensions bring to the text and the terminal's search.
            "conflito" => {
                let dir = std::env::temp_dir().join("open-rustide-conflito");
                let _ = std::fs::create_dir_all(&dir);
                let file = dir.join("contas.rs");
                let src = "/// Soma os valores.\nfn total(valores: &[f64]) -> f64 {\n<<<<<<< HEAD\n    valores.iter().sum()\n=======\n    valores.iter().copied().fold(0.0, |a, b| a + b)\n>>>>>>> outra\n}\n\n#[test]\nfn soma() {\n    assert_eq!(total(&[1.0, 2.0]), 3.0);\n}\n";
                let _ = std::fs::write(&file, src);
                let _ = std::fs::write(dir.join("notas.txt"), "notas\n");
                self.open_folder(dir.clone());
                self.open_path(&dir.join("notas.txt"), None, false);
                self.actions.push(Action::Run("workbench.action.pinEditor".into(), None));
                self.open_path(&file, None, false);
                self.view = View::Scm;
                self.new_terminal(None);
                self.actions.push(Action::Run("workbench.action.terminal.focusFind".into(), None));
            }
            // The same two branches of a small shop, merged by the real git.
            "mesclar" => {
                let dir = std::env::temp_dir().join("open-rustide-mesclar");
                let _ = std::fs::remove_dir_all(&dir);
                let _ = std::fs::create_dir_all(&dir);
                let Some(git) = rustide_rpc::which("git") else { return };
                let run = |args: &[&str]| {
                    let who = ["-c", "user.name=Ana", "-c", "user.email=ana@example.invalid", "-c", "core.autocrlf=false", "-c", "commit.gpgsign=false"];
                    let _ = std::process::Command::new(&git).current_dir(&dir).args(who).args(args).output();
                };
                let file = |head: &str, total: &str, frete: &str| {
                    format!("//! As contas da loja.\n{head}\n/// O total de uma compra.\npub fn total(precos: &[f64], desconto: f64) -> f64 {{\n    let soma: f64 = precos.iter().sum();\n{total}}}\n\n/// O frete, pelo peso em quilos.\npub fn frete(peso: f64) -> f64 {{\n{frete}}}\n\npub fn parcela(total: f64, vezes: u32) -> f64 {{\n    total / vezes as f64\n}}\n")
                };
                let save = |text: String| {
                    let _ = std::fs::write(dir.join("loja.rs"), text);
                };
                run(&["init", "-q", "-b", "main"]);
                save(file("", "    soma - desconto\n", "    peso * 2.5\n"));
                run(&["add", "."]);
                run(&["commit", "-qm", "Loja"]);
                run(&["checkout", "-qb", "promocao"]);
                save(file(
                    "\nconst FRETE_GRATIS: f64 = 1.0;\n",
                    "    let desconto = desconto.clamp(0.0, 100.0);\n    soma - soma * desconto / 100.0\n",
                    "    if peso <= FRETE_GRATIS {\n        return 0.0;\n    }\n    peso * 2.5\n",
                ));
                run(&["commit", "-qam", "Desconto em porcentagem"]);
                run(&["checkout", "-q", "main"]);
                save(file("", "    (soma - desconto).max(0.0)\n", "    5.0 + peso * 2.0\n"));
                run(&["commit", "-qam", "Total nunca negativo"]);
                run(&["merge", "promocao"]);
                self.groups[0].tabs.clear();
                self.open_folder(dir.clone());
                let file = self.folder.clone().unwrap_or(dir).join("loja.rs");
                self.view = View::Scm;
                self.panel_visible = false;
                self.actions.push(Action::Run("git.openMergeEditor".into(), Some(json!({ "path": file }))));
                self.actions.push(Action::Run("merge.toggleActiveConflictInput2".into(), None));
                self.actions.push(Action::Run("merge.goToNextUnhandledConflict".into(), None));
            }
            "configuracoes" => self.show_tab(Tab::Settings, false),
            "atalhos" => self.show_tab(Tab::Keybindings, false),
            "vazio" => {
                self.groups[0].tabs.clear();
                self.panel_visible = false;
            }
            "provedor" => {
                self.panel_visible = false;
                self.providers.show_example();
                let models = [("anthropic/claude-opus-5.6", "Claude Opus 5.6"), ("openai/gpt-5.6", "GPT-5.6"), ("google/gemini-3-pro", "Gemini 3 Pro")];
                let list = models.map(|(id, name)| rustide_ai::Model { id: id.into(), name: name.into(), detail: id.into() });
                self.chat.load();
                self.chat.prefs.models.insert("openrouter".into(), list.into());
                self.chat.prefs.model.insert("openrouter".into(), models[0].0.into());
                self.providers.open = rustide_ai::Provider::from_id("openrouter");
                self.show_tab(Tab::Providers, false);
            }
            "conta" => {
                self.panel_visible = false;
                self.providers.show_example();
                self.providers.open = rustide_ai::Provider::from_id("openworld");
                self.providers.account.show_example();
                self.show_tab(Tab::Providers, false);
            }
            "planos" | "conta-plano" => {
                self.panel_visible = false;
                self.chat.load();
                self.providers.show_example();
                self.providers.open = rustide_ai::Provider::from_id("openworld");
                self.providers.keys.insert("openworld", rustide_ai::keys::From::Vault);
                self.chat.prefs.subs = self.providers.account.show_plans_example();
                self.providers.account.plans = scene == "planos";
                self.show_tab(Tab::Providers, false);
            }
            "editar" => {
                self.panel_visible = false;
                self.chat.show_example_end(here.join("src").join("workbench").join("document.rs"));
                self.edit_example("    /// Profundidade dos colchetes no começo de cada linha.\n    pub bracket_depths: (u64, Vec<u32>),");
            }
            "provedores" => {
                self.panel_visible = false;
                self.providers.show_example();
                self.show_tab(Tab::Providers, false);
            }
            "claro" => self.scene_theme = Some("Light 2026".into()),
            "editor" => {}
            "painel" => {
                self.panel_visible = false;
                self.shot_wait_web = Some(Instant::now());
            }
            "arvore" => {
                self.explorer_open_editors = false;
                self.explorer_outline = false;
                self.panel_visible = false;
                self.shot_wait_tree = Some(Instant::now());
            }
            "diff" => {
                self.view = View::Scm;
                let p = here.join("src").join("workbench").join("commands.rs");
                self.actions.push(Action::Run("git.openChange".into(), Some(serde_json::json!({ "path": p.to_string_lossy() }))));
            }
            // Waits for the language server's inlay hints before the shot (up to 3 minutes).
            "lsp" => self.shot_wait_lsp = Some(Instant::now()),
            // The open project's tests, run in the terminal.
            "terminal" => {
                self.run_in_terminal("cargo test -q", None);
                self.shot_wait_lsp = Some(Instant::now());
            }
            "rattle" => {
                let ex = here.join("docs").join("exemplos").join("rattle");
                self.open_folder(ex.clone());
                let main = ex.join("contador").join("src").join("main.rt");
                if let Some(t) = self.tree.as_mut() {
                    t.reveal(&main);
                }
                self.open_path(&ex.join("contador").join("specs").join("Lib.antt"), None, false);
                self.open_path(&main, Some(Position::new(18, 4)), false);
                self.panel_visible = false;
            }
            "acoes" | "renomear" => {
                // On the `n` of `let n: usize = line.chars()...` in detect_indentation.
                if let Some(id) = self.active_doc_id() {
                    if let Some(d) = self.docs.get_mut(&id) {
                        d.ed.set_cursor(Position::new(63, 12), false);
                    }
                }
                self.shot_wait_code = Some((Instant::now(), 0, if scene == "acoes" { "acoes" } else { "renomear" }));
            }
            "loja" => {
                self.view = View::Extensions;
                self.ext_query = "prettier".into();
                self.panel_visible = false;
                self.show_tab(Tab::Extension("esbenp.prettier-vscode".into()), false);
                self.shot_wait_market = Some(Instant::now());
            }
            "localizar" => {
                self.panel_visible = false;
                self.actions.push(Action::Run("editor.action.startFindReplaceAction".into(), None));
                self.find.opts.query = "folder".into();
            }
            "chat" => {
                self.panel_visible = false;
                self.chat.show_example();
                if let Some((id, d)) = self.active_doc_id().and_then(|id| Some((id, self.docs.get_mut(&id)?))) {
                    let (v, at) = (d.version(), Position::new(60, 8));
                    let line = d.ed.model.line_len_chars(at.line);
                    let at = Position::new(at.line, line);
                    d.ed.set_cursor(at, false);
                    let text = " // sugestão\n    pub exemplo: usize,\n    pub outro: bool,".into();
                    self.suggest.ghost = Some(ai_suggest::Ghost { doc: id, version: v, at, text });
                }
            }
            // Waits for an extension to register a command, runs it, and shows its output.
            "extensoes" => {
                self.panel_visible = true;
                self.panel_view = PanelView::Output;
                self.output_channel = crate::i18n::t("Extensões").into();
                self.panel_height = 190.0;
                self.shot_wait_ext = Some((Instant::now(), None));
                if let Some(e) = ext_host::runnable(self).first() {
                    self.view = View::Extensions;
                    self.show_tab(Tab::Extension(e.id.clone()), false);
                }
            }
            _ => {}
        }
    }

    // ----- logging & notifications ---------------------------------------------------------

    pub fn log(&mut self, channel: &str, text: &str) {
        for l in text.lines() {
            self.output.push((channel.to_string(), l.to_string()));
        }
        if self.output.len() > 20_000 {
            self.output.drain(0..5_000);
        }
    }

    pub fn notify(&mut self, severity: Severity, text: &str) {
        self.log("Open RustIDE", text);
        self.notifications.push(Notification { severity, text: text.to_string(), at: Instant::now(), closed: false, buttons: Vec::new(), reply: None });
        if self.notifications.len() > 50 {
            let old = self.notifications.remove(0);
            self.answer_message(old.reply, None);
        }
    }

    /// Shows what the disk has now in an open file without changes of its own.
    pub fn reload_from_disk(&mut self, p: &Path) {
        let Some(d) = self.find_doc_by_path(p).and_then(|id| self.docs.get_mut(&id)) else { return };
        let disk = document::mtime(p);
        if !d.is_dirty() && disk != d.disk_mtime {
            if let Ok((text, _)) = rustide_files::read_text(p) {
                if text.replace("\r\n", "\n") != d.ed.model.text() {
                    d.ed.set_text(&text);
                    d.ed.model.mark_saved();
                }
            }
            d.disk_mtime = disk;
        }
    }

    pub fn status(&mut self, text: &str) {
        self.status_message = Some((crate::i18n::tr(text), Instant::now()));
    }

    // ----- settings & theme ----------------------------------------------------------------

    pub fn apply_settings(&mut self, ctx: &Context) {
        crate::i18n::set_english(self.settings.string("workbench.language") == "en");
        self.ext_settings_changed();
        // Another set of extensions to run: the process starts again with them.
        let run: Vec<String> = ext_host::runnable(self).into_iter().map(|e| e.id).collect();
        if self.ext_host_tried && run != self.ext_running {
            self.restart_ext_host();
        }
        let theme_name = self.scene_theme.clone().unwrap_or_else(|| self.settings.string("workbench.colorTheme"));
        self.set_theme(&theme_name);
        icons::set_file_icons(&self.settings.string("workbench.iconTheme"));
        self.font_size = self.settings.f32("editor.fontSize", 14.0).clamp(6.0, 100.0);
        self.line_height = self.settings.line_height(self.font_size);
        self.zoom_level = self.settings.f32("window.zoomLevel", 0.0);
        ctx.set_zoom_factor(1.2f32.powf(self.zoom_level));
        self.load_fonts(ctx);
        let ids: Vec<u64> = self.docs.keys().copied().collect();
        for id in ids {
            self.apply_editor_options(id);
        }
        if let Some(t) = &mut self.tree {
            t.exclude = rustide_files::glob::GlobSet::from_map(&self.settings.get("files.exclude"));
            t.refresh();
        }
    }

    /// The side bar and the activity bar are on the right (`workbench.sideBar.location`).
    pub fn side_bar_right(&self) -> bool {
        self.settings.string("workbench.sideBar.location") == "right"
    }

    pub fn apply_editor_options(&mut self, id: u64) {
        let Some(d) = self.docs.get_mut(&id) else { return };
        let lang = Some(d.language.as_str());
        let s = &self.settings;
        let o = &mut d.ed.options;
        o.tab_size = s.usize_for("editor.tabSize", lang, 4).clamp(1, 100);
        o.insert_spaces = s.bool_for("editor.insertSpaces", lang, true);
        o.word_separators = s.get_for("editor.wordSeparators", lang).as_str().unwrap_or(rustide_text::word::DEFAULT_WORD_SEPARATORS).to_string();
        o.auto_closing_brackets = s.get_for("editor.autoClosingBrackets", lang).as_str() != Some("never");
        o.empty_selection_clipboard = s.bool_for("editor.emptySelectionClipboard", lang, true);
        if s.bool_for("editor.detectIndentation", lang, true) {
            if let Some((size, spaces)) = detect_indentation(&d.ed.model.text()) {
                o.tab_size = size;
                o.insert_spaces = spaces;
            }
        }
    }

    pub fn theme_labels(&self) -> Vec<(String, Option<(PathBuf, String)>)> {
        let mut v: Vec<(String, Option<(PathBuf, String)>)> = rustide_extensions::theme::BUILTIN.iter().map(|n| (n.to_string(), None)).collect();
        for e in &self.extensions {
            for t in &e.themes {
                v.push((t.label.clone(), Some((t.path.clone(), t.ui_theme.clone()))));
            }
        }
        v
    }

    pub fn set_theme(&mut self, name: &str) {
        let default = || Theme::builtin("").expect("the default theme ships with the app");
        let theme = Theme::builtin(name).unwrap_or_else(|| match self.theme_labels().into_iter().find(|(l, _)| l == name) {
            Some((label, Some((path, ui)))) => Theme::load_file(&path, &label, &ui).unwrap_or_else(|e| {
                self.notify(Severity::Error, &crate::tf!("Não deu para carregar o tema {label}: {e}", "Couldn't load theme {label}: {e}"));
                default()
            }),
            _ => default(),
        });
        self.pal = Palette::from_theme(&theme);
        self.theme = theme;
        markdown::publish_theme(&self.chat.ctx, &self.theme);
        let dark = self.theme.dark;
        if let Some(h) = self.ext_host.as_mut().filter(|h| h.alive && h.dark != dark) {
            h.dark = dark;
            h.notify("theme", serde_json::json!({ "dark": dark }));
        }
    }

    pub fn style_visuals(&self, ctx: &Context) {
        let p = &self.pal;
        let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.panel_fill = p.sidebar_bg;
        v.window_fill = p.menu_bg;
        v.window_stroke = egui::Stroke::new(1.0_f32, p.menu_border);
        v.extreme_bg_color = p.input_bg;
        v.override_text_color = Some(p.fg);
        v.selection.bg_fill = p.selection;
        v.selection.stroke = egui::Stroke::new(1.0_f32, p.fg);
        v.hyperlink_color = p.link;
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, p.menu_sep);
        v.widgets.inactive.weak_bg_fill = p.button2_bg;
        v.widgets.inactive.bg_fill = p.input_bg;
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, p.input_border);
        v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, p.fg);
        v.widgets.hovered.weak_bg_fill = p.list_hover;
        v.widgets.hovered.bg_fill = p.list_hover;
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, p.input_border);
        v.widgets.active.weak_bg_fill = p.accent_subtle;
        v.widgets.active.bg_fill = p.accent_subtle;
        v.widgets.open.weak_bg_fill = p.surface;
        v.widgets.noninteractive.bg_fill = p.widget_bg;
        v.widgets.noninteractive.weak_bg_fill = p.editor_bg;
        v.faint_bg_color = p.surface;
        v.text_cursor.stroke = egui::Stroke::new(1.5_f32, p.input_fg);
        // The focus ring of text fields.
        v.selection.stroke = egui::Stroke::new(1.0_f32, p.focus);
        let shadow_alpha = if p.dark { 92 } else { 40 };
        v.window_shadow = egui::epaint::Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(shadow_alpha) };
        v.popup_shadow = v.window_shadow;
        v.window_corner_radius = egui::CornerRadius::same(style::RADIUS_LARGE);
        v.menu_corner_radius = egui::CornerRadius::same(style::RADIUS_LARGE);
        for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = egui::CornerRadius::same(style::RADIUS_SMALL);
        }
        ctx.set_visuals(v);
        style::publish(ctx, p);
        ctx.style_mut(|s| {
            s.spacing.item_spacing = egui::vec2(8.0, 4.0);
            s.spacing.button_padding = egui::vec2(10.0, 4.0);
            s.spacing.interact_size.y = 26.0;
            s.spacing.menu_margin = egui::Margin::same(4);
            s.spacing.scroll = egui::style::ScrollStyle { bar_width: 8.0, floating: true, ..egui::style::ScrollStyle::thin() };
            s.visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(style::RADIUS_SMALL);
            s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(style::UI_FONT));
            s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(style::UI_FONT));
            s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(11.0));
            s.text_styles.insert(egui::TextStyle::Monospace, egui::FontId::monospace(self.font_size));
            s.interaction.tooltip_delay = 0.5;
        });
    }

    /// Uses the configured editor font when it is installed (Consolas on Windows by default),
    /// and the platform UI font for the workbench.
    fn load_fonts(&mut self, ctx: &Context) {
        if self.fonts_loaded {
            return;
        }
        self.fonts_loaded = true;
        let mut defs = egui::FontDefinitions::default();
        let family = self.settings.string("editor.fontFamily");
        let mut dirs: Vec<PathBuf> = Vec::new();
        if cfg!(windows) {
            dirs.push(PathBuf::from(std::env::var("WINDIR").unwrap_or("C:\\Windows".into())).join("Fonts"));
            if let Some(l) = std::env::var_os("LOCALAPPDATA") {
                dirs.push(PathBuf::from(l).join("Microsoft").join("Windows").join("Fonts"));
            }
        } else if cfg!(target_os = "macos") {
            dirs.push("/System/Library/Fonts".into());
            dirs.push("/Library/Fonts".into());
        } else {
            dirs.push("/usr/share/fonts/truetype/dejavu".into());
            dirs.push("/usr/share/fonts/TTF".into());
        }
        let candidates = |name: &str| -> Vec<&'static str> {
            match name.trim().trim_matches(|c| c == '\'' || c == '"').to_lowercase().as_str() {
                "consolas" => vec!["consola.ttf"],
                "cascadia code" => vec!["CascadiaCode.ttf"],
                "cascadia mono" => vec!["CascadiaMono.ttf"],
                "courier new" => vec!["cour.ttf"],
                "jetbrains mono" => vec!["JetBrainsMono-Regular.ttf"],
                "fira code" => vec!["FiraCode-Regular.ttf"],
                "menlo" => vec!["Menlo.ttc"],
                "droid sans mono" => vec!["DroidSansMono.ttf"],
                "monospace" => vec!["DejaVuSansMono.ttf", "consola.ttf", "Menlo.ttc"],
                _ => vec![],
            }
        };
        let mut mono: Option<Vec<u8>> = None;
        'outer: for fam in family.split(',') {
            for file in candidates(fam) {
                for d in &dirs {
                    if let Ok(b) = std::fs::read(d.join(file)) {
                        mono = Some(b);
                        break 'outer;
                    }
                }
            }
        }
        if let Some(b) = mono {
            defs.font_data.insert("editor".into(), std::sync::Arc::new(egui::FontData::from_owned(b)));
            defs.families.get_mut(&egui::FontFamily::Monospace).unwrap().insert(0, "editor".into());
        }
        let ui_files: &[&str] = if cfg!(windows) {
            &["segoeui.ttf"]
        } else if cfg!(target_os = "macos") {
            &[]
        } else {
            &["DejaVuSans.ttf"]
        };
        'ui: for f in ui_files {
            for d in &dirs {
                if let Ok(b) = std::fs::read(d.join(f)) {
                    defs.font_data.insert("ui".into(), std::sync::Arc::new(egui::FontData::from_owned(b)));
                    defs.families.get_mut(&egui::FontFamily::Proportional).unwrap().insert(0, "ui".into());
                    break 'ui;
                }
            }
        }
        // Semibold (600) for titles, per the Open-Build type rules, and a symbol font so
        // marks like ✓ ↑ ↓ never fall back to a missing-glyph box.
        let extra: &[(&str, &str)] = if cfg!(windows) { &[("semibold", "seguisb.ttf"), ("symbols", "seguisym.ttf")] } else { &[] };
        for (name, file) in extra {
            let Some(b) = dirs.iter().find_map(|d| std::fs::read(d.join(file)).ok()) else { continue };
            defs.font_data.insert((*name).into(), std::sync::Arc::new(egui::FontData::from_owned(b)));
            if *name == "symbols" {
                for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                    defs.families.get_mut(&fam).unwrap().push("symbols".into());
                }
            }
        }
        let mut semibold = vec![];
        if defs.font_data.contains_key("semibold") {
            semibold.push("semibold".to_string());
        }
        semibold.extend(defs.families[&egui::FontFamily::Proportional].iter().cloned());
        defs.families.insert(egui::FontFamily::Name(style::SEMIBOLD.into()), semibold);
        ctx.set_fonts(defs);
    }

    // ----- folders & files -----------------------------------------------------------------

    pub fn open_folder(&mut self, folder: PathBuf) {
        let folder = std::fs::canonicalize(&folder).map(|p| rustide_git::strip_unc(&p)).unwrap_or(folder);
        self.container_leave(Some(&folder));
        // One of another computer opens when its copy is ready.
        if !self.ssh_ready(&folder) {
            return;
        }
        self.settings.workspace_file = Some(folder.join(".vscode").join("settings.json"));
        self.settings.reload();
        let exclude = rustide_files::glob::GlobSet::from_map(&self.settings.get("files.exclude"));
        self.tree = Some(FileTree::new(&folder, exclude.clone()));
        if self.screenshot.is_none() {
            let (exclude, every) = if rustide_rpc::wsl::place(&folder).is_some() {
                // Each look at a file inside WSL is slow: what tools make by the thousand is left out.
                let mut skip = self.settings.get("files.exclude");
                if let Some(m) = skip.as_object_mut() {
                    for heavy in ["**/target", "**/node_modules", "**/.git/objects"] {
                        m.insert(heavy.into(), Value::Bool(true));
                    }
                }
                (rustide_files::glob::GlobSet::from_map(&skip), 4000)
            } else {
                (exclude, 1500)
            };
            self.watcher = Some(Watcher::start(folder.clone(), exclude, Duration::from_millis(every)));
        }
        self.lsp.set_root(&folder);
        self.recent.retain(|f| *f != folder);
        self.recent.insert(0, folder.clone());
        self.recent.truncate(12);
        self.folder = Some(folder.clone());
        self.scm.open(&folder, &self.settings);
        if self.screenshot.is_some() {
            self.scm.wait();
        }
        self.debug.load_launch(&folder);
        self.log("Open RustIDE", &format!("Pasta aberta: {}", folder.display()));
        self.container_offer(&folder);
    }

    /// Opens a folder in place of the current one; only what was not saved stays open.
    pub fn replace_folder(&mut self, folder: PathBuf) {
        self.groups = vec![Group::default()];
        self.docs.retain(|_, d| d.is_dirty());
        let ids: Vec<u64> = self.docs.keys().copied().collect();
        for id in ids {
            self.groups[0].tabs.push(Tab::Doc(id));
        }
        self.open_folder(folder);
    }

    pub fn close_folder(&mut self) {
        self.folder = None;
        self.tree = None;
        self.watcher = None;
        self.scm = Default::default();
        self.lsp = Default::default();
        self.ssh_leave();
        self.container_leave(None);
    }

    pub fn find_doc_by_path(&self, p: &Path) -> Option<u64> {
        self.docs.iter().find(|(_, d)| d.path.as_deref() == Some(p)).map(|(id, _)| *id).or_else(|| self.doc_by_uri(p.to_str()?))
    }

    pub fn active_doc_id(&self) -> Option<u64> {
        match self.groups.get(self.active_group)?.active_tab()? {
            Tab::Doc(id) => Some(*id),
            _ => None,
        }
    }

    pub fn active_doc(&mut self) -> Option<&mut Document> {
        let id = self.active_doc_id()?;
        self.docs.get_mut(&id)
    }

    pub fn new_doc(&mut self, path: Option<PathBuf>, text: &str, enc: &'static str, lang: &str) -> u64 {
        let id = self.next_doc;
        self.next_doc += 1;
        let mut doc = Document::new(id, path, text, enc, lang);
        // A file with no line break yet follows `files.eol`.
        if !text.contains('\n') {
            match self.settings.get_for("files.eol", Some(lang)).as_str() {
                Some("\n") => doc.ed.model.eol = rustide_text::Eol::Lf,
                Some("\r\n") => doc.ed.model.eol = rustide_text::Eol::CrLf,
                _ if self.far_place().is_some() => doc.ed.model.eol = rustide_text::Eol::Lf,
                _ => {}
            }
        }
        self.docs.insert(id, doc);
        self.apply_editor_options(id);
        id
    }

    pub fn language_for(&self, path: &Path) -> String {
        let builtin = rustide_files::language_for(path);
        if builtin != "plaintext" {
            return builtin.into();
        }
        let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        let langs = || self.extensions.iter().chain(&self.base_languages).flat_map(|e| &e.languages);
        langs()
            .find(|l| l.filenames.iter().any(|f| f.to_lowercase() == name))
            // `.blade.php` before `.php`: the longest ending wins.
            .or_else(|| {
                let end = |l: &rustide_extensions::LanguageContribution| {
                    l.extensions.iter().filter(|x| !x.is_empty() && name.ends_with(&x.to_lowercase())).map(|x| x.len()).max()
                };
                langs().filter_map(|l| Some((end(l)?, l))).max_by_key(|x| x.0).map(|x| x.1)
            })
            .map(|l| l.id.clone())
            .unwrap_or_else(|| builtin.into())
    }

    /// Hands the TextMate grammars of extensions to the highlighter, over VS Code's own.
    pub fn publish_grammars(&self) {
        let list = self.base_languages.iter().chain(&self.extensions).flat_map(|e| &e.grammars).map(|g| rustide_syntax::textmate::Source {
            language: g.language.clone(),
            scope: g.scope.clone(),
            path: g.path.clone(),
            inject_to: g.inject_to.clone(),
        });
        rustide_syntax::set_grammars(list.collect());
    }

    /// Takes the languages of the installed VS Code when they are read; files opened before
    /// that as plain text get theirs.
    fn base_languages_tick(&mut self) {
        let Some(list) = self.base_rx.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
        self.base_rx = None;
        if list.is_empty() {
            return;
        }
        self.base_languages = list;
        self.publish_grammars();
        let plain: Vec<(u64, PathBuf)> = self.docs.iter().filter(|(_, d)| d.language == "plaintext").filter_map(|(i, d)| Some((*i, d.path.clone()?))).collect();
        for (id, path) in plain {
            let lang = self.language_for(&path);
            if lang != "plaintext" {
                let comments = self.lang_comment_override(&lang);
                let d = self.docs.get_mut(&id).unwrap();
                d.set_language(&lang);
                if let Some((line, block)) = comments {
                    (d.ed.line_comment, d.ed.block_comment) = (line, block);
                }
            }
        }
    }

    /// Opens a file in the active group (VS Code `openEditor`): reuses an open tab, else
    /// replaces the preview tab when `preview` and `workbench.editor.enablePreview` are on.
    /// Symbols of the active editor for the Outline section: the language server's when it has
    /// sent them for this file, otherwise a built-in scan cached per document version.
    pub fn outline_items(&mut self) -> Vec<outline::Item> {
        let Some(id) = self.active_doc_id() else { return Vec::new() };
        if !self.symbols.is_empty() && self.symbols_doc == Some(id) {
            return self
                .symbols
                .iter()
                .map(|s| outline::Item { name: s.name.clone(), kind: outline::Kind::from_lsp(s.kind), line: s.range.start.0, depth: s.depth })
                .collect();
        }
        let Some(d) = self.docs.get(&id) else { return Vec::new() };
        if self.outline_cache.0 != id || self.outline_cache.1 != d.version() {
            let lines: Vec<String> = (0..d.ed.model.line_count()).map(|i| d.ed.model.line(i)).collect();
            let items = outline::scan(&d.language, lines.iter().map(|s| s.as_str()), d.ed.options.tab_size);
            self.outline_cache = (id, d.version(), items);
        }
        self.outline_cache.2.clone()
    }

    /// Commits that touched the active file, re-read when the file or the repository's head changes.
    pub fn timeline_commits(&mut self) -> Vec<rustide_git::Commit> {
        let path = self.current_location().map(|l| l.0);
        let head = self.scm.log.first().map(|c| c.hash.clone()).unwrap_or_default();
        if self.timeline_cache.0 != path || self.timeline_cache.1 != head {
            let commits = match (&path, self.scm.repo()) {
                (Some(p), Some(repo)) => repo.file_log(p, 50),
                _ => Vec::new(),
            };
            self.timeline_cache = (path, head, commits);
        }
        self.timeline_cache.2.clone()
    }

    /// The active editor's file and cursor, if it is a file on disk.
    pub fn current_location(&self) -> Option<(PathBuf, Position)> {
        let d = self.docs.get(&self.active_doc_id()?)?;
        Some((d.path.clone()?, d.ed.primary().head))
    }

    /// Go Back (`forward == false`) or Go Forward through the places visited.
    pub fn navigate(&mut self, forward: bool) {
        let target = if forward { self.nav_fwd.pop() } else { self.nav_back.pop() };
        let Some((path, pos)) = target else { return };
        if let Some(here) = self.current_location() {
            if forward {
                self.nav_back.push(here)
            } else {
                self.nav_fwd.push(here)
            }
        }
        self.nav_moving = true;
        self.open_path(&path, Some(pos), false);
        self.nav_moving = false;
    }

    pub fn open_path(&mut self, path: &Path, pos: Option<Position>, preview: bool) {
        if path.is_dir() {
            self.open_folder(path.to_path_buf());
            return;
        }
        let path = std::fs::canonicalize(path).map(|p| rustide_git::strip_unc(&p)).unwrap_or(path.to_path_buf());
        // Remember where we were, so Go Back can return there.
        if !self.nav_moving {
            if let Some(here) = self.current_location() {
                if here.0 != path || pos.is_some_and(|p| p.line.abs_diff(here.1.line) > 10) {
                    if self.nav_back.last() != Some(&here) {
                        self.nav_back.push(here);
                    }
                    if self.nav_back.len() > 50 {
                        self.nav_back.remove(0);
                    }
                    self.nav_fwd.clear();
                }
            }
        }
        let id = match self.find_doc_by_path(&path) {
            Some(id) => id,
            None => {
                let mut read = std::fs::read(&path);
                if read.is_err() && rustide_rpc::ssh::place(&path).is_some() {
                    read = rustide_rpc::remote::read(&path).map_err(std::io::Error::other);
                    if read.is_ok() {
                        self.ssh.only_there.insert(path.clone());
                    }
                }
                let (text, enc) = match read {
                    Ok(bytes) if rustide_files::looks_binary(&bytes) => {
                        self.notify(
                            Severity::Warning,
                            &crate::tf!("{} é um arquivo binário e não pode ser mostrado.", "{} is a binary file and can't be shown.", path.display()),
                        );
                        return;
                    }
                    Ok(bytes) => rustide_files::decode(&bytes),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => (String::new(), "UTF-8"),
                    Err(e) => {
                        self.notify(Severity::Error, &crate::tf!("Não deu para abrir '{}': {e}", "Couldn't open '{}': {e}", path.display()));
                        return;
                    }
                };
                let lang = self.language_for(&path);
                let id = self.new_doc(Some(path.clone()), &text, enc, &lang);
                if let Some(t) = &self.lang_comment_override(&lang) {
                    if let Some(d) = self.docs.get_mut(&id) {
                        d.ed.line_comment = t.0.clone();
                        d.ed.block_comment = t.1.clone();
                    }
                }
                self.scm.load_head(&path);
                id
            }
        };
        self.show_tab(Tab::Doc(id), preview);
        if let (Some(p), Some(d)) = (pos, self.docs.get_mut(&id)) {
            d.goto(p);
        }
        self.focus = Focus::Editor;
        self.editor_focus_request = true;
        if let Some(t) = &mut self.tree {
            t.reveal(&path);
        }
        self.explorer_selected = Some(path);
    }

    fn lang_comment_override(&self, lang: &str) -> Option<CommentTokens> {
        for e in self.extensions.iter().chain(&self.base_languages) {
            for l in &e.languages {
                if l.id == lang && (l.line_comment.is_some() || l.block_comment.is_some()) {
                    return Some((l.line_comment.clone(), l.block_comment.clone()));
                }
            }
        }
        None
    }

    /// Moves a tab before position `at` of a group (dragging tabs).
    pub fn move_tab(&mut self, from: usize, ti: usize, to: usize, at: usize) {
        if to >= self.groups.len() || self.groups.get(from).is_none_or(|g| ti >= g.tabs.len()) {
            return;
        }
        let previewed = self.groups[from].preview.and_then(|p| self.groups[from].tabs.get(p).cloned());
        let shown = self.groups[from].tabs[self.groups[from].active.min(self.groups[from].tabs.len() - 1)].clone();
        let tab = self.groups[from].tabs.remove(ti);
        let find = |g: &Group, t: &Tab| g.tabs.iter().position(|x| x == t);
        if from == to {
            let g = &mut self.groups[to];
            let at = if at > ti { at - 1 } else { at }.min(g.tabs.len());
            g.tabs.insert(at, tab);
            g.active = find(g, &shown).unwrap_or(0);
            g.preview = previewed.and_then(|p| find(g, &p));
            return;
        }
        let g = &mut self.groups[from];
        g.active = find(g, &shown).unwrap_or(ti.min(g.tabs.len().saturating_sub(1)));
        g.preview = previewed.and_then(|p| find(g, &p));
        let g = &mut self.groups[to];
        match find(g, &tab) {
            // Already open there: just show it.
            Some(i) => g.active = i,
            None => {
                let at = at.min(g.tabs.len());
                g.preview = g.preview.map(|p| if p >= at { p + 1 } else { p });
                g.tabs.insert(at, tab);
                g.active = at;
            }
        }
        self.active_group = to;
        if self.groups[from].tabs.is_empty() {
            self.remove_group(from);
        }
    }

    pub fn show_tab(&mut self, tab: Tab, preview: bool) {
        if !self.open_modal(&tab) {
            self.insert_tab(tab, preview);
        }
    }

    pub(crate) fn insert_tab(&mut self, tab: Tab, preview: bool) {
        let preview = preview && self.settings.bool("workbench.editor.enablePreview", true);
        let g = &mut self.groups[self.active_group];
        if let Some(i) = g.tabs.iter().position(|t| *t == tab) {
            g.active = i;
            if !preview && g.preview == Some(i) {
                g.preview = None;
            }
            return;
        }
        g.tabs.retain(|t| *t != Tab::Welcome || tab == Tab::Welcome);
        if g.preview.map(|p| p >= g.tabs.len()).unwrap_or(false) {
            g.preview = None;
        }
        if preview {
            if let Some(p) = g.preview {
                g.tabs[p] = tab;
                g.active = p;
                return;
            }
        }
        let at = if g.tabs.is_empty() { 0 } else { (g.active + 1).min(g.tabs.len()) };
        g.tabs.insert(at, tab);
        if let Some(p) = g.preview {
            if p >= at {
                g.preview = Some(p + 1);
            }
        }
        g.active = at;
        g.preview = if preview { Some(at) } else { g.preview };
    }

    pub fn pin_active(&mut self) {
        let g = &mut self.groups[self.active_group];
        if g.preview == Some(g.active) {
            g.preview = None;
        }
    }

    /// Closes a tab; a dirty document asks first (VS Code's save dialog).
    pub fn close_tab(&mut self, gi: usize, ti: usize, force: bool) {
        let Some(tab) = self.groups.get(gi).and_then(|g| g.tabs.get(ti)).cloned() else { return };
        if let Tab::Doc(id) = &tab {
            let open_elsewhere = self.groups.iter().enumerate().any(|(i, g)| i != gi && g.tabs.contains(&tab));
            if !force && !open_elsewhere && self.docs.get(id).map(|d| d.is_dirty()).unwrap_or(false) {
                self.dialog = Some(Dialog::SaveChanges { tab_group: gi, tab_index: ti });
                return;
            }
            if !open_elsewhere {
                if let Some(d) = self.docs.remove(id) {
                    if let Some(p) = &d.path {
                        self.lsp.close(p, &d.language);
                        self.closed.push(p.clone());
                    }
                }
            }
        }
        let g = &mut self.groups[gi];
        g.tabs.remove(ti);
        g.preview = match g.preview {
            Some(p) if p == ti => None,
            Some(p) if p > ti => Some(p - 1),
            p => p,
        };
        if g.active >= ti && g.active > 0 {
            g.active -= 1;
        }
        if g.tabs.is_empty() {
            self.remove_group(gi);
        }
    }

    pub fn save_doc(&mut self, id: u64, save_as: bool) -> bool {
        let trim = self.settings.bool("files.trimTrailingWhitespace", false);
        let final_nl = self.settings.bool("files.insertFinalNewline", false);
        let needs_path = self.docs.get(&id).map(|d| d.path.is_none()).unwrap_or(false);
        if needs_path || save_as {
            let mut dlg = rfd_like_save_dialog(self.folder.as_deref(), self.docs.get(&id).map(|d| d.title()).unwrap_or_default());
            let Some(p) = dlg.take() else { return false };
            let lang = self.language_for(&p);
            if let Some(d) = self.docs.get_mut(&id) {
                d.path = Some(p);
                d.uri = None;
                d.set_language(&lang);
            }
        }
        let Some(d) = self.docs.get_mut(&id) else { return false };
        if trim {
            d.ed.trim_trailing_whitespace();
        }
        if final_nl && !d.ed.model.text().ends_with('\n') && !d.ed.model.buffer.is_empty() {
            let len = d.ed.model.buffer.len();
            d.ed.replace_ranges(vec![(len, len, "\n".into())]);
        }
        let path = d.path.clone().unwrap();
        if self.ssh.only_there.contains(&path) {
            self.notify(Severity::Warning, crate::i18n::t("Este arquivo fica só no outro computador e abre aqui apenas para ler. Para mudar, use o terminal."));
            return false;
        }
        let text = d.ed.model.text_for_save();
        match rustide_files::ops::write_atomic(&path, text.as_bytes()) {
            Ok(()) => {
                d.ed.model.mark_saved();
                d.disk_mtime = document::mtime(&path);
                let lang = d.language.clone();
                // In another computer the server only finds the new text once it gets there.
                if !self.ssh.saved(&path, &lang) {
                    self.lsp.saved(&path, &lang);
                }
                if path.starts_with(snippets::user_dir()) {
                    self.snippet_cache.clear();
                }
                if let Some(h) = self.ext_host.as_ref().filter(|h| h.alive) {
                    h.notify("didSave", serde_json::json!({ "path": path }));
                }
                self.scm.request_refresh();
                if self.settings.user_file == path || self.settings.workspace_file.as_deref() == Some(&path) {
                    self.settings.reload();
                    self.fonts_loaded = false;
                    self.pending_settings_apply = true;
                }
                if path == paths::user_keybindings_file() {
                    self.keybindings = load_keybindings(&self.extensions);
                }
                if path.ends_with(".vscode/launch.json") || path.ends_with(".vscode\\launch.json") {
                    if let Some(f) = self.folder.clone() {
                        self.debug.load_launch(&f);
                    }
                }
                true
            }
            Err(e) => {
                self.notify(Severity::Error, &crate::tf!("Não deu para salvar '{}': {e}", "Couldn't save '{}': {e}", path.display()));
                false
            }
        }
    }

    // ----- session (hot exit) --------------------------------------------------------------

    pub fn save_session(&self) {
        if self.screenshot.is_some() {
            return;
        }
        let hot_exit = self.settings.string("files.hotExit") != "off";
        let mut tabs = Vec::new();
        let mut groups = Vec::new();
        for g in &self.groups {
            let before = tabs.len();
            for t in &g.tabs {
                if let Tab::Doc(id) = t {
                    if let Some(d) = self.docs.get(id) {
                        let dirty = hot_exit && d.is_dirty();
                        tabs.push(json!({
                            "path": d.path.as_ref().map(|p| p.to_string_lossy().into_owned()),
                            "line": d.ed.primary().head.line, "col": d.ed.primary().head.col,
                            "backup": if dirty { Value::String(d.ed.model.text()) } else { Value::Null },
                            "pinned": g.pinned.contains(t),
                        }));
                    }
                }
            }
            let active = g.tabs.iter().take(g.active).filter(|t| matches!(t, Tab::Doc(_))).count();
            groups.push(json!({"tabs": tabs.len() - before, "active": active, "below": g.below, "width": g.width, "height": g.height}));
        }
        let state = json!({
            "folder": self.folder.as_ref().map(|p| p.to_string_lossy().into_owned()),
            "recent": self.recent.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>(),
            "tabs": tabs,
            "groups": groups,
            "activeGroup": self.active_group,
            "sidebarWidth": self.sidebar_width,
            "sidebarVisible": self.sidebar_visible,
            "chatVisible": self.chat.visible,
            "chatWidth": self.chat.width,
            "panelVisible": self.panel_visible,
            "panelHeight": self.panel_height,
            "breakpoints": self.debug.breakpoints.iter().map(|(p, l)| (p.to_string_lossy().into_owned(), json!(l.iter().collect::<Vec<_>>()))).collect::<serde_json::Map<_, _>>(),
        });
        let f = paths::state_file();
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, serde_json::to_string_pretty(&state).unwrap_or_default());
    }

    fn restore_session(&mut self) -> bool {
        let Ok(t) = std::fs::read_to_string(paths::state_file()) else { return false };
        let Ok(v) = serde_json::from_str::<Value>(&t) else { return false };
        if let Some(f) = v["folder"].as_str() {
            if Path::new(f).is_dir() {
                self.open_folder(PathBuf::from(f));
            }
        }
        self.sidebar_width = v["sidebarWidth"].as_f64().unwrap_or(300.0) as f32;
        self.sidebar_visible = v["sidebarVisible"].as_bool().unwrap_or(true);
        self.chat.visible = v["chatVisible"].as_bool().unwrap_or(false);
        self.chat.width = v["chatWidth"].as_f64().unwrap_or(0.0) as f32;
        self.panel_visible = v["panelVisible"].as_bool().unwrap_or(false);
        self.panel_height = v["panelHeight"].as_f64().unwrap_or(250.0) as f32;
        if let Some(bps) = v["breakpoints"].as_object() {
            for (p, lines) in bps {
                let set = lines.as_array().map(|a| a.iter().filter_map(|x| x.as_u64().map(|n| n as usize)).collect()).unwrap_or_default();
                self.debug.breakpoints.insert(PathBuf::from(p), set);
            }
        }
        let mut any = false;
        // How many tabs each group had; sessions from before groups were saved have one.
        let mut layout = v["groups"].as_array().cloned().unwrap_or_default().into_iter().filter(|g| g["tabs"].as_u64() > Some(0)).take(layout::MAX_GROUPS);
        let mut left = u64::MAX;
        let enter = |wb: &mut Self, g: &Value| -> u64 {
            let size = |k: &str| g[k].as_f64().filter(|n| *n > 0.0 && n.is_finite()).unwrap_or(1.0) as f32;
            let at = wb.groups.last_mut().unwrap();
            (at.below, at.width, at.height) = (g["below"] == true, size("width"), size("height"));
            at.active = 0;
            g["tabs"].as_u64().unwrap_or(1)
        };
        let mut wanted = Vec::new();
        if let Some(g) = layout.next() {
            left = enter(self, &g);
            wanted.push(g["active"].as_u64().unwrap_or(0) as usize);
        }
        for t in v["tabs"].as_array().into_iter().flatten() {
            if left == 0 {
                if let Some(g) = layout.next() {
                    self.groups.push(Group::default());
                    self.active_group = self.groups.len() - 1;
                    left = enter(self, &g);
                    wanted.push(g["active"].as_u64().unwrap_or(0) as usize);
                }
            }
            left = left.saturating_sub(1);
            let pos = Position::new(t["line"].as_u64().unwrap_or(0) as usize, t["col"].as_u64().unwrap_or(0) as usize);
            match (t["path"].as_str(), t["backup"].as_str()) {
                (Some(p), backup) => {
                    if Path::new(p).exists() || backup.is_some() {
                        self.open_path(Path::new(p), Some(pos), false);
                        if let (Some(b), Some(id)) = (backup, self.find_doc_by_path(Path::new(p))) {
                            if let Some(d) = self.docs.get_mut(&id) {
                                d.ed.set_text(b);
                                d.goto(pos);
                            }
                        }
                        if t["pinned"] == true {
                            self.run_more_command("workbench.action.pinEditor", &None);
                        }
                        any = true;
                    }
                }
                (None, Some(b)) => {
                    let id = self.new_doc(None, b, "UTF-8", "plaintext");
                    self.show_tab(Tab::Doc(id), false);
                    any = true;
                }
                _ => {}
            }
        }
        for (g, active) in self.groups.iter_mut().zip(wanted) {
            g.active = active.min(g.tabs.len().saturating_sub(1));
        }
        // A group whose files are gone is not worth keeping.
        for i in (0..self.groups.len()).rev() {
            if self.groups[i].tabs.is_empty() {
                self.remove_group(i);
            }
        }
        self.groups[0].below = false;
        self.active_group = (v["activeGroup"].as_u64().unwrap_or(0) as usize).min(self.groups.len() - 1);
        self.shown_group = self.active_group;
        any
    }

    // ----- keyboard ------------------------------------------------------------------------

    pub fn context_key(&self, ctx: &Context, key: &str) -> Option<String> {
        let t = || Some("true".to_string());
        let text_input =
            ctx.memory(|m| m.focused()).map(|id| Some(id) != Some(editor_view::editor_id()) && Some(id) != Some(panel::terminal_id())).unwrap_or(false);
        match key {
            "editorTextFocus" | "editorFocus" if self.focus == Focus::Editor && !text_input && !self.covered() => t(),
            "inputFocus" if text_input => t(),
            "terminalFocus" if self.focus == Focus::Terminal => t(),
            "inDebugMode" if self.debug.active() => t(),
            "findWidgetVisible" if self.find.visible => t(),
            "findInputFocussed" if self.find.visible && text_input && self.find.input_focused => t(),
            "scmInputFocus" if self.scm.input_focused && text_input => t(),
            "inlineEditVisible" if self.inline_edit.is_some() => t(),
            "inlineSuggestionVisible" if self.active_doc_id().is_some_and(|id| self.ghost(id).is_some()) => t(),
            "suggestWidgetVisible" if self.completion.is_some() => t(),
            "isWindows" if cfg!(windows) => t(),
            "isMac" if cfg!(target_os = "macos") => t(),
            "isLinux" if cfg!(target_os = "linux") => t(),
            "resourceLangId" | "editorLangId" => self.active_doc_id().and_then(|id| self.docs.get(&id)).map(|d| d.language.clone()),
            _ => self.ext_context_key(key),
        }
    }

    fn handle_keybindings(&mut self, ctx: &Context) {
        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            let Event::Key { key, pressed: true, modifiers, .. } = ev else { continue };
            let Some(name) = key_name(key) else { continue };
            let combo = KeyCombo {
                ctrl: modifiers.ctrl,
                shift: modifiers.shift,
                alt: modifiers.alt,
                meta: modifiers.mac_cmd || (cfg!(not(target_os = "macos")) && false),
                key: name,
            };
            // The terminal keeps most keys (VS Code's commandsToSkipShell lets these through).
            if self.focus == Focus::Terminal && self.panel_visible && self.panel_view == PanelView::Terminal && !self.covered() {
                let mut seq = self.chord.clone();
                seq.push(combo.clone());
                let skip = matches!(
                    self.keybindings.resolve(&seq, &|k| self.context_key(ctx, k)),
                    Some(Ok((ref c, _))) if commands::SKIP_SHELL.contains(&c.as_str())
                ) || (combo.ctrl && combo.key == "k" && !combo.shift);
                if !skip && self.chord.is_empty() {
                    continue;
                }
            }
            let mut seq = self.chord.clone();
            seq.push(combo.clone());
            let resolved = self.keybindings.resolve(&seq, &|k| self.context_key(ctx, k));
            match resolved {
                Some(Ok((cmd, args))) => {
                    self.chord.clear();
                    ctx.input_mut(|i| i.consume_key(modifiers, key));
                    self.actions.push(Action::Run(cmd, args));
                }
                Some(Err(())) => {
                    ctx.input_mut(|i| i.consume_key(modifiers, key));
                    self.status(&crate::tf!(
                        "({}) pressionado. Esperando a segunda tecla...",
                        "({}) was pressed. Waiting for second key of chord...",
                        seq.iter().map(|k| k.label()).collect::<Vec<_>>().join(" ")
                    ));
                    self.chord = seq;
                }
                None => {
                    if !self.chord.is_empty() {
                        ctx.input_mut(|i| i.consume_key(modifiers, key));
                        self.status(&crate::tf!(
                            "A combinação ({}) não é um atalho.",
                            "The key combination ({}) is not a command.",
                            seq.iter().map(|k| k.label()).collect::<Vec<_>>().join(" ")
                        ));
                        self.chord.clear();
                    }
                }
            }
        }
    }

    // ----- background services -------------------------------------------------------------

    fn poll_services(&mut self, ctx: &Context) {
        if let Some((id, _)) = self.suggest_due.filter(|(_, t)| *t <= Instant::now()) {
            self.suggest_due = None;
            if self.active_doc_id() == Some(id) {
                self.request_completion(id);
            }
        }
        // File watcher.
        let mut changes: Vec<Change> = Vec::new();
        if let Some(w) = &self.watcher {
            while let Ok(c) = w.rx.try_recv() {
                changes.extend(c);
            }
        }
        if !changes.is_empty() {
            if let Some(t) = &mut self.tree {
                t.refresh();
            }
            for Change::Changed(p) | Change::Added(p) | Change::Deleted(p) in &changes {
                self.testing.file_changed(p);
            }
            if self.folder.as_deref().is_some_and(|f| rustide_rpc::ssh::place(f).is_some()) {
                self.ssh.poke();
            }
            for c in &changes {
                if let Change::Changed(p) = c {
                    self.reload_from_disk(p);
                }
            }
            self.scm.request_refresh();
        }
        // Git.
        let scm_logs = self.scm.poll(&self.settings);
        for l in scm_logs {
            self.log("Git", &l);
        }
        self.scm.tick(&mut self.docs);
        let heads = self.scm.take_head_requests();
        if heads {
            let ids: Vec<u64> = self.docs.keys().copied().collect();
            for id in ids {
                if let Some(p) = self.docs[&id].path.clone() {
                    self.scm.load_head(&p);
                }
            }
        }
        // Language servers.
        self.lsp_tick();
        self.more_tick();
        self.clone_tick();
        self.merge_tick();
        self.wsl_tick();
        self.ssh_tick(ctx);
        self.container_tick();
        self.sync_tick();
        self.run_tick(ctx);
        self.testing_tick(ctx);
        self.ext_more_tick(ctx);
        for g in &mut self.groups {
            g.settle_pins();
        }
        self.ext_host_tick(ctx.input(|i| i.focused));
        self.base_languages_tick();
        self.blame_tick();
        self.market_tick();
        self.update_tick(ctx);
        self.rattle_tick();
        self.chat_tick();
        self.suggest_tick();
        self.edit_tick();
        self.providers_tick();
        self.lightbulb_tick();
        // Debugger.
        let dbg_events = self.debug.poll();
        for e in dbg_events {
            self.on_debug_event(e);
        }
        // Search results.
        self.search.poll();
        // Terminals.
        for t in &mut self.terminals {
            if t.term.dirty.swap(false, std::sync::atomic::Ordering::Relaxed) {
                ctx.request_repaint();
                if let Some(w) = &mut t.task {
                    w.dirty = true;
                }
                let title = t.term.screen.lock().unwrap().title.clone();
                if !title.is_empty() {
                    t.title = title;
                }
            }
        }
        // Auto save (files.autoSave = afterDelay, files.autoSaveDelay ms).
        if self.last_autosave_check.elapsed() > Duration::from_millis(100) {
            self.last_autosave_check = Instant::now();
            if self.settings.string("files.autoSave") == "afterDelay" {
                let delay = Duration::from_millis(self.settings.get("files.autoSaveDelay").as_u64().unwrap_or(1000));
                let ids: Vec<u64> = self
                    .docs
                    .iter()
                    .filter(|(_, d)| d.path.is_some() && d.ed.model.is_dirty() && d.last_edit.map(|t| t.elapsed() >= delay).unwrap_or(false))
                    .map(|(i, _)| *i)
                    .collect();
                for id in ids {
                    self.save_doc(id, false);
                }
            }
        }
        // Git gutter refresh after edits settle (300 ms).
        for d in self.docs.values_mut() {
            d.sync_version();
            if d.hunks_version != d.version() && d.last_edit.map(|t| t.elapsed() > Duration::from_millis(300)).unwrap_or(true) {
                scm::compute_hunks(d);
            }
        }
    }
}

/// Native save dialog through `rfd`-free fallback: asks with a simple input when no folder.
/// Folders opened in earlier sessions that still exist, most recent first.
fn recent_folders() -> Vec<PathBuf> {
    let v: Value = std::fs::read_to_string(paths::state_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let mut out: Vec<PathBuf> = Vec::new();
    // Before 0.4 only the last folder was kept.
    for f in v["recent"].as_array().into_iter().flatten().chain([&v["folder"]]).filter_map(|f| f.as_str()).map(PathBuf::from) {
        // Looking at a folder inside WSL would start its Linux.
        if !out.contains(&f) && (rustide_rpc::wsl::place(&f).is_some() || f.is_dir()) {
            out.push(f);
        }
    }
    out
}

fn rfd_like_save_dialog(folder: Option<&Path>, title: String) -> Option<PathBuf> {
    commands::save_file_dialog(folder, &title)
}

/// VS Code key names from egui keys.
pub fn key_name(k: Key) -> Option<String> {
    let n = match k {
        Key::ArrowUp => "up",
        Key::ArrowDown => "down",
        Key::ArrowLeft => "left",
        Key::ArrowRight => "right",
        Key::Escape => "escape",
        Key::Tab => "tab",
        Key::Backspace => "backspace",
        Key::Enter => "enter",
        Key::Space => "space",
        Key::Insert => "insert",
        Key::Delete => "delete",
        Key::Home => "home",
        Key::End => "end",
        Key::PageUp => "pageup",
        Key::PageDown => "pagedown",
        Key::Comma => ",",
        Key::Minus => "-",
        Key::Period => ".",
        Key::Plus | Key::Equals => "=",
        Key::Semicolon => ";",
        Key::Slash => "/",
        Key::Backslash => "\\",
        Key::Backtick => "`",
        Key::OpenBracket | Key::OpenCurlyBracket => "[",
        Key::CloseBracket | Key::CloseCurlyBracket => "]",
        Key::Quote => "'",
        Key::Num0 => "0",
        Key::Num1 => "1",
        Key::Num2 => "2",
        Key::Num3 => "3",
        Key::Num4 => "4",
        Key::Num5 => "5",
        Key::Num6 => "6",
        Key::Num7 => "7",
        Key::Num8 => "8",
        Key::Num9 => "9",
        Key::F1 => "f1",
        Key::F2 => "f2",
        Key::F3 => "f3",
        Key::F4 => "f4",
        Key::F5 => "f5",
        Key::F6 => "f6",
        Key::F7 => "f7",
        Key::F8 => "f8",
        Key::F9 => "f9",
        Key::F10 => "f10",
        Key::F11 => "f11",
        Key::F12 => "f12",
        other => {
            let s = other.name();
            if s.len() == 1 {
                return Some(s.to_lowercase());
            }
            return None;
        }
    };
    Some(n.to_string())
}

impl eframe::App for Workbench {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        // OPEN_RUSTIDE_TIMING=<file>: when the second frame starts the first one is on screen;
        // append the time since the process started and the memory in use (benchmarks).
        static FRAMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        match FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) {
            0 => crate::timing_mark("first_update"),
            1 => crate::timing_mark("first_frame_ms"),
            _ => {}
        }
        self.frame += 1;
        if self.frame == 1 || self.pending_settings_apply {
            self.pending_settings_apply = false;
            self.apply_settings(ctx);
            if self.frame == 1 {
                crate::timing_mark("settings_applied");
            }
        }
        self.style_visuals(ctx);
        self.measure_font(ctx);
        if ctx.input(|i| !i.events.is_empty() || i.pointer.is_moving()) {
            self.last_activity = Instant::now();
        }
        self.take_dropped(ctx);
        self.handle_keybindings(ctx);
        self.poll_services(ctx);
        self.process_actions(ctx);

        if !self.zen {
            chrome::title_bar(self, ctx);
            chrome::status_bar(self, ctx);
            chrome::activity_bar(self, ctx);
            if self.sidebar_visible {
                sidebar::show(self, ctx);
            }
            chrome::side_card(self, ctx);
            if self.chat.visible {
                chat_view::show(self, ctx);
            }
        }
        let (gap, right_side) = (style::GAP as i8, self.side_bar_right());
        let bars = !self.zen && (self.sidebar_visible || self.settings.bool("workbench.activityBar.visible", true));
        let chat = !self.zen && self.chat.visible;
        let margin = egui::Margin {
            left: if bars && !right_side || chat && right_side { 0 } else { gap },
            right: if bars && right_side || chat && !right_side { 0 } else { gap },
            top: if self.zen || !self.custom_frame { gap } else { 0 },
            bottom: gap,
        };
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(self.pal.base).inner_margin(margin)).show(ctx, |ui| {
            self.main_area(ui);
        });
        more::peek_widget(self, ctx);
        modal::show(self, ctx);
        account::window(self, ctx);
        account::plans::window(self, ctx);
        quick_input::show(self, ctx);
        chrome::dialogs(self, ctx);
        ssh::show(self, ctx);
        containers::show(self, ctx);
        sync::show(self, ctx);
        chrome::notifications(self, ctx);
        if self.custom_frame {
            chrome::window_edges(self, ctx);
        }
        self.process_actions(ctx);
        self.webview_sync(ctx, frame);
        if self.frame <= 2 {
            crate::timing_mark(&format!("frame{}_drawn", self.frame));
        }

        // Window title like VS Code: "file - folder - app".
        let title = {
            let file = self
                .active_doc_id()
                .and_then(|id| self.docs.get(&id))
                .map(|d| format!("{}{} - ", if d.is_dirty() { "● " } else { "" }, d.title()))
                .unwrap_or_default();
            let folder = self.folder.as_ref().and_then(|f| f.file_name()).map(|n| format!("{} - ", n.to_string_lossy())).unwrap_or_default();
            format!("{file}{folder}Open RustIDE")
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }

        if ctx.input(|i| i.viewport().close_requested()) {
            self.save_session();
            self.lsp.shutdown_all();
            self.chat_shutdown();
            self.testing.shutdown();
            if let Some(h) = self.ext_host.as_mut() {
                h.shutdown();
            }
        }

        // Cursor blink and background polling.
        if self.screenshot.is_some() {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(if self.last_activity.elapsed() < Duration::from_secs(30) { 100 } else { 500 }));
        }
        self.screenshot_tick(ctx);
    }
}

impl Workbench {
    fn measure_font(&mut self, ctx: &Context) {
        let fid = egui::FontId::monospace(self.font_size);
        self.char_width = ctx.fonts(|f| f.glyph_width(&fid, 'M')).max(1.0);
    }

    fn screenshot_tick(&mut self, ctx: &Context) {
        let Some(path) = self.screenshot.clone() else { return };
        let lsp_pending = self.shot_wait_lsp.map(|t| {
            // The commands beside the functions come a little after the hints.
            let has = self.active_doc().is_some_and(|d| !d.inlay.is_empty() && (!d.lenses.server.is_empty() || t.elapsed() > Duration::from_secs(20)));
            !has && t.elapsed() < Duration::from_secs(180)
        });
        let ssh_pending = self.ssh_scene_tick() || self.container_scene_tick();
        let mut tests_pending = false;
        if let Some(t) = self.shot_wait_tests {
            let c = self.testing.board.count();
            tests_pending = (self.testing.running() || self.testing.took.is_none()) && t.elapsed() < Duration::from_secs(120);
            if c.total > 0 && !self.testing.running() && self.testing.took.is_none() {
                self.actions.push(Action::Run("testing.runAll".into(), None));
            }
        }
        let debug_pending = self.shot_wait_debug.map(|t| !(self.debug.stopped() && !self.debug.variables.is_empty()) && t.elapsed() < Duration::from_secs(60));
        let market_pending = self.shot_wait_market.map(|t| {
            (self.market.searching || self.market.results.is_empty() || !self.market_idle())
                && self.market.error.is_none()
                && t.elapsed() < Duration::from_secs(30)
                // And the logos, which come after the list.
                || t.elapsed() < Duration::from_secs(6)
        });
        let mut code_pending = None;
        if let Some((start, stage, scene)) = self.shot_wait_code {
            let ready = self.active_doc().is_some_and(|d| !d.inlay.is_empty());
            let next = match (scene, stage) {
                (_, 0) if ready => {
                    if scene == "renomear" {
                        self.start_rename();
                    }
                    Some(1)
                }
                ("acoes", 1) => self.lightbulb.as_ref().map(|b| b.actions.clone()).map(|a| {
                    self.show_code_actions(a);
                    2
                }),
                ("renomear", 1) if matches!(&self.dialog, Some(Dialog::Input { action, .. }) if action == "lspRename") => {
                    self.dialog = None;
                    self.do_rename("espacos_iniciais");
                    Some(2)
                }
                ("renomear", 2) if !self.pending_rename.is_empty() => Some(3),
                _ => None,
            };
            if let Some(n) = next {
                self.shot_wait_code = Some((if n >= 2 { Instant::now() } else { start }, n, scene));
            }
            let (t, s, sc) = self.shot_wait_code.unwrap();
            let done = (sc == "acoes" && s >= 2 || sc == "renomear" && s >= 3) && t.elapsed() > Duration::from_millis(600);
            code_pending = Some(!done && start.elapsed() < Duration::from_secs(240));
        }
        let mut ext_pending = None;
        if let Some((start, ran)) = self.shot_wait_ext {
            let first = self.ext_host.as_ref().and_then(|h| h.registered.iter().min().cloned());
            ext_pending = Some(match (first, ran) {
                (Some(cmd), None) => {
                    self.actions.push(Action::Run(cmd, None));
                    self.shot_wait_ext = Some((start, Some(Instant::now())));
                    true
                }
                (_, Some(t)) => t.elapsed() < Duration::from_millis(1500),
                (None, None) => start.elapsed() < Duration::from_secs(30),
            });
        }
        let tree_pending = self.shot_wait_tree.map(|t| {
            let trees = self.ext_host.as_ref().map(|h| h.trees.as_slice()).unwrap_or(&[]);
            let ready = !trees.is_empty()
                && trees.iter().all(|v| {
                    let mut missing = Vec::new();
                    v.rows(&mut missing);
                    missing.is_empty() && v.children.contains_key("")
                });
            !ready && t.elapsed() < Duration::from_secs(30)
        });
        let web_pending = self.shot_wait_web.map(|t| {
            let items = self.ext_host.as_ref().map(|h| h.status_items.as_slice()).unwrap_or(&[]);
            let msg = items.iter().map(|s| s.text.clone()).find(|s| s.starts_with("painel ok"));
            let done = msg.is_some();
            if let Some(m) = msg.filter(|_| !self.shot_web_logged) {
                self.shot_web_logged = true;
                crate::timing_mark(&format!("webview_round_trip ({m})"));
            }
            !done && t.elapsed() < Duration::from_secs(40)
        });
        if self.frame >= 120
            && !self.shot_requested
            && web_pending != Some(true)
            && tree_pending != Some(true)
            && lsp_pending != Some(true)
            && debug_pending != Some(true)
            && !tests_pending
            && !ssh_pending
            && ext_pending != Some(true)
            && market_pending != Some(true)
            && code_pending != Some(true)
        {
            self.shot_requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
        }
        let shot = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| match e {
                Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(img) = shot {
            let [w, h] = img.size;
            let mut buf = Vec::with_capacity(w * h * 4);
            for p in &img.pixels {
                buf.extend_from_slice(&[p.r(), p.g(), p.b(), 255]);
            }
            if let Some(d) = path.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            match image::save_buffer(&path, &buf, w as u32, h as u32, image::ColorType::Rgba8) {
                Ok(()) => eprintln!("saved screenshot to {}", path.display()),
                Err(e) => eprintln!("screenshot failed: {e}"),
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn main_area(&mut self, ui: &mut egui::Ui) {
        let full = ui.max_rect();
        let gap = style::GAP;
        let panel_h = if self.panel_visible {
            if self.panel_maximized {
                full.height() - 40.0
            } else {
                self.panel_height.clamp(80.0, (full.height() - 80.0).max(80.0))
            }
        } else {
            0.0
        };
        let editor_bottom = if panel_h > 0.0 { full.max.y - panel_h - gap } else { full.max.y };
        let editor_rect = egui::Rect::from_min_max(full.min, egui::pos2(full.max.x, editor_bottom));
        self.editor_area(ui, editor_rect);
        if self.panel_visible {
            let pr = egui::Rect::from_min_max(egui::pos2(full.min.x, full.max.y - panel_h), full.max);
            // Splitter: the gap above the panel.
            let split = egui::Rect::from_min_max(egui::pos2(pr.min.x, pr.min.y - gap), egui::pos2(pr.max.x, pr.min.y));
            let resp = ui.interact(split, egui::Id::new("panel-splitter"), egui::Sense::drag());
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                ui.painter().hline(split.x_range(), split.center().y, egui::Stroke::new(gap, self.pal.focus));
            }
            if resp.dragged() {
                self.panel_height = (self.panel_height - resp.drag_delta().y).clamp(80.0, full.height() - 80.0);
                self.panel_maximized = false;
            }
            style::card_bg(ui.painter(), pr, self.pal.panel_bg);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(pr).id_salt("panel"));
            child.set_clip_rect(pr);
            panel::show(self, &mut child);
            style::card_finish(ui.painter(), pr, self.pal.base, self.pal.card_border);
        }
    }
    pub fn process_actions(&mut self, ctx: &Context) {
        let mut guard = 0;
        while !self.actions.is_empty() && guard < 64 {
            guard += 1;
            let acts = std::mem::take(&mut self.actions);
            for a in acts {
                match a {
                    Action::Run(cmd, args) => self.run_command(ctx, &cmd, args),
                    Action::Open { path, pos, preview } => self.open_path(&path, pos, preview),
                }
            }
        }
    }
}
