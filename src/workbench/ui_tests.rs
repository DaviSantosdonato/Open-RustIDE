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

    h.get_by_label("Editor").type_text("Oi, ");
    h.run_steps(3);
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
