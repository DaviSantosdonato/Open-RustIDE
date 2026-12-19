//! Interface tests that drive the real workbench like a person: they find controls by the names a
//! screen reader hears (AccessKit), click them with the pointer, type and press keys
//! (`egui_kittest`). They run headless, with an empty profile and a throwaway folder.

use super::Workbench;
use eframe::egui::accesskit::Role;
use eframe::egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use std::path::PathBuf;
use std::sync::MutexGuard;

struct Env {
    _lock: MutexGuard<'static, ()>,
    folder: PathBuf,
    profile: PathBuf,
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
        let _ = std::fs::remove_dir_all(&self.profile);
        crate::i18n::set_english(false);
    }
}

fn setup(name: &str) -> Env {
    let lock = crate::i18n::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // An empty profile: no update check, nothing of the person's.
    let profile = std::env::temp_dir().join(format!("rustide-ui-profile-{name}-{}", std::process::id()));
    std::fs::create_dir_all(profile.join("User")).unwrap();
    std::fs::write(profile.join("User").join("settings.json"), r#"{ "update.check": false }"#).unwrap();
    std::env::set_var("OPEN_RUSTIDE_DATA_DIR", &profile);
    let folder = std::env::temp_dir().join(format!("rustide-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("notas.txt"), "ola\n").unwrap();
    Env { _lock: lock, folder, profile }
}

fn harness(folder: &std::path::Path) -> Harness<'static, Workbench> {
    let folder = folder.to_path_buf();
    let mut h = Harness::builder().with_size((1360.0, 860.0)).build_eframe(move |cc| Workbench::new(&cc.egui_ctx, Some(folder), Vec::new(), None));
    h.run_steps(6);
    h
}

#[test]
fn open_a_file_type_and_save_it() {
    let env = setup("digitar");
    let mut h = harness(&env.folder);
    h.get_by_label("notas.txt").simulate_click();
    h.run_steps(4);
    assert!(h.state().docs.values().any(|d| d.title() == "notas.txt"), "clicking the file in the explorer did not open it");

    h.get_by_label("Editor, notas.txt, linha 1").type_text("Oi, ");
    h.run_steps(3);
    // A screen reader hears the line with the cursor.
    assert_eq!(h.get_by_label("Editor, notas.txt, linha 1").value().as_deref(), Some("Oi, ola"));
    let doc = h.state().docs.values().find(|d| d.title() == "notas.txt").unwrap();
    assert_eq!(doc.ed.model.text(), "Oi, ola\n");
    assert!(doc.is_dirty());

    // What the window system sends for Ctrl+S (Cmd+S on macOS).
    let save = if cfg!(target_os = "macos") {
        Modifiers { mac_cmd: true, command: true, ..Default::default() }
    } else {
        Modifiers { ctrl: true, command: true, ..Default::default() }
    };
    h.press_key_modifiers(save, Key::S);
    h.run_steps(3);
    assert_eq!(std::fs::read_to_string(env.folder.join("notas.txt")).unwrap(), "Oi, ola\n", "Ctrl+S did not save");
}

#[test]
fn english_interface_and_the_command_palette() {
    let env = setup("paleta");
    let mut h = harness(&env.folder);
    crate::i18n::set_english(true);
    h.run_steps(3);
    // Menus and views carry English names for the screen reader too.
    for label in ["File", "Edit", "View", "Explorer (Ctrl+Shift+E)", "Search files and commands"] {
        assert!(h.query_by_label(label).is_some(), "no control named {label:?}");
    }
    assert!(!h.state().panel_visible);
    h.get_by_label("Search files and commands").simulate_click();
    h.run_steps(3);
    h.get_by_role(Role::TextInput).type_text(">Toggle Panel");
    h.run_steps(3);
    h.press_key(Key::Enter);
    h.run_steps(4);
    assert!(h.state().panel_visible, "running \"View: Toggle Panel\" from the palette did not show the panel");
}

/// Steps the app until `done` holds (background work such as search and Git answers in threads).
fn run_until(h: &mut Harness<'static, Workbench>, what: &str, done: impl Fn(&Workbench) -> bool) {
    let start = std::time::Instant::now();
    while !done(h.state()) {
        assert!(start.elapsed() < std::time::Duration::from_secs(20), "timed out waiting for {what}");
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h.run_steps(2);
}

#[test]
fn search_the_folder_from_the_side_bar() {
    let env = setup("busca");
    std::fs::write(env.folder.join("outro.txt"), "nada aqui\n").unwrap();
    let mut h = harness(&env.folder);
    h.get_by_label("Buscar (Ctrl+Shift+F)").simulate_click();
    h.run_steps(3);
    h.get_by_role(Role::TextInput).type_text("ola");
    // Searches as you type.
    run_until(&mut h, "search results", |wb| !wb.search.results.is_empty());
    let found: Vec<_> = h.state().search.results.iter().map(|f| f.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(found, ["notas.txt"]);
    // The result row is there for the pointer and the screen reader.
    h.get_by_label("ola").simulate_click();
    h.run_steps(3);
    assert!(h.state().docs.values().any(|d| d.title() == "notas.txt"), "clicking the result did not open the file");
}

#[test]
fn stage_a_change_in_source_control() {
    let env = setup("git");
    let git = |args: &[&str]| std::process::Command::new("git").args(args).current_dir(&env.folder).output().map(|o| o.status.success()).unwrap_or(false);
    if !git(&["init", "-q"]) {
        eprintln!("git not found; skipping");
        return;
    }
    assert!(git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "inicio"]));
    let mut h = harness(&env.folder);
    std::fs::write(env.folder.join("notas.txt"), "ola mundo\n").unwrap();
    h.get_by_label("Controle de versão (Ctrl+Shift+G)").simulate_click();
    run_until(&mut h, "the change to show up", |wb| wb.scm.status.changes.iter().any(|c| c.path.ends_with("notas.txt")));
    h.get_by_label("Preparar todas").simulate_click();
    run_until(&mut h, "the change to be staged", |wb| wb.scm.status.staged.iter().any(|c| c.path.ends_with("notas.txt")));
    assert!(h.state().scm.status.changes.is_empty());
}

#[test]
fn breakpoint_with_f9_and_the_debug_view() {
    let env = setup("depurar");
    let mut h = harness(&env.folder);
    h.get_by_label("notas.txt").simulate_click();
    h.run_steps(3);
    h.get_by_label("Editor, notas.txt, linha 1").focus();
    h.run_steps(1);
    h.press_key(Key::F9);
    h.run_steps(3);
    let bps: Vec<usize> = h.state().debug.breakpoints.values().flatten().copied().collect();
    assert_eq!(bps, [0], "F9 did not set a breakpoint on line 1");
    h.get_by_label("Rodar e depurar (Ctrl+Shift+D)").simulate_click();
    h.run_steps(3);
    assert!(h.query_by_label("Rodar sem depurar (Ctrl+F5)").is_some(), "the Run and Debug view did not open");
}
