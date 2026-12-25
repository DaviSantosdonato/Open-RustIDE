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
    rustide_ai::keys::only_in_memory();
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

/// The scripted debug adapter built with the workspace (`cargo test --workspace` builds it).
fn fake_dap() -> Option<PathBuf> {
    // Test executables live somewhere under target/<profile>, where cargo puts the bins.
    let name = format!("fake-dap{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe().ok()?.ancestors().map(|d| d.join(&name)).find(|p| p.exists())
}

#[test]
fn watch_set_a_variable_and_a_breakpoint_condition() {
    let env = setup("inspecao");
    let Some(adapter) = fake_dap() else {
        eprintln!("fake-dap not built; skipping");
        return;
    };
    let settings = serde_json::json!({ "update.check": false, "debug.adapters": { "fake": [adapter] } });
    std::fs::write(env.profile.join("User").join("settings.json"), settings.to_string()).unwrap();
    std::fs::create_dir_all(env.folder.join(".vscode")).unwrap();
    std::fs::write(
        env.folder.join(".vscode").join("launch.json"),
        r#"{ "configurations": [{ "name": "Falso", "type": "fake", "request": "launch", "program": "demo" }] }"#,
    )
    .unwrap();
    let mut h = harness(&env.folder);
    h.get_by_label("notas.txt").simulate_click();
    h.run_steps(3);
    h.press_key(Key::F9);
    h.state_mut().debug.load_launch(&env.folder);
    h.get_by_label("Rodar e depurar (Ctrl+Shift+D)").simulate_click();
    h.run_steps(2);
    h.press_key(Key::F5);
    run_until(&mut h, "the adapter to stop", |wb| wb.debug.stopped() && !wb.debug.variables.is_empty());

    // Watch an expression: the + of the WATCH section, type, Enter.
    h.get_by_label("Adicionar expressão").simulate_click();
    h.run_steps(3);
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Expressão para inspecionar")).type_text("x");
    h.run_steps(2);
    h.press_key(Key::Enter);
    run_until(&mut h, "the watch value", |wb| wb.debug.watch_values.get("x").map(String::as_str) == Some("x = 84"));
    assert!(h.query_by_label("x: x = 84").is_some(), "the watch row is not there for a screen reader");

    // Change a variable from the keyboard: focus it, F2, replace the value, Enter.
    h.get_by_label("x: 42").focus();
    h.run_steps(1);
    h.press_key(Key::F2);
    h.run_steps(3);
    let all = if cfg!(target_os = "macos") {
        Modifiers { mac_cmd: true, command: true, ..Default::default() }
    } else {
        Modifiers { ctrl: true, command: true, ..Default::default() }
    };
    h.press_key_modifiers(all, Key::A);
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Novo valor de x")).type_text("7");
    h.run_steps(2);
    h.press_key(Key::Enter);
    run_until(&mut h, "the new value", |wb| wb.debug.variables.get(&100).is_some_and(|v| v[0].value == "7"));

    // A condition on the breakpoint (the box opens from the list of breakpoints).
    h.get_by_label("Condição do breakpoint na linha 1").simulate_click();
    h.run_steps(3);
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Parar só quando esta condição for verdadeira (linha 1)")).type_text("x > 1");
    h.run_steps(2);
    h.press_key(Key::Enter);
    h.run_steps(3);
    let opts: Vec<_> = h.state().debug.bp_options.values().map(|o| o.condition.clone()).collect();
    assert_eq!(opts, ["x > 1"]);
    h.state_mut().actions.push(super::Action::Run("workbench.action.debug.stop".into(), None));
    h.run_steps(3);
}

/// Every control a screen reader reaches has a name, in each main view.
#[test]
fn every_control_has_a_name() {
    let env = setup("nomes");
    let mut h = harness(&env.folder);
    h.get_by_label("notas.txt").simulate_click();
    h.run_steps(3);
    let mut missing = Vec::new();
    for view in [
        "Explorador (Ctrl+Shift+E)",
        "Buscar (Ctrl+Shift+F)",
        "Controle de versão (Ctrl+Shift+G)",
        "Rodar e depurar (Ctrl+Shift+D)",
        "Extensões (Ctrl+Shift+X)",
    ] {
        h.get_by_label(view).simulate_click();
        h.run_steps(3);
        let controls = h.query_all(egui_kittest::kittest::by()).filter(|n| {
            matches!(n.role(), Role::Button | Role::CheckBox | Role::TextInput | Role::MultilineTextInput | Role::ComboBox | Role::Link | Role::Slider)
        });
        for n in controls {
            let name = n.label().unwrap_or_default();
            if name.trim().is_empty() {
                missing.push(format!("{view}: {:?} {:?}", n.role(), n.value()));
            }
        }
    }
    missing.sort();
    missing.dedup();
    assert!(missing.is_empty(), "controls without a name:\n{}", missing.join("\n"));
}

fn ctrl(shift: bool) -> Modifiers {
    if cfg!(target_os = "macos") {
        Modifiers { mac_cmd: true, command: true, shift, ..Default::default() }
    } else {
        Modifiers { ctrl: true, command: true, shift, ..Default::default() }
    }
}

#[test]
fn fold_a_block_and_wrap_long_lines() {
    let env = setup("dobra");
    let long = "palavra ".repeat(60);
    std::fs::write(env.folder.join("a.rs"), format!("fn a() {{\n    let x = 1;\n    let y = 2;\n}}\n// {long}\nfn b() {{}}\n")).unwrap();
    let mut h = harness(&env.folder);
    h.get_by_label("a.rs").simulate_click();
    h.run_steps(4);
    let id = h.state().active_doc_id().unwrap();
    let rows = |h: &mut Harness<'static, Workbench>, wrap: Option<usize>| h.state_mut().docs.get_mut(&id).unwrap().view_map(wrap).count();
    let all = rows(&mut h, None);

    h.state_mut().actions.push(super::Action::Run("editor.fold".into(), None));
    h.run_steps(3);
    assert_eq!(rows(&mut h, None), all - 2, "the body of the function should be hidden");
    // The arrow keys step over what is hidden.
    h.get_by_label("Editor, a.rs, linha 1").focus();
    h.run_steps(2);
    h.press_key(Key::ArrowDown);
    h.run_steps(2);
    assert_eq!(h.state().docs[&id].ed.primary().head.line, 3);

    h.state_mut().actions.push(super::Action::Run("editor.unfoldAll".into(), None));
    h.run_steps(3);
    assert_eq!(rows(&mut h, None), all);

    h.state_mut().actions.push(super::Action::Run("editor.action.toggleWordWrap".into(), None));
    h.run_steps(3);
    assert_eq!(h.state().docs[&id].wrap, Some(true));
    h.state_mut().docs.get_mut(&id).unwrap().scroll.x = 500.0;
    h.run_steps(2);
    assert_eq!(h.state().docs[&id].scroll.x, 0.0, "a wrapped editor never scrolls sideways");
    // Going down inside the long line moves one row, not one line.
    h.state_mut().docs.get_mut(&id).unwrap().goto(rustide_text::Position::new(4, 0));
    h.run_steps(2);
    h.press_key(Key::ArrowDown);
    h.run_steps(2);
    let head = h.state().docs[&id].ed.primary().head;
    assert_eq!(head.line, 4);
    assert!(head.col > 40, "the cursor stayed at column {}", head.col);
}

#[test]
fn many_tabs_scroll_and_can_be_reordered() {
    let env = setup("abas");
    for i in 0..20 {
        std::fs::write(env.folder.join(format!("arquivo_{i:02}.txt")), "x\n").unwrap();
    }
    let mut h = harness(&env.folder);
    for i in 0..20 {
        let path = env.folder.join(format!("arquivo_{i:02}.txt"));
        h.state_mut().open_path(&path, None, false);
    }
    h.run_steps(4);
    let title = |h: &Harness<'static, Workbench>, i: usize| match &h.state().groups[0].tabs[i] {
        super::Tab::Doc(id) => h.state().docs[id].title(),
        _ => String::new(),
    };
    assert_eq!(h.state().groups[0].active, 19);
    h.state_mut().actions.push(super::Action::Run("_rustide.moveTab".into(), Some(serde_json::json!([0, 19, 0, 0]))));
    h.run_steps(3);
    assert_eq!((title(&h, 0), title(&h, 1)), ("arquivo_19.txt".into(), "arquivo_00.txt".into()));
    assert_eq!(h.state().groups[0].active, 0, "the moved tab stays active");
    // To a second group, and back: the empty group goes away.
    h.state_mut().actions.push(super::Action::Run("workbench.action.splitEditor".into(), None));
    h.run_steps(3);
    assert_eq!(h.state().groups.len(), 2);
    h.state_mut().move_tab(0, 3, 1, 0);
    assert_eq!((h.state().groups[0].tabs.len(), h.state().groups[1].tabs.len(), h.state().active_group), (19, 2, 1));
    h.state_mut().move_tab(1, 0, 0, 3);
    h.state_mut().move_tab(1, 0, 0, 0);
    assert_eq!((h.state().groups.len(), h.state().active_group), (1, 0));
    assert_eq!(h.state().groups[0].tabs.len(), 20);
    h.run_steps(2);
}

#[test]
fn go_to_a_symbol_without_a_language_server() {
    let env = setup("simbolos");
    std::fs::write(env.folder.join("a.rs"), "struct Casa;\n\nimpl Casa {\n    fn porta() {}\n}\n\nfn janela() {}\n").unwrap();
    let mut h = harness(&env.folder);
    h.get_by_label("a.rs").simulate_click();
    h.run_steps(4);
    h.press_key_modifiers(ctrl(true), Key::O);
    h.run_steps(3);
    h.get_by_label("Entrada rápida").type_text("jan");
    h.run_steps(3);
    h.press_key(Key::Enter);
    h.run_steps(4);
    let id = h.state().active_doc_id().unwrap();
    assert_eq!(h.state().docs[&id].ed.primary().head.line, 6);
}

#[test]
fn themes_show_while_choosing_and_escape_brings_the_old_one_back() {
    let env = setup("temas");
    let mut h = harness(&env.folder);
    let before = h.state().theme.name.clone();
    h.state_mut().actions.push(super::Action::Run("workbench.action.selectTheme".into(), None));
    h.run_steps(3);
    h.press_key(Key::ArrowDown);
    h.run_steps(3);
    assert_ne!(h.state().theme.name, before);
    h.press_key(Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().theme.name, before);
    assert!(h.state().quick.is_none());
}

#[test]
fn layout_settings_and_window_buttons() {
    let env = setup("janela");
    let mut h = harness(&env.folder);
    assert!(h.query_by_label("Fechar janela").is_none(), "with the system's frame there are no buttons of our own");
    h.state_mut().custom_frame = true;
    h.run_steps(2);
    for label in ["Minimizar janela", "Maximizar janela", "Fechar janela"] {
        assert!(h.query_by_label(label).is_some(), "no {label:?}");
    }
    let x = |h: &Harness<'static, Workbench>| h.get_by_label("Explorador (Ctrl+Shift+E)").raw_bounds().unwrap().x0;
    assert!(x(&h) < 100.0);
    h.state_mut().settings.set_user("workbench.sideBar.location", "right".into()).unwrap();
    h.run_steps(3);
    assert!(x(&h) > 1200.0, "the activity bar should be on the right");
    h.state_mut().settings.set_user("workbench.activityBar.visible", false.into()).unwrap();
    h.run_steps(3);
    assert!(h.query_by_label("Explorador (Ctrl+Shift+E)").is_none());
    // Zen mode leaves only the editor.
    h.state_mut().actions.push(super::Action::Run("workbench.action.toggleZenMode".into(), None));
    h.run_steps(3);
    assert!(h.query_by_label("Fechar janela").is_none());
    // Its notice can be dismissed.
    h.get_by_label("Fechar aviso").simulate_click();
    h.run_steps(3);
    assert!(h.query_by_label("Fechar aviso").is_none());
}

#[test]
fn select_and_copy_in_the_terminal() {
    use eframe::egui::{pos2, Event, OutputCommand, PointerButton};
    let env = setup("terminal");
    let mut h = harness(&env.folder);
    h.state_mut().new_terminal(None);
    if h.state().terminals.is_empty() {
        eprintln!("no shell; skipping");
        return;
    }
    h.run_steps(4);
    // The shell draws its prompt when it is ready: writing before that would be erased.
    let text = |h: &Harness<'static, Workbench>| h.state().terminals[0].term.screen.lock().unwrap().text_between((0, 0), (30, 0));
    let (start, mut last, mut since) = (std::time::Instant::now(), text(&h), std::time::Instant::now());
    while start.elapsed().as_secs() < 10 && (last.trim().is_empty() || since.elapsed().as_millis() < 500) {
        std::thread::sleep(std::time::Duration::from_millis(20));
        h.step();
        let now = text(&h);
        if now != last {
            (last, since) = (now, std::time::Instant::now());
        }
    }
    // Straight to the screen, so the test does not depend on the shell.
    let paint = |h: &Harness<'static, Workbench>| {
        let mut s = h.state().terminals[0].term.screen.lock().unwrap();
        let top = s.scrollback.len();
        assert_eq!(top, 0);
        for (i, ch) in "marca de teste".chars().enumerate() {
            s.lines[0][i].ch = ch;
        }
    };
    let area = h.ctx.read_response(super::panel::terminal_id()).unwrap().rect;
    let cw = h.state().char_width;
    let (a, b) = (pos2(area.min.x + 1.0, area.min.y + 5.0), pos2(area.min.x + cw * 5.0, area.min.y + 5.0));
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    h.input_mut().events.push(Event::PointerMoved(a));
    h.step();
    h.input_mut().events.push(button(a, true));
    h.step();
    h.input_mut().events.push(Event::PointerMoved(pos2((a.x + b.x) / 2.0, a.y)));
    h.step();
    h.input_mut().events.push(Event::PointerMoved(b));
    h.step();
    h.input_mut().events.push(button(b, false));
    h.step();
    assert_eq!(h.state().terminals[0].selection, Some(((0, 0), (0, 5))));
    paint(&h);
    h.input_mut().events.push(Event::Copy);
    h.step();
    let copied = h.output().platform_output.commands.iter().any(|c| matches!(c, OutputCommand::CopyText(t) if t == "marca"));
    assert!(copied, "Ctrl+C did not copy the selection");
    assert!(h.state().terminals[0].selection.is_none());

    // The search box finds the word on the screen.
    h.state_mut().run.find = Some(super::run_more::TermFind { query: "teste".into(), ..Default::default() });
    paint(&h);
    h.step();
    assert!(h.state().run.find.as_ref().unwrap().matches.contains(&(0, 9, 14)));
}

#[test]
fn split_down_with_two_views_of_one_file_and_restore_it() {
    let env = setup("dividir");
    let text: String = (1..=300).map(|i| format!("linha {i}\n")).collect();
    std::fs::write(env.folder.join("longo.txt"), text).unwrap();
    let mut h = harness(&env.folder);
    h.state_mut().open_path(&env.folder.join("longo.txt"), None, false);
    h.run_steps(3);
    let run = |h: &mut Harness<'static, Workbench>, cmd: &str| {
        h.state_mut().actions.push(super::Action::Run(cmd.into(), None));
        h.run_steps(3);
    };
    let line = |h: &Harness<'static, Workbench>| h.state().docs.values().find(|d| d.title() == "longo.txt").unwrap().ed.primary().head.line;
    run(&mut h, "workbench.action.splitEditorDown");
    assert!(h.state().groups.len() == 2 && h.state().groups[1].below && h.state().active_group == 1);
    // Each group keeps its own place in the same file.
    let id = h.state().active_doc_id().unwrap();
    h.state_mut().docs.get_mut(&id).unwrap().goto(rustide_text::Position::new(250, 0));
    h.run_steps(4);
    let far = h.state().docs[&id].scroll.y;
    assert!(far > 1000.0);
    run(&mut h, "workbench.action.focusPreviousGroup");
    assert_eq!((h.state().active_group, line(&h)), (0, 0));
    assert!(h.state().docs[&id].scroll.y < 1.0);
    run(&mut h, "workbench.action.focusNextGroup");
    assert_eq!((h.state().active_group, line(&h)), (1, 250));
    assert_eq!(h.state().docs[&id].scroll.y, far);
    // To the right of the column, not in the middle of it.
    run(&mut h, "workbench.action.focusPreviousGroup");
    run(&mut h, "workbench.action.splitEditor");
    assert_eq!(h.state().groups.iter().map(|g| g.below).collect::<Vec<_>>(), [false, true, false]);
    assert_eq!(h.state().active_group, 2);
    // Closing the top one of a column leaves the bottom one in its place.
    h.state_mut().close_tab(0, 0, false);
    h.run_steps(2);
    assert_eq!(h.state().groups.iter().map(|g| g.below).collect::<Vec<_>>(), [false, false]);
    run(&mut h, "workbench.action.splitEditorDown");
    h.state_mut().save_session();
    let again = Harness::builder().with_size((1360.0, 860.0)).build_eframe(move |cc| Workbench::new(&cc.egui_ctx, None, Vec::new(), None));
    assert_eq!(again.state().groups.iter().map(|g| g.below).collect::<Vec<_>>(), [false, false, true], "the layout was not restored");
    assert_eq!(again.state().active_group, 2);
}

#[test]
fn split_terminals_side_by_side() {
    let env = setup("terminais");
    let mut h = harness(&env.folder);
    h.state_mut().new_terminal(None);
    if h.state().terminals.is_empty() {
        eprintln!("no shell; skipping");
        return;
    }
    h.run_steps(3);
    let whole = h.ctx.read_response(super::panel::terminal_id()).unwrap().rect;
    h.state_mut().split_terminal();
    h.state_mut().new_terminal(None);
    h.state_mut().active_terminal = 1;
    h.run_steps(3);
    let half = h.ctx.read_response(super::panel::terminal_id()).unwrap().rect;
    assert!(half.width() < whole.width() * 0.55 && half.min.x > whole.min.x + half.width(), "{whole:?} {half:?}");
    let s = h.state_mut();
    assert_eq!((s.terminal_panes(0), s.terminal_panes(1), s.terminal_panes(2)), (0..2, 0..2, 2..3));
    s.run_command(&Default::default(), "workbench.action.terminal.focusNextPane", None);
    assert_eq!(s.active_terminal, 0);
    s.remove_terminal(0);
    assert_eq!((s.terminals.len(), s.terminal_panes(0), s.active_terminal), (2, 0..1, 0));
    h.run_steps(2);
}

/// Profiles: a new one starts from the one in use, keeps its own settings and goes to the trash.
#[test]
fn profiles_keep_their_own_settings() {
    let env = setup("perfis");
    let mut h = harness(&env.folder);
    let run = |h: &mut Harness<'static, Workbench>, cmd: &str| {
        h.state_mut().actions.push(super::Action::Run(cmd.into(), None));
        h.run_steps(4);
    };
    run(&mut h, "workbench.profiles.actions.createProfile");
    h.get_by_label("Começar com o que está em uso").simulate_click();
    h.run_steps(4);
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Nome do perfil")).type_text("Aulas");
    h.run_steps(2);
    h.press_key(Key::Enter);
    h.run_steps(4);
    let own = env.profile.join("User").join("profiles").join("Aulas");
    assert_eq!(h.state().settings.user_file, own.join("settings.json"));
    assert_eq!(h.state().settings.get("update.check"), false, "copied from the default profile");
    h.state_mut().settings.set_user("editor.tabSize", serde_json::json!(3)).unwrap();

    // The name in the status bar opens the list.
    h.get_by_label("Aulas").simulate_click();
    h.run_steps(4);
    h.get_by_label("Padrão").simulate_click();
    h.run_steps(4);
    assert_eq!(h.state().settings.get("editor.tabSize"), 4);
    h.state_mut().switch_profile(Some("Aulas"));
    assert_eq!(h.state().settings.get("editor.tabSize"), 3);

    h.state_mut().ask_delete_profile("Aulas");
    h.run_steps(4);
    assert!(own.exists(), "it asks first");
    h.state_mut().dialog = None;
    h.state_mut().delete_profile(&own);
    h.run_steps(3);
    assert!(!own.exists() && env.profile.join("trash").exists());
    assert_eq!(h.state().settings.user_file, env.profile.join("User").join("settings.json"));
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        if e.path().is_dir() {
            copy_dir(&e.path(), &to.join(e.file_name()));
        } else {
            std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
}

/// VS Code's own CSS extension, as it is on this computer, giving suggestions and problems.
#[test]
#[ignore = "needs VS Code and Node installed"]
fn the_css_extension_of_vscode_works_here() {
    let env = setup("css");
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("Windows only")).join("Programs").join("Microsoft VS Code");
    let inside = |d: PathBuf| d.join("resources").join("app").join("extensions").join("css-language-features");
    let from = std::fs::read_dir(&local).unwrap().flatten().map(|e| inside(e.path())).chain([inside(local.clone())]).find(|p| p.exists()).expect("VS Code");
    copy_dir(&from, &env.profile.join("extensions").join("vscode.css-language-features"));
    std::fs::write(env.folder.join("a.css"), ".x {\n  colr: blue;\n  \n}\n").unwrap();
    let mut h = harness(&env.folder);
    h.get_by_label("a.css").simulate_click();
    run_until(&mut h, "its diagnostics", |wb| wb.docs.values().any(|d| d.diagnostics.iter().any(|x| x.message.contains("colr"))));
    let id = h.state().active_doc_id().unwrap();
    h.state_mut().docs.get_mut(&id).unwrap().ed.set_cursor(rustide_text::Position::new(2, 2), false);
    h.run_steps(2);
    let label = "Editor, a.css, linha 3";
    h.get_by_label(label).focus();
    h.get_by_label(label).type_text("displ");
    run_until(&mut h, "its suggestions", |wb| wb.completion.as_ref().is_some_and(|c| c.items.iter().any(|i| i.label == "display" && i.range.is_some())));
    h.press_key(Key::Enter);
    h.run_steps(3);
    assert!(h.state().docs[&id].ed.model.line(2).starts_with("  display: "), "{}", h.state().docs[&id].ed.model.text());
    h.state_mut().ext_host.as_mut().unwrap().shutdown();
}

#[test]
fn enter_accepts_a_suggestion() {
    let env = setup("sugestao");
    let mut h = harness(&env.folder);
    std::fs::write(env.folder.join("a.txt"), "palavra_longa\n\n").unwrap();
    h.state_mut().open_path(&env.folder.join("a.txt"), Some(rustide_text::Position::new(1, 0)), false);
    h.run_steps(3);
    h.get_by_label("Editor, a.txt, linha 2").focus();
    h.get_by_label("Editor, a.txt, linha 2").type_text("pal");
    run_until(&mut h, "a word of the file", |wb| wb.completion.is_some());
    h.press_key(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state_mut().active_doc().unwrap().ed.model.text(), "palavra_longa\npalavra_longa\n");
}

/// An extension with code, from its `package.json` to what shows on screen: decorations, a menu
/// entry, a choice box, a message with buttons, a setting and a text that is not a file.
#[test]
fn an_extension_changes_the_editor() {
    if rustide_rpc::which("node").is_none() {
        return;
    }
    let env = setup("extensao");
    let dir = env.profile.join("extensions").join("t.demo-1.0.0");
    std::fs::create_dir_all(&dir).unwrap();
    let package = r#"{ "name": "demo", "publisher": "t", "version": "1.0.0", "main": "./main.js", "engines": { "vscode": "*" },
      "activationEvents": ["onStartupFinished"],
      "contributes": {
        "commands": [{ "command": "demo.escolher", "title": "Escolher uma fruta" }, { "command": "demo.oculto", "title": "Comando oculto" }],
        "menus": {
          "editor/context": [
            { "command": "demo.escolher", "when": "resourceExtname =~ /^\\.txt$/ && demo.pronto", "group": "navigation" },
            { "command": "demo.oculto", "when": "resourceExtname == .rs" }
          ],
          "commandPalette": [{ "command": "demo.oculto", "when": "false" }]
        }
      } }"#;
    std::fs::write(dir.join("package.json"), package).unwrap();
    let code = r##"
const vscode = require('vscode');
exports.activate = async (context) => {
  vscode.commands.executeCommand('setContext', 'demo.pronto', true);
  const mark = vscode.window.createTextEditorDecorationType({ backgroundColor: '#ff000040', after: { contentText: ' <- aqui' } });
  const paint = (e) => e && e.setDecorations(mark, [new vscode.Range(0, 0, 0, 3)]);
  vscode.window.onDidChangeActiveTextEditor(paint);
  paint(vscode.window.activeTextEditor);
  vscode.workspace.registerTextDocumentContentProvider('demo', { provideTextDocumentContent: (uri) => 'texto de ' + uri.path });
  const changes = [];
  vscode.workspace.onDidChangeTextDocument((e) => changes.push(...e.contentChanges.map((c) => `${c.range.start.character}+${c.text}`)));
  context.subscriptions.push(vscode.commands.registerCommand('demo.escolher', async () => {
    const fruta = await vscode.window.showQuickPick(['uva', { label: 'pera', description: 'verde' }], { placeHolder: 'Qual fruta?' });
    const resposta = await vscode.window.showWarningMessage(`Gravar ${fruta.label || fruta}?`, 'Gravar', 'Deixar');
    if (resposta !== 'Gravar') return;
    await vscode.workspace.getConfiguration().update('editor.tabSize', 3, vscode.ConfigurationTarget.Global);
    await context.globalState.update('fruta', fruta.label || fruta);
    const doc = await vscode.workspace.openTextDocument(vscode.Uri.parse('demo:/' + context.globalState.get('fruta') + '.txt'));
    await vscode.window.showTextDocument(doc);
    vscode.window.setStatusBarMessage('mudou: ' + changes.join(','));
  }));
};
"##;
    std::fs::write(dir.join("main.js"), code).unwrap();
    let mut h = harness(&env.folder);
    h.get_by_label("notas.txt").simulate_click();
    run_until(&mut h, "the extension to decorate the text", |wb| wb.docs.values().any(|d| d.decorations.len() == 1));
    let deco = h.state().docs.values().next().unwrap().decorations[0].clone();
    assert_eq!(deco.after.as_ref().map(|a| a.text.as_str()), Some(" <- aqui"));
    assert!(deco.background.is_some());
    h.get_by_label("Editor, notas.txt, linha 1").type_text("x");
    h.run_steps(3);

    // Its entry in the menu of the text, which only shows where its condition holds.
    run_until(&mut h, "the context the menu depends on", |wb| wb.ext_host.as_ref().is_some_and(|e| e.context.contains_key("demo.pronto")));
    let entries = h.state().ext_menu(&h.ctx, "editor/context", &|_| None);
    assert_eq!(entries.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Escolher uma fruta"]);
    assert_eq!(h.state().ext_hidden_commands(&h.ctx).into_iter().collect::<Vec<_>>(), ["demo.oculto"]);
    h.state_mut().actions.push(super::Action::Run(entries[0].command.clone(), None));

    run_until(&mut h, "the choice box", |wb| wb.quick.as_ref().is_some_and(|q| q.live.as_ref().is_some_and(|l| l.items.len() == 2)));
    h.run_steps(2);
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Qual fruta?")).type_text("ver");
    h.run_steps(3);
    // Found by what is beside the label.
    assert!(h.query_by_label("uva").is_none());
    h.press_key(Key::Enter);
    run_until(&mut h, "the message with its buttons", |wb| wb.quick.is_none() && wb.notifications.iter().any(|n| n.buttons.len() == 2));
    assert_eq!(h.state().notifications.last().unwrap().text, "Gravar pera?");
    h.run_steps(3);
    h.get_by_label("Gravar").simulate_click();
    run_until(&mut h, "the text the extension provides", |wb| wb.docs.values().any(|d| d.uri.is_some()));
    let d = h.state().docs.values().find(|d| d.uri.is_some()).unwrap();
    assert_eq!((d.title(), d.ed.model.text(), d.is_dirty()), ("pera.txt".to_string(), "texto de /pera.txt".to_string(), false));
    run_until(&mut h, "the setting", |wb| wb.settings.get("editor.tabSize") == 3);
    run_until(&mut h, "what it saw being typed", |wb| wb.ext_host.as_ref().is_some_and(|e| e.status_items.iter().any(|s| s.text == "mudou: 0+x")));
    assert!(h.state().notifications.last().unwrap().closed);
    h.state_mut().ext_host.as_mut().unwrap().shutdown();
}

#[test]
fn connect_an_ai_to_rattle_from_the_palette() {
    let env = setup("ia");
    let mut h = harness(&env.folder);
    h.state_mut().actions.push(super::Action::Run("rattle.connectAi".into(), None));
    h.run_steps(4);
    h.get_by_label("Claude Code");
    h.get_by_label("Codex");
    h.get_by_label("Outro: copiar a configuração").simulate_click();
    h.run_steps(4);
    assert!(h.query_by_label("Codex").is_none(), "the list closes");
    assert!(h.state().terminals.is_empty(), "copying must not run anything");
}

/// Runs frames until `done`, giving another process time to answer.
fn wait_for(h: &mut Harness<'static, Workbench>, what: &str, done: impl Fn(&Workbench) -> bool) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !done(h.state()) {
        assert!(std::time::Instant::now() < until, "timed out: {what}");
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// The scripted assistant of `crates/protocol-tests`, which `cargo test --workspace` builds.
fn fake_assistant() -> Option<PathBuf> {
    let exe = std::env::current_exe().unwrap();
    // Beside `deps/` or, with newer versions of cargo, a few folders up.
    let name = format!("fake-assistant{}", std::env::consts::EXE_SUFFIX);
    if let Some(f) = exe.ancestors().take(7).map(|d| d.join(&name)).find(|f| f.is_file()) {
        return Some(f);
    }
    assert!(std::env::var_os("CI").is_none(), "run with --workspace: {name} is missing");
    eprintln!("skipped: needs `cargo test --workspace`");
    None
}

#[test]
fn chat_with_an_assistant_and_take_a_suggestion() {
    let Some(fake) = fake_assistant() else { return };
    let env = setup("chat");
    let user = env.profile.join("User").join("settings.json");
    std::fs::write(&user, serde_json::json!({"update.check": false, "ai.claude.path": fake}).to_string()).unwrap();
    // A folder does not choose the program that runs.
    std::fs::create_dir_all(env.folder.join(".vscode")).unwrap();
    std::fs::write(env.folder.join(".vscode").join("settings.json"), r#"{ "ai.claude.path": "outro", "ai.inlineSuggestions": "auto" }"#).unwrap();
    let mut h = harness(&env.folder);
    h.get_by_label("notas.txt").simulate_click();
    h.run_steps(4);

    h.get_by_label("Mostrar ou esconder o chat (Ctrl+Alt+I)").simulate_click();
    h.run_steps(4);
    h.get_by_label("Mensagem para a IA").type_text("mude as notas");
    h.run_steps(3);
    h.press_key(Key::Enter);
    h.run_steps(3);
    // The first time in a folder nothing starts before a yes.
    assert!(h.state().chat.entries.is_empty() && h.state().chat.untrusted.is_some());
    h.get_by_label("Confio, continuar").simulate_click();
    wait_for(&mut h, "the permission", |w| !w.chat.asked.is_empty());
    let notes = || std::fs::read_to_string(env.folder.join("notas.txt")).unwrap();
    assert_eq!(notes(), "ola\n");
    h.get_by_label("Permitir").simulate_click();
    wait_for(&mut h, "the end of the answer", |w| w.chat.busy.is_none());
    assert_eq!(notes(), "mudou\n");
    let texts = format!("{:?}", h.state().chat.entries);
    assert!(texts.contains("Pronto.") && texts.contains("notas.txt"), "{texts}");
    assert!(h.query_by_label("Editar notas.txt").is_some(), "the change is shown");

    // What the answer changed goes back at once, and can be made again.
    for (button, text) in [("Desfazer", "ola\n"), ("Refazer", "mudou\n")] {
        h.get_by_label(button).simulate_click();
        h.run_steps(4);
        assert_eq!(notes(), text);
    }

    // The conversation is kept, and opens again.
    h.get_by_label("Nova conversa").simulate_click();
    h.run_steps(3);
    assert!(h.state().chat.entries.is_empty());
    h.get_by_label("Conversas anteriores").simulate_click();
    h.run_steps(3);
    h.press_key(Key::Enter);
    h.run_steps(4);
    assert!(format!("{:?}", h.state().chat.entries).contains("Pronto."));

    // A suggestion ahead of the cursor: nothing is written before Tab.
    let id = h.state().active_doc_id().unwrap();
    let text = |w: &Workbench| w.docs[&id].ed.model.text();
    let line = h.state().docs[&id].title();
    // The editor shows what the assistant wrote.
    wait_for(&mut h, "the changed file", |w| text(w) == "mudou\n");
    h.get_by_label("Mensagem para a IA").focus();
    h.run_steps(2);
    h.press_key(Key::Escape);
    h.run_steps(3);
    let editor = format!("Editor, {line}, linha 1");
    assert!(h.get_by_label(&editor).is_focused(), "Esc in the chat goes back to the text");
    let before = text(h.state());
    h.state_mut().suggest_now();
    wait_for(&mut h, "the suggestion", |w| w.ghost(id).is_some());
    assert_eq!(text(h.state()), before);
    h.press_key(Key::Escape);
    h.run_steps(2);
    assert_eq!(text(h.state()), before);
    assert!(h.state().ghost(id).is_none(), "Esc did not dismiss it");
    h.state_mut().suggest_now();
    wait_for(&mut h, "the suggestion", |w| w.ghost(id).is_some());
    h.press_key(Key::Tab);
    h.run_steps(2);
    assert_eq!(text(h.state()), format!("mundo\nfim{before}"));
}

/// "Corrigir com a IA" with the Claude Code of this computer, and the person's own account.
fn fix_project(name: &str) -> (Env, PathBuf) {
    let env = setup(name);
    let code = env.folder.join("contas.py");
    std::fs::write(
        &code,
        "def com_desconto(preco, desconto):\n    \"\"\"O preço com o desconto, em porcento. Nunca fica negativo.\"\"\"\n    return preco - desconto\n",
    )
    .unwrap();
    std::fs::write(
        env.folder.join("test_contas.py"),
        "import unittest\nfrom contas import com_desconto\n\nclass Contas(unittest.TestCase):\n    def test_desconto(self):\n        self.assertEqual(com_desconto(200, 10), 180)\n\n    def test_sem_desconto(self):\n        self.assertEqual(com_desconto(50, 0), 50)\n",
    )
    .unwrap();
    (env, code)
}

/// Answers as a careful person would: changes to the files of the project, and running its tests.
fn follow_fix(h: &mut Harness<'static, Workbench>, limit: u64) {
    let start = std::time::Instant::now();
    let mut asked = 0;
    while h.state().chat.busy.is_some() {
        assert!(start.elapsed().as_secs() < limit, "the answer did not end: {:#?}", h.state().chat.entries);
        if let Some(a) = h.state().chat.asked.first() {
            let what = format!("{:?}", a.ask);
            let good = what.contains("kind: Edit") || what.contains("unittest") || what.contains("test_contas");
            eprintln!("{} {what}", if good { "yes" } else { "no" });
            asked += 1;
            let before = h.state().chat.asked.len();
            h.run_steps(3);
            h.get_by_label(if good { "Permitir" } else { "Recusar" }).simulate_click();
            h.run_steps(3);
            assert!(h.state().chat.asked.len() < before || h.state().chat.asked.is_empty(), "the answer was not taken");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        h.step();
    }
    h.run_steps(4);
    eprintln!("{:?} {asked} questions\n{:#?}", start.elapsed(), h.state().chat.entries);
    assert!(!h.state().chat.entries.iter().any(|e| matches!(e, super::chat::Entry::Error(_) | super::chat::Entry::Login | super::chat::Entry::Missing)));
}

/// From a test that fails to the same test passing, all by the screen; then the change is undone.
#[test]
#[ignore = "needs Claude Code signed in, and uses the account"]
fn a_real_assistant_fixes_a_test() {
    let (env, code) = fix_project("ia-teste");
    let before = std::fs::read_to_string(&code).unwrap();
    let mut h = harness(&env.folder);
    h.state_mut().actions.push(super::Action::Run("workbench.view.testing.focus".into(), None));
    wait_ssh(&mut h, "the tests", &|w| w.testing.board.count().total == 2);
    let run = |h: &mut Harness<'static, Workbench>| {
        h.state_mut().testing.took = None;
        h.state_mut().actions.push(super::Action::Run("testing.runAll".into(), None));
        wait_ssh(h, "the results", &|w| !w.testing.running() && w.testing.took.is_some());
        let c = h.state().testing.board.count();
        (c.passed, c.failed)
    };
    assert_eq!(run(&mut h), (1, 1));
    h.get_by_label_contains("Corrigir com a IA").simulate_click();
    h.run_steps(4);
    h.get_by_label("Confio, continuar").simulate_click();
    h.run_steps(3);
    follow_fix(&mut h, 240);
    let after = std::fs::read_to_string(&code).unwrap();
    assert_ne!(after, before);
    assert_eq!(run(&mut h), (2, 0), "{after}");
    h.get_by_label("Desfazer").simulate_click();
    h.run_steps(4);
    assert_eq!(std::fs::read_to_string(&code).unwrap(), before);
}

/// From the menu of the code, with an error that a language server gave.
#[test]
#[ignore = "needs Claude Code signed in, and uses the account"]
fn a_real_assistant_fixes_an_error() {
    let (env, code) = fix_project("ia-erro");
    std::fs::write(&code, "def com_desconto(preco, desconto):\n    return preco - preco * descnto / 100\n").unwrap();
    let mut h = harness(&env.folder);
    h.get_by_label("contas.py").simulate_click();
    h.run_steps(4);
    let at = rustide_lsp::Range { start: (1, 27), end: (1, 34) };
    let d = rustide_lsp::Diagnostic {
        range: at,
        severity: rustide_lsp::Severity::Error,
        message: "\"descnto\" is not defined".into(),
        source: "teste".into(),
        code: String::new(),
        raw: serde_json::Value::Null,
    };
    h.state_mut().set_diagnostics(&code, "teste", vec![d]);
    let id = h.state().active_doc_id().unwrap();
    h.state_mut().docs.get_mut(&id).unwrap().ed.set_cursor(rustide_text::Position::new(1, 30), false);
    h.state_mut().chat_command("chat.fix", None);
    h.run_steps(4);
    h.get_by_label("Confio, continuar").simulate_click();
    h.run_steps(3);
    follow_fix(&mut h, 240);
    let after = std::fs::read_to_string(&code).unwrap();
    assert!(after.contains("desconto / 100") && !after.contains("descnto"), "{after}");
    wait_for(&mut h, "the changed file", |w| w.docs[&id].ed.model.text() == after);
}

fn account_page(env: &Env, panel: &str) -> Harness<'static, Workbench> {
    let settings = serde_json::json!({"update.check": false, "ai.openworld.url": panel});
    std::fs::write(env.profile.join("User").join("settings.json"), settings.to_string()).unwrap();
    let mut h = harness(&env.folder);
    h.state_mut().providers_open(None);
    h.run_steps(4);
    h.get_by_label("Open World").simulate_click();
    h.run_steps(4);
    h
}

fn sign(h: &mut Harness<'static, Workbench>, button: &str, name: &str, password: &str) {
    h.state_mut().providers.account.name = name.into();
    h.state_mut().providers.account.password = password.into();
    h.run_steps(2);
    // The page behind the window has one of the same name.
    h.get_all_by_label(button).last().unwrap().simulate_click();
    h.run_steps(2);
}

/// Opens the window of the account and waits for it to know what the panel takes.
fn open_account(h: &mut Harness<'static, Workbench>, button: &str, title: &str) {
    h.get_by_label(button).simulate_click();
    h.run_steps(2);
    wait_label(h, title);
    wait_label(h, "A senha vai só para");
}

fn wait_label(h: &mut Harness<'static, Workbench>, text: &str) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while h.query_by_label_contains(text).is_none() {
        assert!(std::time::Instant::now() < until, "never shown: {text}");
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run_steps(1);
    }
    // What just showed up may still move the rest.
    h.run_steps(3);
}

/// Open World: making an account, its credit, a code, signing out.
#[test]
fn an_account_from_sign_up_to_sign_out() {
    use rustide_protocol_tests::service::Service;
    let env = setup("conta");
    let s = Service::start();
    let root = s.url.trim_end_matches("/v1").to_string();
    let mut h = account_page(&env, &root);
    let world = rustide_ai::service("openworld").unwrap();

    open_account(&mut h, "Criar conta", "Crie sua conta");
    sign(&mut h, "Criar conta", "ana", "curta");
    wait_label(&mut h, "pelo menos 8");
    assert!(s.bodies("/api/user/register").is_empty(), "a short password was sent");
    sign(&mut h, "Criar conta", "dono", "senha-boa");
    wait_label(&mut h, "Esse nome já tem dono");
    assert!(h.query_by_label_contains("Continuar com").is_none(), "a sign-in the panel does not have");
    h.get_by_label("Já tem conta? Entrar").simulate_click();
    h.run_steps(3);
    sign(&mut h, "Entrar", "ana", "senha-ruim");
    wait_label(&mut h, "Nome ou senha não conferem");
    sign(&mut h, "Entrar", "dois", "senha-boa");
    wait_label(&mut h, "um passo que só o site tem");
    assert!(rustide_ai::keys::find(world).is_none());

    h.get_by_label("Ainda não tem conta? Criar uma").simulate_click();
    h.run_steps(3);
    sign(&mut h, "Criar conta", "ana", "senha-boa");
    wait_label(&mut h, "Crédito: US$ 1,50");
    assert!(!h.state().providers.account.open, "the window stayed");
    assert_eq!(rustide_ai::keys::find(world).unwrap().0 .0, "sk-panel");
    assert!(h.state().providers.account.password.is_empty(), "the password stayed");
    wait_for(&mut h, "the models", |w| w.chat.prefs.models.contains_key("openworld"));

    // Until they are on sale, the plans are only announced.
    assert!(h.query_by_label("Ver planos").is_none() && h.query_by_label_contains("Assinaturas: Em breve").is_some());
    h.get_by_label("Resgatar código").simulate_click();
    h.run_steps(4);
    assert!(h.query_by_label("Assinaturas em breve").is_some() && h.query_by_label("Assinar o Plus").is_none());
    h.state_mut().providers.account.plans = false;
    h.state_mut().providers.account.on_sale = true;
    h.run_steps(4);
    h.get_by_label("Ver planos").simulate_click();
    h.run_steps(3);
    wait_label(&mut h, "por um preço fixo");
    let code = |h: &mut Harness<'static, Workbench>, c: &str| {
        h.state_mut().providers.account.code = c.into();
        h.run_steps(2);
        h.get_by_label("Resgatar").simulate_click();
        h.run_steps(2);
    };
    code(&mut h, "errado");
    // The stand-in knows the session by the same word as the good key.
    wait_label(&mut h, "O código não foi aceito");
    code(&mut h, "presente");
    wait_label(&mut h, "Crédito: US$ 2,50");

    // A plan: nothing is spent before the person confirms.
    assert!(h.query_by_label("Assinar o Pro").is_none() && h.query_by_label_contains("Faltam US$ 6,50").is_some());
    h.get_by_label("Assinar o Plus").simulate_click();
    h.run_steps(3);
    assert!(s.bodies("/api/subscription/balance/pay").is_empty(), "bought without asking");
    h.get_by_label("Pagar US$ 1,00").simulate_click();
    h.run_steps(2);
    wait_label(&mut h, "Você assinou o plano Plus");
    wait_label(&mut h, "Crédito: US$ 1,50");
    assert!(h.query_by_label_contains("Restam US$ 1,00 de US$ 1,20").is_some());
    h.get_by_label("Fechar (Esc)").simulate_click();
    h.run_steps(3);
    assert!(h.query_by_label("Assinar o Plus").is_none(), "the window of the plans stayed");

    let on_disk = std::fs::read_to_string(env.profile.join("User").join("chat").join("prefs.json")).unwrap();
    assert!(!on_disk.contains("sk-panel") && !on_disk.contains("senha-boa"), "a secret went to a file: {on_disk}");
    h.get_by_label("Modelo A").simulate_click();
    h.run_steps(4);
    assert!(h.state().chat.visible && h.state().chat.model_label() == "Modelo A");

    // Another day: the credit comes with the key alone.
    drop(h);
    let mut h = account_page_again(&env);
    wait_label(&mut h, "Crédito: US$ 0,50");
    assert!(h.query_by_label_contains("Seu plano, na última entrada: Plus").is_some(), "the plan was forgotten");
    // The plans take a session: signing in comes first, and then they show.
    h.state_mut().providers.account.on_sale = true;
    h.run_steps(2);
    open_account(&mut h, "Ver planos", "Entre na sua conta");
    sign(&mut h, "Entrar", "ana", "senha-boa");
    wait_label(&mut h, "por um preço fixo");
    h.get_by_label("Fechar (Esc)").simulate_click();
    h.run_steps(3);
    h.get_by_label("Sair da conta").simulate_click();
    h.run_steps(4);
    assert!(rustide_ai::keys::find(world).is_none() && !h.state().chat.prefs.urls.contains_key("openworld"));
    assert!(h.query_by_label("Já tenho conta").is_some());
}

/// The window with everything: terms, a code by e-mail, the browser, a key.
#[test]
fn the_account_window_with_email_and_browser() {
    use rustide_protocol_tests::service::Service;
    let env = setup("conta-email");
    let s = Service::start();
    s.logins.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut h = account_page(&env, s.url.trim_end_matches("/v1"));
    open_account(&mut h, "Criar conta", "Crie sua conta");
    let google = |h: &mut Harness<'static, Workbench>| {
        h.get_by_label("Continuar com Google").simulate_click();
        h.run_steps(2);
    };
    google(&mut h);
    wait_label(&mut h, "leia e aceite os termos");
    assert!(s.bodies("/api/oauth/state").is_empty(), "the terms were skipped");
    assert!(h.query_by_label("Continuar com GitHub").is_some());
    sign(&mut h, "Criar conta", "ana@exemplo.com", "senha-boa");
    wait_label(&mut h, "leia e aceite os termos");
    h.state_mut().providers.account.accept = true;

    google(&mut h);
    wait_label(&mut h, "Termine de entrar no navegador");
    wait_for(&mut h, "the sign-in to start", |_| !s.bodies("/api/oauth/state").is_empty());
    h.get_by_label("Cancelar").simulate_click();
    h.run_steps(3);

    sign(&mut h, "Criar conta", "ana", "senha-boa");
    wait_label(&mut h, "Escreva o seu e-mail");
    sign(&mut h, "Criar conta", "ana@exemplo.com", "senha-boa");
    wait_label(&mut h, "Mandamos um código para ana@exemplo.com");
    h.state_mut().providers.account.mail_code = "000000".into();
    sign(&mut h, "Criar conta", "ana@exemplo.com", "senha-boa");
    wait_label(&mut h, "O código do e-mail não confere");
    h.state_mut().providers.account.mail_code = "123456".into();
    sign(&mut h, "Criar conta", "ana@exemplo.com", "senha-boa");
    wait_label(&mut h, "Crédito: US$ 1,50");
    h.get_by_label("Sair da conta").simulate_click();
    h.run_steps(4);

    // Escape closes it and forgets the password; a key goes on the page, as any other service's.
    open_account(&mut h, "Já tenho conta", "Entre na sua conta");
    h.state_mut().providers.account.password = "senha-boa".into();
    h.press_key(eframe::egui::Key::Escape);
    h.run_steps(3);
    assert!(!h.state().providers.account.open && h.state().providers.account.password.is_empty());
    open_account(&mut h, "Já tenho conta", "Entre na sua conta");
    h.get_by_label("Tenho uma chave").simulate_click();
    h.run_steps(4);
    assert!(!h.state().providers.account.open && h.query_by_label("Conectar").is_some());
}

fn account_page_again(env: &Env) -> Harness<'static, Workbench> {
    let mut h = harness(&env.folder);
    h.state_mut().providers_open(rustide_ai::Provider::from_id("openworld"));
    h.run_steps(4);
    h
}

/// The account shows up without a panel too, and says why it cannot be opened yet.
#[test]
fn no_panel_says_so() {
    let env = setup("sem-painel");
    let mut h = harness(&env.folder);
    h.state_mut().providers_open(None);
    h.run_steps(4);
    if !rustide_ai::account::PANEL.is_empty() {
        return;
    }
    h.get_by_label("Open World").simulate_click();
    h.run_steps(4);
    assert!(h.query_by_label("Assinaturas: em breve").is_some());
    h.get_by_label("Criar conta").simulate_click();
    h.run_steps(4);
    for name in ["Google", "GitHub", "GitLab"] {
        assert!(h.query_by_label(&format!("Continuar com {name}")).is_some(), "{name} is missing");
    }
    h.get_by_label("Continuar com GitLab").simulate_click();
    h.run_steps(4);
    assert!(h.state().providers.account.open && h.query_by_label_contains("ainda não está no ar").is_some());
}

/// The same against a real panel, with a model: `OPEN_WORLD_PANEL=http://localhost:3999 cargo test
/// a_real_panel -- --ignored`. Makes an account there.
#[test]
#[ignore]
fn a_real_panel() {
    let env = setup("painel-de-verdade");
    let mut h = account_page(&env, &std::env::var("OPEN_WORLD_PANEL").expect("OPEN_WORLD_PANEL"));
    let name = format!("t{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis());
    open_account(&mut h, "Criar conta", "Crie sua conta");
    sign(&mut h, "Criar conta", &name, &format!("senha-{name}"));
    wait_label(&mut h, "Crédito: US$ 0,00");
    wait_for(&mut h, "the models", |w| w.chat.prefs.models.contains_key("openworld"));
    let models = h.state().chat.prefs.models["openworld"].clone();
    println!("{models:?}");
    h.state_mut().providers.account.code = "nao-existe".into();
    h.run_steps(2);
    h.get_by_label("Resgatar").simulate_click();
    h.run_steps(2);
    wait_for(&mut h, "an answer about the code", |w| !w.providers.account.error_text().is_empty());
    println!("{}", h.state().providers.account.error_text());

    // No credit: the chat says so, in words a person understands.
    h.get_by_label(&models[0].name).simulate_click();
    h.run_steps(4);
    h.state_mut().chat.input = "oi".into();
    h.state_mut().chat_send();
    h.state_mut().chat_trust(true);
    wait_label(&mut h, "O seu crédito no Open World acabou");
}

/// The page of providers, a model of a service at work in the chat, and Ctrl+I.
#[test]
fn choose_a_provider_with_a_key_and_edit_in_place() {
    use rustide_protocol_tests::service::Service;
    let env = setup("provedor");
    let s = Service::start();
    let mut h = harness(&env.folder);
    h.get_by_label("notas.txt").simulate_click();
    h.run_steps(4);
    h.state_mut().providers_open(None);
    h.run_steps(4);
    for name in ["OpenRouter", "Claude (Anthropic)", "GPT (OpenAI)", "Gemini (Google)"] {
        assert!(h.query_by_label(name).is_some(), "{name} is not on the page");
    }
    h.get_by_label("Buscar provedor").type_text("outro end");
    h.run_steps(3);
    assert!(h.query_by_label("OpenRouter").is_none());
    h.get_by_label("Outro endereço").simulate_click();
    h.run_steps(3);
    let connect = |h: &mut Harness<'static, Workbench>, url: &str, key: &str| {
        h.state_mut().providers.url = url.into();
        h.state_mut().providers.key = key.into();
        h.run_steps(2);
        h.get_by_label("Conectar").simulate_click();
        h.run_steps(2);
    };
    connect(&mut h, "http://exemplo.com/v1", "boa");
    assert!(h.query_by_label("O endereço precisa começar com https:// (ou ser deste computador).").is_some(), "an open address was taken");
    connect(&mut h, &s.url, "ruim");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while h.query_by_label_contains("A chave não foi aceita").is_none() {
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run_steps(1);
    }
    let custom = rustide_ai::service("custom").unwrap();
    assert!(rustide_ai::keys::find(custom).is_none(), "a key that does not work is not kept");
    connect(&mut h, &s.url, "boa");
    wait_for(&mut h, "the models", |w| w.chat.prefs.models.contains_key("custom"));
    assert!(rustide_ai::keys::find(custom).is_some() && h.state().providers.key.is_empty());
    h.get_by_label("Modelo A").simulate_click();
    h.run_steps(4);
    assert!(h.state().chat.visible && h.state().chat.model_label() == "Modelo A");
    let on_disk = std::fs::read_to_string(env.profile.join("User").join("chat").join("prefs.json")).unwrap();
    assert!(!on_disk.contains("boa"), "the key went to a file: {on_disk}");

    // The chat works with it, permission included.
    h.state_mut().chat.input = "mude as notas".into();
    h.state_mut().chat_send();
    h.state_mut().chat_trust(true);
    wait_for(&mut h, "the permission", |w| !w.chat.asked.is_empty());
    let notes = || std::fs::read_to_string(env.folder.join("notas.txt")).unwrap();
    assert_eq!(notes(), "ola\n");
    h.get_by_label("Permitir").simulate_click();
    wait_for(&mut h, "the end of the answer", |w| w.chat.busy.is_none());
    assert_eq!(notes(), "mudou\n");

    // Ctrl+I: nothing is written before a yes, and one undo takes it back.
    let file = env.folder.join("notas.txt");
    h.state_mut().open_path(&file, None, false);
    wait_for(&mut h, "the changed file", |w| w.active_doc_id().is_some_and(|i| w.docs[&i].ed.model.text() == "mudou\n"));
    let id = h.state().active_doc_id().unwrap();
    let text = |h: &Harness<'static, Workbench>| h.state().docs[&id].ed.model.text();
    h.state_mut().chat_command("inlineChat.start", None);
    h.run_steps(4);
    h.get_by_label("O que mudar aqui?").type_text("troque");
    h.run_steps(2);
    h.press_key(Key::Enter);
    wait_for(&mut h, "the edit", |w| w.inline_edit.as_ref().is_some_and(|e| e.new.is_some()));
    assert_eq!(text(&h), "mudou\n");
    h.get_by_label("Aceitar").simulate_click();
    h.run_steps(3);
    assert_eq!(text(&h), "LINHA NOVA\n");
    h.state_mut().docs.get_mut(&id).unwrap().ed.undo();
    assert_eq!(text(&h), "mudou\n");
    h.run_steps(2);
    h.state_mut().chat_command("inlineChat.start", None);
    h.run_steps(4);
    h.press_key(Key::Escape);
    h.run_steps(3);
    assert!(h.state().inline_edit.is_none(), "Esc did not close it");
    assert_eq!(text(&h), "mudou\n");
}

/// Open-LLMs, which takes only text: from its page to a file changed after a yes.
#[test]
fn open_llms_changes_a_file_with_permission() {
    let env = setup("openllms");
    let s = rustide_protocol_tests::service::Service::open_llms();
    let mut h = harness(&env.folder);
    let p = rustide_ai::Provider::from_id("openllms").unwrap();
    h.state_mut().providers_open(Some(p));
    h.state_mut().providers.url = s.url.clone();
    h.run_steps(3);
    h.get_by_label("Conectar").simulate_click();
    wait_for(&mut h, "the models", |w| w.chat.prefs.models.contains_key("openllms"));
    let l = h.state().chat.prefs.models["openllms"].clone();
    assert_eq!((l[0].id.as_str(), l[0].detail.as_str()), ("qwen3-4b", "baixado, 2,5 GB"));
    assert_eq!(l[1].detail, "baixa 40,5 GB na primeira mensagem · não cabe na memória deste computador");
    h.get_by_label("Qwen3 4B").simulate_click();
    h.run_steps(4);
    h.state_mut().chat.input = "mude as notas".into();
    h.state_mut().chat_send();
    h.state_mut().chat_trust(true);
    wait_for(&mut h, "the permission", |w| !w.chat.asked.is_empty());
    let notes = || std::fs::read_to_string(env.folder.join("notas.txt")).unwrap();
    assert_eq!(notes(), "ola\n");
    h.get_by_label("Permitir").simulate_click();
    wait_for(&mut h, "the end of the answer", |w| w.chat.busy.is_none());
    assert_eq!(notes(), "mudou\n");
    let said = format!("{:?}", h.state().chat.entries);
    assert!(said.contains("Vou mudar.") && said.contains("Pronto.") && !said.contains("<tool") && !said.contains("inventado"), "{said}");
    let asked = s.bodies("/v1/chat/completions");
    assert_eq!(asked.len(), 2);
    assert!(asked[1].to_string().contains("</tool_call>") && !asked[1].to_string().contains("inventado"));
    // It sees no images: said before sending, not ignored in silence.
    h.state_mut().chat.images.push(env.folder.join("tela.png"));
    h.state_mut().chat.input = "veja".into();
    h.state_mut().chat_send();
    assert!(h.state().chat.busy.is_none() && h.state().chat.input == "veja");
}

/// The program of this computer (`OPEN_LLMS_EXE`) with a model already downloaded
/// (`OPEN_LLMS_MODEL`), started and ended by the editor.
#[test]
#[ignore = "needs Open-LLMs and a model, and takes minutes"]
fn the_real_open_llms_fixes_a_file() {
    let (env, code) = fix_project("ia-openllms");
    let exe = std::env::var("OPEN_LLMS_EXE").unwrap();
    let model = std::env::var("OPEN_LLMS_MODEL").unwrap();
    std::fs::write(env.profile.join("User").join("settings.json"), serde_json::json!({"update.check": false, "ai.openllms.path": exe}).to_string()).unwrap();
    let mut h = harness(&env.folder);
    let p = rustide_ai::Provider::from_id("openllms").unwrap();
    h.state_mut().providers_open(Some(p));
    h.run_steps(3);
    h.get_by_label("Conectar").simulate_click();
    wait_for(&mut h, "the models", |w| w.chat.prefs.models.contains_key("openllms") || !w.providers.error_text().is_empty());
    let l = h.state().chat.prefs.models.get("openllms").cloned().unwrap_or_default();
    eprintln!("{} {:#?}", h.state().providers.error_text(), l.iter().take(3).collect::<Vec<_>>());
    h.state_mut().chat_set_model(p, Some(model));
    h.state_mut().chat_open();
    h.state_mut().chat.input = "Corrija com_desconto em contas.py: o desconto é em porcento.".into();
    h.state_mut().chat_send();
    h.state_mut().chat_trust(true);
    follow_fix(&mut h, 420);
    let after = std::fs::read_to_string(&code).unwrap();
    eprintln!("{after}");
    assert!(after.contains("100"), "{after}");
    rustide_ai::open_llms::stop();
}

/// Ctrl+V with an image copied: the window system layer only sends V going up.
#[test]
fn an_image_is_attached_and_sent() {
    let env = setup("imagem");
    let mut h = harness(&env.folder);
    let png = env.folder.join("tela.png");
    image::RgbaImage::from_pixel(8, 8, image::Rgba([9, 9, 9, 255])).save(&png).unwrap();
    h.state_mut().chat_open();
    h.state_mut().chat_attach(vec![png]);
    wait_for(&mut h, "the image", |w| !w.chat.images.is_empty());
    assert!(h.state().chat.images[0].starts_with(env.profile.join("User").join("chat").join("images")));
    h.get_by_label("Tirar a imagem").simulate_click();
    h.run_steps(3);
    assert!(h.state().chat.images.is_empty());
}

/// Commands on lines, colors, margin pictures, secrets, symbols of the project and a source
/// control, all from one extension.
#[test]
fn an_extension_brings_lenses_secrets_and_its_source_control() {
    if rustide_rpc::which("node").is_none() {
        return;
    }
    let env = setup("extensao2");
    let dir = env.profile.join("extensions").join("t.mais-1.0.0");
    std::fs::create_dir_all(&dir).unwrap();
    let package = r#"{ "name": "mais", "publisher": "t", "version": "1.0.0", "main": "./main.js", "engines": { "vscode": "*" },
      "activationEvents": ["onStartupFinished"],
      "contributes": {
        "commands": [{ "command": "mais.titulo", "title": "Do título" }, { "command": "mais.enviar", "title": "Enviar este" }],
        "menus": {
          "editor/title": [{ "command": "mais.titulo", "when": "resourceExtname == .txt" }],
          "scm/resourceState/context": [{ "command": "mais.enviar", "when": "scmProvider == caixa && scmResourceState == novo" }]
        }
      } }"#;
    std::fs::write(dir.join("package.json"), package).unwrap();
    let code = r##"
const vscode = require('vscode');
exports.activate = async (context) => {
  const said = (t) => vscode.window.setStatusBarMessage(t);
  const all = { scheme: 'file' };
  vscode.languages.registerCodeLensProvider(all, {
    provideCodeLenses: () => [new vscode.CodeLens(new vscode.Range(0, 0, 0, 1))],
    resolveCodeLens: (l) => { l.command = { title: '$(play) Rodar isto', command: 'mais.rodar', arguments: [{ vivo: () => 'sim' }] }; return l; },
  });
  vscode.commands.registerCommand('mais.rodar', (o) => said('rodou ' + o.vivo()));
  vscode.commands.registerCommand('mais.titulo', (uri) => said('titulo ' + uri.fsPath.split(/[\\/]/).pop()));
  const legend = new vscode.SemanticTokensLegend(['function'], ['declaration']);
  vscode.languages.registerDocumentSemanticTokensProvider(all, { provideDocumentSemanticTokens: () => {
    const b = new vscode.SemanticTokensBuilder(legend);
    b.push(new vscode.Range(0, 0, 0, 3), 'function', ['declaration']);
    return b.build();
  } }, legend);
  vscode.languages.registerWorkspaceSymbolProvider({ provideWorkspaceSymbols: (q) => [new vscode.SymbolInformation('achado_' + q, vscode.SymbolKind.Function, '', new vscode.Location(vscode.Uri.file(vscode.workspace.workspaceFolders[0].uri.fsPath + '/notas.txt'), new vscode.Position(0, 1)))] });
  const mark = vscode.window.createTextEditorDecorationType({ gutterIconPath: vscode.Uri.file('/icone.svg') });
  const paint = (e) => e && e.setDecorations(mark, [new vscode.Range(0, 0, 0, 0)]);
  vscode.window.onDidChangeActiveTextEditor(paint);
  paint(vscode.window.activeTextEditor);
  const long = 'á'.repeat(1500);
  await context.secrets.store('chave', long);
  const kept = await context.secrets.get('chave');
  await context.secrets.delete('chave');
  const gone = await context.secrets.get('chave');
  vscode.window.setStatusBarMessage('');
  const item = vscode.window.createStatusBarItem();
  item.text = `segredo ${kept === long} ${gone}`;
  item.show();
  const scm = vscode.scm.createSourceControl('caixa', 'Caixa');
  scm.inputBox.placeholder = 'O que mudou';
  scm.acceptInputCommand = { command: 'mais.aceitar', title: 'Guardar' };
  const g = scm.createResourceGroup('g', 'Para guardar');
  g.resourceStates = [{ resourceUri: vscode.Uri.file('/x/novo.txt'), contextValue: 'novo', command: { command: 'mais.ver', title: '', arguments: ['novo'] }, decorations: { tooltip: 'Arquivo novo' } }];
  vscode.commands.registerCommand('mais.ver', (n) => said('viu ' + n));
  vscode.commands.registerCommand('mais.enviar', (r) => said('enviou ' + r.contextValue));
  vscode.commands.registerCommand('mais.aceitar', () => { said('guardou ' + scm.inputBox.value); scm.inputBox.value = ''; g.resourceStates = []; });
};
"##;
    std::fs::write(dir.join("main.js"), code).unwrap();
    let mut h = harness(&env.folder);
    let says = |text: &'static str| move |wb: &Workbench| wb.ext_host.as_ref().is_some_and(|e| e.status_items.iter().any(|s| s.text == text));
    h.get_by_label("notas.txt").simulate_click();
    run_until(&mut h, "the secret, whole and then gone", says("segredo true undefined"));

    let doc = |wb: &Workbench| wb.docs.values().find(|d| d.title() == "notas.txt").map(|d| (d.lenses.ext.len(), d.semantic.len(), d.decorations.len()));
    run_until(&mut h, "lens, color and picture", move |wb| doc(wb) == Some((1, 1, 1)));
    let icon = h.state().docs.values().next().unwrap().decorations[0].gutter.clone().unwrap();
    assert!(icon.ends_with("icone.svg"), "{icon}");
    h.get_by_label("Rodar isto").simulate_click();
    run_until(&mut h, "the command of the line, with its live argument", says("rodou sim"));

    h.get_by_label("Mais ações").simulate_click();
    h.run_steps(3);
    h.get_by_label("Do título").simulate_click();
    run_until(&mut h, "the entry in the menu of the editor", says("titulo notas.txt"));

    h.state_mut().project_symbols("abc");
    run_until(&mut h, "a symbol of the project", |wb| wb.more.found("achado_abc"));

    h.get_by_label("Controle de versão (Ctrl+Shift+G)").simulate_click();
    h.run_steps(4);
    h.get_by(|n| n.label().is_some_and(|l| l.ends_with("novo.txt"))).simulate_click();
    run_until(&mut h, "the file of the source control", says("viu novo"));
    let keys = |k: &str| match k {
        "scmProvider" => Some("caixa".to_string()),
        "scmResourceState" => Some("novo".to_string()),
        _ => None,
    };
    let entries = h.state().ext_menu(&h.ctx, "scm/resourceState/context", &keys);
    assert_eq!(entries.len(), 1);
    let c = &h.state().ext_more.controls[0];
    let target = serde_json::json!([{"$scm": {"key": c.key, "group": "g", "path": c.groups[0].resources[0].path}}]);
    h.state_mut().actions.push(super::Action::Run(entries[0].command.clone(), Some(target)));
    run_until(&mut h, "the menu of the file", says("enviou novo"));
    h.get_by_role(Role::MultilineTextInput).type_text("primeira");
    h.run_steps(3);
    h.get_by_label("Guardar").simulate_click();
    run_until(&mut h, "the message", says("guardou primeira"));
    run_until(&mut h, "the empty list", |wb| {
        wb.ext_more.controls[0].groups[0].resources.is_empty() && wb.ext_more.controls[0].input.as_ref().unwrap().0.is_empty()
    });
    h.state_mut().ext_host.as_mut().unwrap().shutdown();
}

#[test]
fn solve_a_conflict_and_pin_a_tab() {
    let env = setup("novas");
    std::fs::write(env.folder.join("b.txt"), "a\n<<<<<<< HEAD\nnosso\n=======\ndeles\n>>>>>>> outra\n").unwrap();
    let mut h = harness(&env.folder);
    h.get_by_label("notas.txt").simulate_click();
    h.run_steps(3);
    let b = env.folder.join("b.txt");
    h.state_mut().open_path(&b, None, false);
    h.run_steps(4);
    h.get_by_label("Aceitar a que chega").simulate_click();
    h.run_steps(4);
    assert_eq!(h.state_mut().active_doc().unwrap().ed.model.text(), "a\ndeles\n");
    assert!(h.query_by_label("Aceitar a que chega").is_none());

    // A pinned tab comes first and stays when the others close.
    h.state_mut().actions.push(super::Action::Run("workbench.action.files.save".into(), None));
    h.state_mut().actions.push(super::Action::Run("workbench.action.pinEditor".into(), None));
    h.run_steps(4);
    let title = |h: &Harness<'static, Workbench>, i: usize| match h.state().groups[0].tabs[i] {
        super::Tab::Doc(id) => h.state().docs[&id].title(),
        _ => String::new(),
    };
    assert_eq!(title(&h, 0), "b.txt");
    h.state_mut().actions.push(super::Action::Run("workbench.action.closeAllEditors".into(), None));
    h.run_steps(4);
    assert_eq!(h.state().groups[0].tabs.len(), 1);
    assert_eq!(title(&h, 0), "b.txt");
}

/// With the real rust-analyzer and cargo: the "Run Test" beside a test runs it in the terminal.
#[test]
#[ignore = "needs rust-analyzer and takes a while"]
fn run_a_test_from_its_line() {
    let env = setup("rodar");
    std::fs::create_dir_all(env.folder.join("src")).unwrap();
    std::fs::write(env.folder.join("Cargo.toml"), "[package]\nname = \"contas\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n").unwrap();
    let main = env.folder.join("src").join("main.rs");
    std::fs::write(&main, "fn main() {}\n\n#[test]\nfn dobra() {\n    assert_eq!(2 * 2, 4);\n}\n").unwrap();
    let mut h = harness(&env.folder);
    h.state_mut().open_path(&main, None, false);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let wait = |h: &mut Harness<'static, Workbench>, what: &str, done: &dyn Fn(&Workbench) -> bool| {
        while !done(h.state()) {
            assert!(std::time::Instant::now() < until, "timed out: {what}");
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        h.run_steps(2);
    };
    wait(&mut h, "the lens", &|wb| wb.docs.values().any(|d| d.lenses.server.iter().any(|l| l.title.contains("Run Test"))));
    let title = h.state().docs.values().flat_map(|d| d.lenses.server.clone()).find(|l| l.title.contains("Run Test")).unwrap().title;
    h.get_by_label(&title).simulate_click();
    wait(&mut h, "the result in the terminal", &|wb| {
        wb.terminals.iter().any(|t| {
            let s = t.term.screen.lock().unwrap();
            s.text_between((0, 0), (200, 0)).contains("1 passed")
        })
    });
    h.state_mut().terminals.clear();
    h.state_mut().lsp.shutdown_all();
}

/// The tests below need a real Linux that has Git, Rust, rust-analyzer, lldb-dap and debugpy:
/// `RUSTIDE_WSL=Ubuntu cargo test --bin open-rustide -- --ignored inside_wsl`.
fn wsl_project(name: &str) -> (String, std::path::PathBuf) {
    use rustide_rpc::wsl;
    let distro = std::env::var("RUSTIDE_WSL").expect("RUSTIDE_WSL names the distribution");
    let run = |line: &str| {
        let line = &line.replace("PASTA", &format!("'/tmp/rustide {name}'"));
        let o = wsl::wsl(&wsl::args(&distro, "/", true, &[], &["sh", "-c", line])).output().unwrap();
        assert!(o.status.success(), "{line}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    run("rm -rf PASTA; mkdir -p PASTA/src");
    let folder = wsl::to_windows(&distro, &format!("/tmp/rustide {name}"));
    let main = folder.join("src").join("main.rs");
    std::fs::write(folder.join("Cargo.toml"), "[package]\nname = \"contas\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n").unwrap();
    std::fs::write(folder.join(".gitignore"), "target\nCargo.lock\n").unwrap();
    std::fs::write(folder.join("a.py"), "x = 41\nx += 1\nprint(x)\n").unwrap();
    std::fs::write(&main, "fn soma(a: i32) -> i32 {\n    a + 1\n}\n\nfn main() {\n    let total = soma(2);\n    println!(\"{total}\");\n}\n").unwrap();
    run("cd PASTA && git init -q && git add -A && git -c user.name=t -c user.email=t@example.invalid commit -qm inicio && cargo build -q");
    (distro, folder)
}

fn wait_wsl(h: &mut Harness<'static, Workbench>, what: &str, done: &dyn Fn(&Workbench) -> bool) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(90);
    while !done(h.state()) {
        if std::time::Instant::now() > until {
            let wb = h.state();
            let screens: Vec<String> = wb.terminals.iter().map(|t| t.term.screen.lock().unwrap().text_between((0, 0), (200, 0))).collect();
            panic!("timed out: {what}\nconsole {:?}\nproblems {:?}\nterminals {screens:#?}", wb.debug.console, wb.problems);
        }
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    h.run_steps(2);
}

#[test]
#[ignore = "needs a WSL distribution with the tools"]
fn a_folder_inside_wsl() {
    let _env = setup("wsl");
    let (distro, folder) = wsl_project("editor");
    let main = folder.join("src").join("main.rs");
    std::fs::write(&main, "fn soma(a: i32) -> i32 {\n    a + 1\n}\n\nfn main() {\n    let total: i32 = soma(\"2\");\n    println!(\"{total}\");\n}\n").unwrap();

    let mut h = harness(&folder);
    let folder = h.state().folder.clone().unwrap();
    let main = folder.join("src").join("main.rs");
    assert_eq!(h.state().far_place().unwrap().path, "/tmp/rustide editor");
    h.get_by_label(&format!("WSL: {distro}"));
    let list = rustide_rpc::wsl::distros();
    assert!(list.contains(&distro) && !list.iter().any(|d| d.starts_with("docker-desktop")), "{list:?}");
    assert!(rustide_rpc::wsl::home(&distro).unwrap().is_dir());

    // Git, and what changed.
    wait_wsl(&mut h, "the change in Git", &|wb| wb.scm.status.changes.iter().any(|c| c.path == main));

    // The language server says where the mistake is, in the file that is open.
    h.state_mut().open_path(&main, None, false);
    wait_wsl(&mut h, "the mistake", &|wb| wb.problems.get(&main).is_some_and(|l| l.iter().any(|d| d.range.start.0 == 5)));

    // A task runs in Linux and its mistake is found too.
    h.state_mut().start_task(&serde_json::json!({"label": "build", "command": "uname; cargo build", "cwd": folder}));
    wait_wsl(&mut h, "Linux in the terminal", &|wb| {
        wb.terminals.iter().any(|t| t.term.screen.lock().unwrap().text_between((0, 0), (200, 0)).lines().any(|l| l.trim() == "Linux"))
    });
    wait_wsl(&mut h, "the mistake of the task", &|wb| {
        wb.diag_sources.get(&main).and_then(|s| s.get("task")).is_some_and(|l| l.iter().any(|d| d.range.start.0 == 5))
    });

    h.state_mut().terminals.clear();
    h.state_mut().lsp.shutdown_all();
}

#[test]
#[ignore = "needs a WSL distribution with the tools"]
fn debuggers_inside_wsl() {
    let _env = setup("wsl-depurar");
    let (_, folder) = wsl_project("depurar");
    let mut h = harness(&folder);
    let folder = h.state().folder.clone().unwrap();
    let main = folder.join("src").join("main.rs");
    // The debuggers stop at a line and tell the values.
    let rust =
        serde_json::json!({"type": "lldb", "request": "launch", "name": "r", "program": "${workspaceFolder}/target/debug/contas", "cwd": "${workspaceFolder}"});
    let python = serde_json::json!({"type": "debugpy", "request": "launch", "name": "p", "program": "${workspaceFolder}/a.py", "cwd": "${workspaceFolder}", "console": "internalConsole"});
    for (config, file, line, name, value) in [(rust, main.clone(), 6, "total", "3"), (python, folder.join("a.py"), 2, "x", "42")] {
        h.state_mut().toggle_breakpoint(&file, line);
        h.state_mut().start_debugging(Some(config));
        wait_wsl(&mut h, "the debugger to stop", &|wb| wb.debug.stopped() && !wb.debug.frames.is_empty());
        let f = h.state().debug.frames[0].clone();
        assert_eq!(f.path.as_deref(), Some(file.as_path()), "the place is a file Windows opens");
        wait_wsl(&mut h, "the values", &|wb| wb.debug.variables.values().flatten().any(|v| v.name == name && v.value == value));
        h.state_mut().debug.client.as_mut().unwrap().disconnect();
        wait_wsl(&mut h, "the debugger to end", &|wb| !wb.debug.active());
    }
    h.state_mut().terminals.clear();
    h.state_mut().lsp.shutdown_all();
}

/// The Testing view with a real Rust project: found, run, shown in the tree, in the margin and at
/// the line that failed; then one alone, after an edit that was not saved.
#[test]
fn testing_view_runs_the_projects_tests() {
    use rustide_testing::State;
    let env = setup("testes");
    std::fs::create_dir_all(env.folder.join("src")).unwrap();
    std::fs::write(env.folder.join("Cargo.toml"), "[package]\nname = \"painel\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n").unwrap();
    let file = env.folder.join("src").join("lib.rs");
    std::fs::write(&file, "#[test]\nfn vai_bem() {}\n\n#[test]\nfn vai_mal() {\n    assert_eq!(1, 2, \"conta errada\");\n}\n\nmacro_rules! feito {\n    ($n:ident) => {\n        #[test]\n        fn $n() { panic!() }\n    };\n}\nfeito!(escondido);\n").unwrap();
    let mut h = harness(&env.folder);
    let wait = |h: &mut Harness<Workbench>, what: &str, done: &dyn Fn(&Workbench) -> bool| {
        let t = std::time::Instant::now();
        while !done(h.state()) {
            assert!(t.elapsed().as_secs() < 90, "{what}: {:?}", h.state().output);
            std::thread::sleep(std::time::Duration::from_millis(20));
            h.run_steps(1);
        }
        h.run_steps(3);
    };
    h.get_by_label("Testes").simulate_click();
    wait(&mut h, "found", &|w| w.testing.board.items.len() == 2);
    h.get_by_label("vai_mal");
    h.get_by_label("Rodar todos os testes").simulate_click();
    h.run_steps(3);
    wait(&mut h, "ran", &|w| !w.testing.running() && w.testing.took.is_some());
    let states = |w: &Workbench| w.testing.board.items.iter().map(|i| i.result.state).collect::<Vec<_>>();
    assert_eq!(states(h.state()), [State::Passed, State::Failed]);

    // One made by a macro is not in the list, but its failure is told.
    assert!(h.state().notifications.iter().any(|n| n.text.contains("escondido")));
    // What it says opens the line that failed.
    let said = h.state().testing.board.items[1].result.brief.clone();
    assert!(said.contains("conta errada"), "{said}");
    h.get_by_label(&said).simulate_click();
    h.run_steps(4);
    assert_eq!(h.state_mut().active_doc().unwrap().ed.primary().head.line, 5);

    // A new test typed in the editor shows up before saving, and saving comes with running it.
    let id = h.state().active_doc_id().unwrap();
    h.state_mut().docs.get_mut(&id).unwrap().ed.set_text("#[test]\nfn vai_mal() {}\n\n#[test]\nfn novo() {}\n");
    wait(&mut h, "typed", &|w| w.testing.board.items.iter().any(|i| i.test.title() == "novo"));
    let at = serde_json::json!({"path": h.state().docs[&id].path.as_ref().unwrap().to_string_lossy(), "line": 1});
    h.state_mut().testing.took = None;
    h.state_mut().actions.push(super::Action::Run("testing.runAtCursor".into(), Some(at)));
    h.run_steps(3);
    wait(&mut h, "ran one", &|w| !w.testing.running() && w.testing.took.is_some());
    assert_eq!(states(h.state()), [State::Passed, State::Unknown]);
    assert!(!h.state().docs[&id].is_dirty());
    drop(h);
    let _ = std::fs::remove_dir_all(&env.folder);
}

/// Tests of a folder inside WSL: found, run by the Linux tools, stopped and debugged.
#[test]
#[ignore = "needs a WSL distribution with the tools"]
fn testing_inside_wsl() {
    use rustide_testing::State;
    let _env = setup("wsl-testes");
    let (_, folder) = wsl_project("testes");
    std::fs::create_dir_all(folder.join("tests")).unwrap();
    std::fs::write(
        folder.join("tests/geral.rs"),
        "#[test]\nfn bem() {\n    let x = 41 + 1;\n    assert_eq!(x, 42);\n}\n\n#[test]\nfn mal() {\n    panic!(\"de proposito\");\n}\n",
    )
    .unwrap();
    std::fs::write(
        folder.join("tests/test_conta.py"),
        "import unittest\n\nclass Conta(unittest.TestCase):\n    def test_um(self):\n        y = 7\n        self.assertEqual(y, 7)\n",
    )
    .unwrap();
    let mut h = harness(&folder);
    let folder = h.state().folder.clone().unwrap();
    // Reading a folder inside WSL waits for someone to look at the view.
    assert!(h.state().testing.board.items.is_empty());
    h.get_by_label("Testes").simulate_click();
    wait_wsl(&mut h, "the tests to be found", &|w| w.testing.board.items.len() == 3);
    h.state_mut().run_tests(vec![0, 1, 2]);
    wait_wsl(&mut h, "the tests to run", &|w| !w.testing.running() && w.testing.took.is_some());
    let got: Vec<_> = h.state().testing.board.items.iter().map(|i| (i.test.title().to_string(), i.result.state, i.result.at.clone())).collect();
    let rust = folder.join("tests").join("geral.rs");
    let python = folder.join("tests").join("test_conta.py");
    assert_eq!(got, [("bem".into(), State::Passed, None), ("mal".into(), State::Failed, Some((rust.clone(), 8))), ("test_um".into(), State::Passed, None)]);
    for (file, test, line, name, value) in [(rust, 1, 3, "x", "42"), (python, 3, 5, "y", "7")] {
        h.state_mut().toggle_breakpoint(&file, line);
        let at = serde_json::json!({"path": file.to_string_lossy(), "line": test});
        h.state_mut().actions.push(super::Action::Run("testing.debugAtCursor".into(), Some(at)));
        wait_wsl(&mut h, "the debugger to stop", &|wb| wb.debug.stopped() && !wb.debug.frames.is_empty());
        assert_eq!(h.state().debug.frames[0].path.as_deref(), Some(file.as_path()));
        wait_wsl(&mut h, "the values", &|wb| wb.debug.variables.values().flatten().any(|v| v.name == name && v.value == value));
        h.state_mut().debug.client.as_mut().unwrap().disconnect();
        wait_wsl(&mut h, "the debugger to end", &|wb| !wb.debug.active());
    }
    h.state_mut().lsp.shutdown_all();
}

/// A merge with two files in conflict, by the real git: opened from Source Control, solved in the
/// three panes and committed.
#[test]
fn solve_a_merge_in_three_panes() {
    let Some(git) = rustide_rpc::which("git") else { return };
    let env = setup("mesclar");
    let run = |args: &[&str]| {
        let o = std::process::Command::new(&git).current_dir(&env.folder).args(args).output().unwrap();
        (o.status.success(), String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    run(&["init", "-q", "-b", "main"]);
    for (k, v) in [("user.name", "Ana"), ("user.email", "ana@example.invalid"), ("commit.gpgsign", "false"), ("core.autocrlf", "false")] {
        run(&["config", k, v]);
    }
    let a = env.folder.join("a.txt");
    let b = env.folder.join("b.txt");
    let save = |x: &str, y: &str| {
        std::fs::write(&a, format!("um\n{x}\ntres\nquatro\n")).unwrap();
        std::fs::write(&b, format!("{y}\n")).unwrap();
        assert!(run(&["add", "."]).0 && run(&["commit", "-qm", x]).0);
    };
    save("dois", "b");
    run(&["checkout", "-qb", "outra"]);
    save("DOIS deles", "b deles");
    run(&["checkout", "-q", "main"]);
    save("dois nosso", "b nosso");
    assert!(!run(&["merge", "outra"]).0, "the merge stops at the conflicts");

    let mut h = harness(&env.folder);
    let wait = |h: &mut Harness<'static, Workbench>, what: &str, done: &dyn Fn(&Workbench) -> bool| {
        let t = std::time::Instant::now();
        while !done(h.state()) {
            assert!(t.elapsed().as_secs() < 60, "{what}: {:?}", h.state().scm.error);
            std::thread::sleep(std::time::Duration::from_millis(20));
            h.step();
        }
        h.run_steps(3);
    };
    h.state_mut().view = super::View::Scm;
    wait(&mut h, "the conflicts", &|w| w.scm.status.merge.len() == 2);
    let row = h.state().scm.status.merge[0].path.display().to_string();
    h.get_by_label(&row).simulate_click();
    h.run_steps(4);
    let id = h.state().active_doc_id().unwrap();
    assert!(h.state().docs[&id].merge.is_some(), "a file in conflict opens in the three panes");
    let text = |h: &Harness<'static, Workbench>| h.state().docs[&id].ed.model.text();

    // "Concluir" waits for every conflict.
    h.get_by_label("Concluir").simulate_click();
    h.run_steps(4);
    assert!(h.state().notifications.iter().any(|n| n.text == "Ainda falta 1 conflito"));
    h.get_by_label("Aceitar a que chega (1)").simulate_click();
    h.run_steps(4);
    assert_eq!(text(&h), "um\nDOIS deles\ntres\nquatro\n");
    h.get_by_label("Aceitar a atual (1)").simulate_click();
    h.run_steps(4);
    assert_eq!(text(&h), "um\nDOIS deles\ndois nosso\ntres\nquatro\n");
    assert_eq!(h.state().docs[&id].merge.as_ref().unwrap().pending(), 0);
    h.get_by_label("Concluir").simulate_click();
    wait(&mut h, "the file staged", &|w| w.scm.status.merge.len() == 1 && w.scm.status.staged.len() == 1);
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "um\nDOIS deles\ndois nosso\ntres\nquatro\n");
    assert!(!h.state().docs.contains_key(&id), "a file that is done closes");

    // Staging a file that is still marked asks first.
    let left = h.state().scm.status.merge[0].path.clone();
    h.state_mut().actions.push(super::Action::Run("git.stage".into(), Some(serde_json::json!({"path": left}))));
    h.run_steps(3);
    assert!(matches!(h.state().dialog, Some(super::Dialog::Confirm { .. })));
    h.state_mut().dialog = None;

    // No commit while a file is in conflict, and the message stays.
    h.state_mut().actions.push(super::Action::Run("git.commit".into(), None));
    h.run_steps(3);
    assert_eq!(h.state().scm.message, "Merge branch 'outra'");
    assert!(h.state().notifications.iter().any(|n| n.text.contains("antes do commit")));

    // The way in from the text, everything from one side, and the commit with git's message.
    h.state_mut().open_path(&left, None, false);
    h.run_steps(4);
    h.get_by_label("Resolver em três painéis").simulate_click();
    h.run_steps(4);
    h.get_by_label("Aceitar a atual em todos").simulate_click();
    h.run_steps(4);
    h.get_by_label("Concluir").simulate_click();
    wait(&mut h, "all staged", &|w| w.scm.status.merge.is_empty());
    assert_eq!(h.state().scm.message, "Merge branch 'outra'");
    h.state_mut().actions.push(super::Action::Run("git.commit".into(), None));
    wait(&mut h, "the commit", &|w| w.scm.log.first().is_some_and(|c| c.message == "Merge branch 'outra'"));
    assert_eq!(run(&["rev-list", "--parents", "-n1", "HEAD"]).1.split(' ').count(), 3, "a merge has two parents");
    assert_eq!(run(&["status", "--porcelain"]).1, "");
}

/// A conflict of a repository inside WSL, solved with the git there.
#[test]
#[ignore = "needs a WSL distribution with the tools"]
fn three_panes_inside_wsl() {
    let _env = setup("wsl-mesclar");
    let (distro, folder) = wsl_project("mesclar");
    let script = "cd '/tmp/rustide mesclar' && git config user.name t && git config user.email t@example.invalid && git checkout -qb outra && echo 'x = 2' > a.py && git commit -qam deles && git checkout -q - && echo 'x = 3' > a.py && git commit -qam nosso; git merge outra; true";
    assert!(rustide_rpc::wsl::wsl(&rustide_rpc::wsl::args(&distro, "/", true, &[], &["sh", "-c", script])).output().unwrap().status.success());
    let mut h = harness(&folder);
    let file = h.state().folder.clone().unwrap().join("a.py");
    h.state_mut().view = super::View::Scm;
    wait_wsl(&mut h, "the conflict", &|w| w.scm.status.merge.len() == 1);
    h.state_mut().actions.push(super::Action::Run("git.openMergeEditor".into(), Some(serde_json::json!({"path": file}))));
    h.run_steps(4);
    h.get_by_label("Aceitar a que chega (1)").simulate_click();
    h.run_steps(4);
    h.get_by_label("Concluir").simulate_click();
    wait_wsl(&mut h, "the file staged", &|w| w.scm.status.merge.is_empty() && !w.scm.status.staged.is_empty());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "x = 2\n");
    assert_eq!(h.state().scm.message, "Merge branch 'outra'");
    h.state_mut().lsp.shutdown_all();
}

/// With a real SSH server that has Git, Python and debugpy, and a settings file with a host that
/// enters by key and another by password:
/// `RUSTIDE_SSH=teste RUSTIDE_SSH_CONFIG=... RUSTIDE_SSH_SENHA=host:senha cargo test --bin open-rustide -- --ignored by_ssh`.
fn ssh_far(host: &str, script: &str) -> String {
    // The thread of the window does not make connections.
    let (h, s) = (host.to_string(), script.to_string());
    let o = std::thread::spawn(move || rustide_rpc::ssh::stream(&h, &s, &[]).unwrap()).join().unwrap();
    assert_eq!(o.code, 0, "{script}: {}", String::from_utf8_lossy(&o.err));
    String::from_utf8_lossy(&o.out).into_owned()
}

fn ssh_setup(name: &str) -> (Env, String, String) {
    let host = std::env::var("RUSTIDE_SSH").expect("RUSTIDE_SSH names the computer");
    let config = std::env::var("RUSTIDE_SSH_CONFIG").expect("RUSTIDE_SSH_CONFIG is its settings file");
    let env = setup(name);
    let own = serde_json::json!({ "update.check": false, "remote.SSH.configFile": config, "lsp.servers": { "python": ["python3", "/tmp/rustide-lsp.py"] } });
    std::fs::write(env.profile.join("User").join("settings.json"), own.to_string()).unwrap();
    rustide_rpc::ssh::set_program(None, Some(config.into()));
    let path = format!("/tmp/rustide {name}");
    // A small language server of there: complains of the word `ruim` in the file as it is on its disk.
    let server = r#"
import sys, json, urllib.parse
def send(m):
    b = json.dumps(dict(m, jsonrpc="2.0")).encode()
    sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(b) + b); sys.stdout.flush()
while True:
    n = 0
    while True:
        l = sys.stdin.buffer.readline()
        if not l: sys.exit()
        if l == b"\r\n": break
        if l.lower().startswith(b"content-length"): n = int(l.split(b":")[1])
    m = json.loads(sys.stdin.buffer.read(n))
    if m.get("method") == "initialize": send({"id": m["id"], "result": {"capabilities": {"textDocumentSync": {"openClose": True, "change": 1, "save": True}}}})
    elif m.get("method") in ("textDocument/didOpen", "textDocument/didSave"):
        u = m["params"]["textDocument"]["uri"]
        t = open(urllib.parse.unquote(u[7:])).read()
        d = [{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}}, "severity": 1, "message": "palavra ruim"}] if "ruim" in t else []
        send({"method": "textDocument/publishDiagnostics", "params": {"uri": u, "diagnostics": d}})
    elif "id" in m and "method" in m: send({"id": m["id"], "result": None})
"#;
    ssh_far(&host, &format!("cat >/tmp/rustide-lsp.py <<'FIM'\n{server}\nFIM"));
    ssh_far(
        &host,
        &format!("rm -rf '{path}'; mkdir -p '{path}/testes' && cd '{path}' && printf 'x = 41\\nx += 1\\nprint(x)\\n' >a.py && printf 'import unittest\\nclass Conta(unittest.TestCase):\\n    def test_soma(self):\\n        self.assertEqual(1 + 1, 2)\\n    def test_errada(self):\\n        self.assertEqual(1 + 1, 3)\\n' >testes/test_conta.py && git init -q && git config user.name t && git config user.email t@example.invalid && git add -A && git commit -qm inicio"),
    );
    (env, host, path)
}

fn wait_ssh(h: &mut Harness<'static, Workbench>, what: &str, done: &dyn Fn(&Workbench) -> bool) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(25);
    while !done(h.state()) {
        if std::time::Instant::now() > until {
            let wb = h.state();
            let screens: Vec<String> = wb.terminals.iter().map(|t| t.term.screen.lock().unwrap().text_between((0, 0), (200, 0))).collect();
            let notes: Vec<_> = wb.notifications.iter().map(|n| n.text.clone()).collect();
            panic!(
                "timed out: {what}\nconsole {:?}\nproblems {:?}\nnotes {notes:#?}\nterminals {screens:#?}\ngit {:?}",
                wb.debug.console, wb.problems, wb.scm.error
            );
        }
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h.run_steps(2);
}

/// Choosing the computer, trusting it, a wrong password and the right one, and the folder.
#[test]
#[ignore = "needs an SSH server"]
fn by_ssh_the_person_connects() {
    let (env, host, path) = ssh_setup("ssh entrar");
    let (by_password, password) = std::env::var("RUSTIDE_SSH_SENHA").unwrap().split_once(':').map(|(a, b)| (a.to_string(), b.to_string())).unwrap();
    // A computer never seen: a settings file that keeps the known ones elsewhere.
    let config = std::env::var("RUSTIDE_SSH_CONFIG").unwrap();
    let known = env.profile.join("conhecidos");
    let text = format!("UserKnownHostsFile \"{}\"\n{}", known.display().to_string().replace('\\', "/"), std::fs::read_to_string(&config).unwrap());
    std::fs::write(env.profile.join("ssh.txt"), text).unwrap();
    let own = serde_json::json!({ "update.check": false, "remote.SSH.configFile": env.profile.join("ssh.txt") });
    std::fs::write(env.profile.join("User").join("settings.json"), own.to_string()).unwrap();

    let mut h = harness(&env.folder);
    let run = |h: &mut Harness<'static, Workbench>, c: &str| {
        h.state_mut().actions.push(super::Action::Run(c.into(), None));
        h.run_steps(3);
    };
    run(&mut h, "remote-ssh.openFolder");
    h.get_by_label_contains(&host);
    h.get_by_label_contains(&by_password).simulate_click();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while h.query_by_label("Confiar e conectar").is_none() {
        assert!(
            std::time::Instant::now() < until,
            "no question about the computer: {:?}",
            h.state().notifications.iter().map(|n| n.text.clone()).collect::<Vec<_>>()
        );
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h.run_steps(3);
    h.get_by_label("Confiar e conectar").simulate_click();
    for (i, p) in ["errada", &password].into_iter().enumerate() {
        let field = format!("Senha de {by_password}");
        while h.query_by_role_and_label(Role::TextInput, &field).is_none() || (i == 1 && h.query_by_label("Não foi aceita. Tente de novo.").is_none()) {
            assert!(
                std::time::Instant::now() < until,
                "no question about the password {i}: {:?} {:?}",
                h.state().notifications.iter().map(|n| n.text.clone()).collect::<Vec<_>>(),
                h.state().ssh.question()
            );
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        h.get_by_role_and_label(Role::TextInput, &field).type_text(p);
        h.run_steps(2);
        h.get_by_label("Conectar").simulate_click();
        h.run_steps(2);
    }
    wait_ssh(&mut h, "the folders", &|w| w.quick.is_some());
    h.state_mut().quick = None;
    h.state_mut().actions.push(super::Action::Run("remote-ssh.openFolder".into(), Some(serde_json::json!({ "host": by_password, "path": path }))));
    // The password is not asked again.
    wait_ssh(&mut h, "the folder", &|w| w.quick.is_some());
    h.get_by_label_contains("Abrir esta pasta").simulate_click();
    wait_ssh(&mut h, "the copy", &|w| w.far_place().is_some());
    h.get_by_label_contains(&format!("SSH: {by_password}"));
    h.get_by_label("a.py");
    run(&mut h, "workbench.action.closeFolder");
    assert!(!rustide_rpc::ssh::connected(&by_password));
}

/// Git, saving, a terminal, tests, a language server and the debugger, all of there.
#[test]
#[ignore = "needs an SSH server"]
fn by_ssh_everything_runs_there() {
    let (_env, host, path) = ssh_setup("ssh tudo");
    let mut h = harness(&_env.folder);
    h.state_mut().actions.push(super::Action::Run("_ssh.open".into(), Some(serde_json::json!({ "host": host, "path": path }))));
    wait_ssh(&mut h, "the copy", &|w| w.far_place().is_some());
    let folder = h.state().folder.clone().unwrap();
    let a = folder.join("a.py");
    wait_ssh(&mut h, "the repository", &|w| w.scm.root.is_some());

    // Saved here, it is there; the server of there read it from its own disk.
    h.state_mut().open_path(&a, None, false);
    h.run_steps(3);
    let id = h.state().active_doc_id().unwrap();
    h.state_mut().docs.get_mut(&id).unwrap().ed.set_text("ruim = 41\nruim += 1\nprint(ruim)\n");
    assert!(h.state_mut().save_doc(id, false));
    wait_ssh(&mut h, "the server's complaint", &|w| w.problems.get(&a).is_some_and(|p| p.iter().any(|d| d.message == "palavra ruim")));
    assert_eq!(ssh_far(&host, &format!("cat '{path}/a.py'")), "ruim = 41\nruim += 1\nprint(ruim)\n");
    wait_ssh(&mut h, "the change in Git", &|w| w.scm.status.changes.iter().any(|c| c.path == a));

    wait_ssh(&mut h, "what changed, beside the lines", &|w| w.docs[&id].head_text.as_deref() == Some("x = 41\nx += 1\nprint(x)\n"));

    // Changed there by someone else.
    ssh_far(&host, &format!("cd '{path}' && printf 'oi\\n' >novo.txt"));
    wait_ssh(&mut h, "the new file", &|w| w.scm.status.changes.iter().any(|c| c.path.ends_with("novo.txt")) && folder.join("novo.txt").is_file());

    // A file of there that is not in the copy opens to be read.
    let lib = rustide_rpc::ssh::to_local(&host, "/tmp/rustide-lsp.py");
    h.state_mut().open_path(&lib, None, false);
    let seen = h.state().active_doc_id().unwrap();
    assert!(h.state().docs[&seen].ed.model.text().contains("palavra ruim"));
    assert!(!h.state_mut().save_doc(seen, false) && !lib.exists());

    // A commit made right after saving takes what was saved.
    h.state_mut().docs.get_mut(&id).unwrap().ed.set_text("x = 41\nx += 1\nprint('deu', x)\n");
    assert!(h.state_mut().save_doc(id, false));
    h.state_mut().scm.run_op("commit", |r| r.run(&["commit", "-qam", "daqui"]));
    wait_ssh(&mut h, "the commit", &|w| w.scm.log.first().is_some_and(|c| c.message == "daqui"));
    assert!(ssh_far(&host, &format!("cd '{path}' && git show HEAD:a.py")).contains("'deu'"));

    h.state_mut().run_in_terminal(&format!("pwd; python3 \"{}\"", a.display()), None);
    let shown = |w: &Workbench, t: &str| w.terminals.iter().any(|x| x.term.screen.lock().unwrap().text_between((0, 0), (200, 0)).contains(t));
    wait_ssh(&mut h, "the terminal", &|w| shown(w, &format!("\n{path}")) && shown(w, "deu 42"));

    h.state_mut().view = super::View::Testing;
    wait_ssh(&mut h, "the tests", &|w| w.testing.board.items.len() == 2);
    h.state_mut().actions.push(super::Action::Run("testing.runAll".into(), None));
    wait_ssh(&mut h, "the results", &|w| {
        let s: Vec<_> = w.testing.board.items.iter().map(|i| i.result.state).collect();
        s.contains(&rustide_testing::State::Passed) && s.contains(&rustide_testing::State::Failed)
    });

    h.state_mut().toggle_breakpoint(&a, 2);
    h.state_mut().start_debugging(Some(
        serde_json::json!({"type": "debugpy", "request": "launch", "name": "py", "program": a, "cwd": folder, "console": "internalConsole"}),
    ));
    wait_ssh(&mut h, "the breakpoint", &|w| w.debug.stopped() && w.debug.frames.first().is_some_and(|f| f.path.as_ref() == Some(&a)));
    h.state_mut().debug.client.as_mut().unwrap().disconnect();
    wait_ssh(&mut h, "the debugger to end", &|w| !w.debug.active());

    // Both sides change: the person chooses, from the card over the editor.
    h.state_mut().open_path(&a, None, false);
    ssh_far(&host, &format!("cd '{path}' && printf 'de = 1\\n' >a.py"));
    h.state_mut().docs.get_mut(&id).unwrap().ed.set_text("daqui = 1\n");
    assert!(h.state_mut().save_doc(id, false));
    wait_ssh(&mut h, "the conflict", &|w| w.ssh.conflicts.contains_key(&a));
    assert_eq!(ssh_far(&host, &format!("cat '{path}/a.py'")), "de = 1\n");
    h.get_by_label("Ficar com a de lá").simulate_click();
    wait_ssh(&mut h, "the choice", &|w| w.docs.get(&id).is_some_and(|d| d.ed.model.text() == "de = 1\n"));
    assert!(h.state().ssh.conflicts.is_empty());

    // Renamed and deleted in the explorer, the same there, whatever the copy is doing at the time.
    for i in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(i * 7));
        h.state_mut().file_dialog_result("rename", &folder.join("novo.txt"), "outro.txt");
        h.state().ssh.poke();
        std::thread::sleep(std::time::Duration::from_millis(i * 11));
        h.state_mut().file_dialog_result("rename", &folder.join("outro.txt"), "novo.txt");
        h.state().ssh.poke();
    }
    rustide_rpc::ssh::settle(&folder);
    assert_eq!(ssh_far(&host, &format!("cd '{path}' && ls")), "a.py\nnovo.txt\ntestes\n");
    h.state_mut().file_dialog_result("delete", &folder.join("novo.txt"), "");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while ssh_far(&host, &format!("cd '{path}' && ls")).contains("novo.txt") {
        assert!(
            std::time::Instant::now() < until,
            "the file is still there: {:?} {:?}",
            folder.join("novo.txt").exists(),
            h.state().notifications.iter().map(|n| n.text.clone()).collect::<Vec<_>>()
        );
        h.run_steps(3);
    }
}

/// The connection drops: what is saved meanwhile stays here, and goes there when it is back.
#[test]
#[ignore = "needs an SSH server"]
fn by_ssh_the_connection_drops() {
    let (env, host, path) = ssh_setup("ssh cai");
    let config = std::env::var("RUSTIDE_SSH_CONFIG").unwrap();
    let good = std::fs::read_to_string(&config).unwrap();
    let own = env.profile.join("ssh.txt");
    std::fs::write(&own, &good).unwrap();
    let settings = serde_json::json!({ "update.check": false, "remote.SSH.configFile": own });
    std::fs::write(env.profile.join("User").join("settings.json"), settings.to_string()).unwrap();
    let mut h = harness(&env.folder);
    let open = super::Action::Run("_ssh.open".into(), Some(serde_json::json!({ "host": host, "path": path })));
    h.state_mut().actions.push(open.clone());
    wait_ssh(&mut h, "the copy", &|w| w.far_place().is_some());
    let a = h.state().folder.clone().unwrap().join("a.py");

    // Nobody answers at that port, and who was connected is not any more.
    std::fs::write(&own, good.lines().map(|l| if l.trim().starts_with("Port") { "  Port 9\n".into() } else { format!("{l}\n") }).collect::<String>()).unwrap();
    let all = std::path::PathBuf::from(&config);
    let drop_all = || {
        rustide_rpc::ssh::set_program(None, Some(all.clone()));
        let h = host.clone();
        let _ = std::thread::spawn(move || rustide_rpc::ssh::stream(&h, "pkill -u $(id -u) sshd-session", &[])).join();
        rustide_rpc::ssh::set_program(None, Some(own.clone()));
    };
    drop_all();
    wait_ssh(&mut h, "the fall", &|w| w.ssh.offline.is_some());
    h.state_mut().open_path(&a, None, false);
    h.run_steps(3);
    let id = h.state().active_doc_id().unwrap();
    h.state_mut().docs.get_mut(&id).unwrap().ed.set_text("sem = 'rede'\n");
    assert!(h.state_mut().save_doc(id, false));
    h.run_steps(3);
    // Closed and opened without a connection: the copy opens as it was.
    h.state_mut().actions.push(super::Action::Run("workbench.action.closeFolder".into(), None));
    h.run_steps(3);
    assert!(h.state().folder.is_none());
    h.state_mut().actions.push(open);
    wait_ssh(&mut h, "the copy without a connection", &|w| w.far_place().is_some() && w.ssh.offline.is_some());
    h.get_by_label_contains(&format!("SSH: {host}"));
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "sem = 'rede'\n");

    std::fs::write(&own, &good).unwrap();
    h.state_mut().actions.push(super::Action::Run("remote-ssh.reconnect".into(), None));
    wait_ssh(&mut h, "the connection back", &|w| w.ssh.offline.is_none() && w.scm.status.changes.iter().any(|c| c.path == a));
    rustide_rpc::ssh::set_program(None, Some(config.into()));
    assert_eq!(ssh_far(&host, &format!("cat '{path}/a.py'")), "sem = 'rede'\n");
}

#[test]
fn settings_open_over_the_editor() {
    let env = setup("janela");
    let mut h = harness(&env.folder);
    let run = |h: &mut Harness<'static, Workbench>, cmd: &str| {
        h.state_mut().actions.push(super::Action::Run(cmd.into(), None));
        h.run_steps(3);
    };
    let tabs = h.state().groups[0].tabs.len();
    run(&mut h, "workbench.action.openSettings");
    assert_eq!(h.state().modal.tab, Some(super::Tab::Settings));
    assert_eq!(h.state().groups[0].tabs.len(), tabs, "no tab was made");
    h.get_by_label("Buscar configurações").click();
    h.run_steps(2);
    h.press_key(Key::Escape);
    h.run_steps(3);
    assert!(h.state().modal.tab.is_none(), "Escape closes it");
    // Closing the editor closes the box, not the tab under it.
    run(&mut h, "workbench.action.openGlobalKeybindings");
    assert_eq!(h.state().modal.tab, Some(super::Tab::Keybindings));
    run(&mut h, "workbench.action.closeActiveEditor");
    assert!(h.state().modal.tab.is_none() && h.state().groups[0].tabs.len() == tabs);
    // It can become a tab, and then the command goes to that tab.
    run(&mut h, "workbench.action.openSettings");
    h.get_by_label("Abrir como aba").click();
    h.run_steps(3);
    assert!(h.state().modal.tab.is_none() && h.state().groups[0].tabs.contains(&super::Tab::Settings));
    run(&mut h, "workbench.action.openSettings");
    assert!(h.state().modal.tab.is_none());
    // Without it, the pages are tabs as before.
    h.state_mut().settings.set_user("workbench.editor.useModal", "off".into()).unwrap();
    run(&mut h, "workbench.action.openGlobalKeybindings");
    assert!(h.state().modal.tab.is_none() && h.state().groups[0].tabs.contains(&super::Tab::Keybindings));
}

#[test]
fn the_layout_picker_hides_the_status_bar() {
    let env = setup("layout-escolha");
    let mut h = harness(&env.folder);
    h.state_mut().actions.push(super::Action::Run("workbench.action.customizeLayout".into(), None));
    h.run_steps(3);
    h.get_by_label("Barra de status").click();
    h.run_steps(3);
    assert!(!h.state().settings.bool("workbench.statusBar.visible", true));
    h.state_mut().actions.push(super::Action::Run("_rustide.welcomeOnStartup".into(), Some(false.into())));
    h.run_steps(3);
    assert_eq!(h.state().settings.string("workbench.startupEditor"), "none");
}

/// Tests with a real container: `RUSTIDE_CONTAINER_IMAGE` is an image with Python that is already
/// on this computer. What they make has the label of the editor and is deleted at the end.
struct Made(std::path::PathBuf);

impl Drop for Made {
    fn drop(&mut self) {
        let name = rustide_container::container_name(&self.0);
        let docker = |a: &[&str]| std::process::Command::new("docker").args(a).output();
        let _ = docker(&["compose", "-p", &name, "down", "-t", "1"]);
        let _ = docker(&["rm", "-f", &name]);
        if let Ok(o) = docker(&["images", "-q", &name]) {
            String::from_utf8_lossy(&o.stdout).split_whitespace().for_each(|i| drop(docker(&["rmi", i])));
        }
        rustide_rpc::container::set_open(None);
    }
}

fn container_project(name: &str, config: &str) -> (Env, std::path::PathBuf, Made) {
    let env = setup(name);
    let own = serde_json::json!({ "update.check": false, "lsp.servers": { "python": ["python3", "/tmp/srv.py"] } });
    std::fs::write(env.profile.join("User").join("settings.json"), own.to_string()).unwrap();
    let folder = env.folder.join("loja nova");
    std::fs::create_dir_all(folder.join(".devcontainer")).unwrap();
    let image = std::env::var("RUSTIDE_CONTAINER_IMAGE").expect("RUSTIDE_CONTAINER_IMAGE");
    std::fs::write(folder.join(".devcontainer").join("devcontainer.json"), config.replace("IMAGEM", &image)).unwrap();
    std::fs::write(folder.join("a.py"), "x = 41\nx += 1\nprint(x)\n").unwrap();
    std::fs::write(
        folder.join("test_a.py"),
        "import unittest\n\nclass T(unittest.TestCase):\n    def test_certo(self):\n        self.assertEqual(1, 1)\n\n    def test_errado(self):\n        self.assertEqual(1, 2)\n",
    )
    .unwrap();
    let folder = rustide_git::strip_unc(&std::fs::canonicalize(&folder).unwrap());
    let made = Made(folder.clone());
    (env, folder, made)
}

fn screens(wb: &Workbench) -> String {
    wb.terminals.iter().map(|t| t.term.screen.lock().unwrap().text_between((0, 0), (200, 0))).collect()
}

/// The question, the commands of the configuration, a terminal, the tests, the libraries of
/// there, and back to this computer.
#[test]
#[ignore = "needs Docker and an image with Python"]
fn a_folder_in_a_container() {
    let config = r#"{ // um comentário
        "name": "Loja", "image": "IMAGEM", "containerEnv": {"DE_LA": "sim"},
        "remoteEnv": {"MEU": "${containerEnv:DE_LA}-remoto"},
        "postCreateCommand": "echo $MEU > /tmp/criado; echo fim-da-criacao", "postStartCommand": ["false"]
    }"#;
    let (_env, folder, _made) = container_project("conteiner", config);
    let mut h = harness(&folder);
    // The offer, and the question before anything runs.
    h.get_by_label("Reabrir no contêiner").simulate_click();
    h.run_steps(3);
    h.get_by_label_contains("echo $MEU > /tmp/criado");
    assert!(rustide_rpc::container::open().is_none());
    h.get_by_label("Abrir no contêiner").simulate_click();
    wait_ssh(&mut h, "the container", &|w| w.far_place().is_some());
    assert_eq!(h.state().far_place().unwrap().path, "/workspaces/loja nova");
    h.get_by_label_contains("Contêiner: Loja");
    assert!(h.state().output.iter().any(|l| l.1.contains("fim-da-criacao")));
    assert!(h.state().notifications.iter().any(|n| n.text.contains("falhou no contêiner: false")));

    // A terminal, with the path of a file of this computer in the command.
    let line = format!("uname; echo \"=$MEU=$(cat /tmp/criado)\"; python3 \"{}\"; which python3", folder.join("a.py").display());
    h.state_mut().run_in_terminal(&line, None);
    wait_ssh(&mut h, "the terminal", &|w| {
        let s = screens(w);
        ["Linux", "=sim-remoto=sim-remoto", "42", "/usr/local/bin/python3"].iter().all(|t| s.lines().any(|l| l.trim() == *t))
    });

    // The tests of the project run there and point at the files of here.
    h.state_mut().actions.push(super::Action::Run("testing.runAll".into(), None));
    wait_ssh(&mut h, "the tests", &|w| w.testing.board.count().total == 2);
    h.state_mut().actions.push(super::Action::Run("testing.runAll".into(), None));
    wait_ssh(&mut h, "the results", &|w| !w.testing.running() && w.testing.took.is_some());
    let c = h.state().testing.board.count();
    assert_eq!((c.passed, c.failed), (1, 1));

    // Git is the one of this computer, and a library of there opens to be read.
    assert!(rustide_rpc::remote::git_place(&folder).is_none());
    let lib = h.state().far_place().unwrap().host.local("/usr/local/lib/python3.13/abc.py");
    h.state_mut().open_path(&lib, None, false);
    h.run_steps(3);
    assert!(h.state().active_doc_id().is_some_and(|id| h.state().docs[&id].ed.model.text().contains("ABCMeta")), "{lib:?}");

    // Back here, the container stops; again, it is the same one and nothing is asked.
    let name = rustide_container::container_name(&folder);
    h.state_mut().actions.push(super::Action::Run("remote-containers.reopenLocally".into(), None));
    h.run_steps(4);
    assert!(h.state().far_place().is_none());
    let state = || {
        let o = std::process::Command::new("docker").args(["inspect", "-f", "{{.State.Status}}", &name]).output().unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    wait_ssh(&mut h, "the end of it", &|_| state() == "exited");
    h.state_mut().actions.push(super::Action::Run("remote-containers.reopenInContainer".into(), None));
    wait_ssh(&mut h, "the same container", &|w| w.far_place().is_some());
    assert!(h.state().dialog.is_none());
    let far = |c: &str| String::from_utf8(rustide_rpc::ssh::stream(&rustide_rpc::container::link(&name), c, &[]).unwrap().out).unwrap();
    let there = std::thread::scope(|s| s.spawn(|| far("cat /tmp/criado")).join().unwrap());
    assert_eq!(there, "sim-remoto\n");

    // Closing the editor stops it too.
    drop(h);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while state() != "exited" {
        assert!(std::time::Instant::now() < until, "it is still running");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// A Dockerfile that brings a language server, and the container made again.
#[test]
#[ignore = "needs Docker and an image with Python"]
fn servers_in_a_container() {
    let config = r#"{"build": {"dockerfile": "Dockerfile", "args": {"BASE": "IMAGEM"}}, "workspaceFolder": "/app"}"#;
    let (_env, folder, _made) = container_project("conteiner servidores", config);
    let server = r#"import sys, json
def send(m):
    b = json.dumps(m).encode()
    sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(b) + b); sys.stdout.buffer.flush()
while True:
    n = 0
    while (l := sys.stdin.buffer.readline()) not in (b"\r\n", b""):
        if l.lower().startswith(b"content-length:"): n = int(l.split(b":")[1])
    if not n: break
    m = json.loads(sys.stdin.buffer.read(n))
    if m.get("method") == "initialize": send({"jsonrpc": "2.0", "id": m["id"], "result": {"capabilities": {"textDocumentSync": 1}}})
    elif m.get("method") == "textDocument/didOpen":
        u = m["params"]["textDocument"]["uri"]
        open(u.replace("file://", "").replace("%20", " "))
        send({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": u, "diagnostics": [{"range": {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 1}}, "message": "de " + u}]}})
    elif "id" in m: send({"jsonrpc": "2.0", "id": m["id"], "result": None})
"#;
    std::fs::write(folder.join(".devcontainer").join("srv.py"), server).unwrap();
    std::fs::write(folder.join(".devcontainer").join("Dockerfile"), "ARG BASE\nFROM $BASE\nCOPY srv.py /tmp/srv.py\n").unwrap();
    let mut h = harness(&folder);
    h.state_mut().actions.push(super::Action::Run("remote-containers.reopenInContainer".into(), None));
    h.run_steps(3);
    h.get_by_label("Abrir no contêiner").simulate_click();
    wait_ssh(&mut h, "the container", &|w| w.far_place().is_some());
    let a = folder.join("a.py");
    h.state_mut().open_path(&a, None, false);
    wait_ssh(&mut h, "the server", &|w| w.problems.get(&a).is_some_and(|p| p.iter().any(|d| d.message == "de file:///app/a.py")));

    // Another configuration: it says so, and making it again asks first.
    let file = folder.join(".devcontainer").join("Dockerfile");
    std::fs::write(&file, "ARG BASE\nFROM $BASE\nCOPY srv.py /tmp/srv.py\nRUN echo nova > /tmp/nova\n").unwrap();
    h.state_mut().actions.push(super::Action::Run("remote-containers.rebuildContainer".into(), None));
    h.run_steps(3);
    h.get_by_label("Refazer o contêiner").simulate_click();
    h.run_steps(3);
    wait_ssh(&mut h, "the new container", &|w| w.far_place().is_some());
    h.state_mut().run_in_terminal("cat /tmp/nova", None);
    wait_ssh(&mut h, "what the new one has", &|w| screens(w).lines().any(|l| l.trim() == "nova"));
    let o = std::process::Command::new("docker").args(["images", "-q", &rustide_container::container_name(&folder)]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&o.stdout).lines().count(), 1, "the image of the first one is gone");
}

/// Compose, and a running container opened by its name, with its files copied.
#[test]
#[ignore = "needs Docker and an image with Python"]
fn compose_and_a_running_container() {
    let config = r#"{"dockerComposeFile": "compose.yml", "service": "app", "workspaceFolder": "/app"}"#;
    let (_env, folder, _made) = container_project("conteiner compose", config);
    let image = std::env::var("RUSTIDE_CONTAINER_IMAGE").unwrap();
    let compose = format!(
        "services:\n  app:\n    image: {image}\n    command: sleep infinity\n    init: true\n    working_dir: /srv/dentro\n    volumes:\n      - ..:/app\n"
    );
    std::fs::write(folder.join(".devcontainer").join("compose.yml"), compose).unwrap();
    let mut h = harness(&folder);
    h.state_mut().actions.push(super::Action::Run("remote-containers.reopenInContainer".into(), None));
    h.run_steps(3);
    h.get_by_label("Abrir no contêiner").simulate_click();
    wait_ssh(&mut h, "the service", &|w| w.far_place().is_some());
    let name = h.state().far_place().unwrap().host.name().to_string();
    assert_eq!(h.state().far_place().unwrap().path, "/app");

    let link = rustide_rpc::container::link(&name);
    let far = |c: &str| {
        let o = std::thread::scope(|s| s.spawn(|| rustide_rpc::ssh::stream(&link, c, &[]).unwrap()).join().unwrap());
        String::from_utf8(o.out).unwrap()
    };
    far("printf 'y = 1\\n' > /srv/dentro/b.py");
    h.state_mut().actions.push(super::Action::Run("remote-containers.attachToRunningContainer".into(), Some(serde_json::json!(name))));
    wait_ssh(&mut h, "its folders", &|w| w.quick.is_some());
    // The container cannot stop when the folder of here closes: it is still in use.
    h.get_by_label_contains("Abrir esta pasta").simulate_click();
    wait_ssh(&mut h, "the copy", &|w| w.far_place().is_some_and(|p| p.path == "/srv/dentro"));
    h.get_by_label_contains(&format!("Contêiner: {name}"));
    let b = h.state().folder.clone().unwrap().join("b.py");
    h.state_mut().open_path(&b, None, false);
    h.run_steps(3);
    let id = h.state().active_doc_id().unwrap();
    h.state_mut().docs.get_mut(&id).unwrap().ed.set_text("y = 2\n");
    assert!(h.state_mut().save_doc(id, false));
    wait_ssh(&mut h, "the file there", &|_| far("cat /srv/dentro/b.py") == "y = 2\n");
}

/// A tool from the list goes in the configuration, and is told before anything runs.
#[test]
fn a_tool_goes_in_the_container_configuration() {
    let env = setup("ferramenta");
    let file = env.folder.join(".devcontainer").join("devcontainer.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{\n  // meu\n  \"image\": \"python:3.13\"\n}\n").unwrap();
    let mut h = harness(&env.folder);
    h.state_mut().actions.push(super::Action::Run("remote-containers.configureContainerFeatures".into(), None));
    h.run_steps(4);
    h.get_by_label_contains("GitHub CLI").simulate_click();
    h.run_steps(4);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("// meu") && text.contains("ghcr.io/devcontainers/features/github-cli:1"), "{text}");
    h.get_by_label_contains("ghcr.io/devcontainers/features/github-cli:1");
    h.get_by_label("Refazer o contêiner");
}

/// Tools of the project, with one needing another, options, variables, something to start and an
/// access that is asked for. `RUSTIDE_CONTAINER_FEATURE` adds one from the internet.
fn with_tools(folder: &std::path::Path) {
    let put = |name: &str, about: &str, install: &str| {
        let d = folder.join(".devcontainer").join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("devcontainer-feature.json"), about).unwrap();
        std::fs::write(d.join("install.sh"), format!("#!/bin/sh\r\nset -e\r\n{install}\r\n")).unwrap();
    };
    put(
        "ola",
        r#"{"id": "ola", "version": "1.0.0", "dependsOn": {"./base": {}}, "options": {"quem": {"type": "string", "default": "x"}},
            "containerEnv": {"PATH": "/opt/ola:${PATH}"}, "capAdd": ["SYS_PTRACE"], "entrypoint": "/opt/ola/inicio.sh",
            "mounts": [{"source": "rustide-teste-${devcontainerId}", "target": "/guardado", "type": "volume"}], "postCreateCommand": "echo da-ferramenta > /tmp/ferramenta"}"#,
        "test -e /opt/base\nmkdir -p /opt/ola\nprintf '#!/bin/sh\\necho \"ola %s\"\\n' \"$QUEM\" > /opt/ola/ola\nprintf '#!/bin/sh\\necho sim > /tmp/iniciado\\n' > /opt/ola/inicio.sh\nchmod +x /opt/ola/*",
    );
    put("base", r#"{"id": "base", "version": "1.0.0"}"#, "echo \"$_REMOTE_USER:$_REMOTE_USER_HOME\" > /opt/base");
}

fn check_tools(h: &mut Harness<'static, Workbench>) {
    h.get_by_label("Abrir no contêiner").simulate_click();
    wait_ssh(h, "the question about the access", &|w| matches!(&w.dialog, Some(super::Dialog::Confirm { action, .. }) if action == "_container.allow"));
    assert!(rustide_rpc::container::open().is_none());
    h.run_steps(3);
    h.get_by_label_contains("--cap-add SYS_PTRACE");
    h.get_by_label("Permitir").simulate_click();
    wait_ssh(h, "the container", &|w| w.far_place().is_some());
    h.state_mut().run_in_terminal("ola; cat /opt/base /tmp/iniciado /tmp/ferramenta; test -d /guardado && echo guardado; command -v gh; echo fim", None);
    wait_ssh(h, "the terminal", &|w| screens(w).lines().any(|l| l.trim() == "fim"));
    let s = screens(h.state());
    for t in ["ola Ana's", "root:/root", "sim", "da-ferramenta", "guardado"] {
        assert!(s.lines().any(|l| l.trim() == t), "{t}\n{s}");
    }
    assert!(std::env::var("RUSTIDE_CONTAINER_FEATURE").is_err() || s.contains("/usr/bin/gh"), "{s}");
}

fn tools() -> String {
    let more = std::env::var("RUSTIDE_CONTAINER_FEATURE").map(|f| format!(", \"{f}\": {{}}")).unwrap_or_default();
    format!("\"features\": {{\"./ola\": {{\"quem\": \"Ana's\"}}{more}}}")
}

fn drop_volume(folder: &std::path::Path) {
    let v = format!("rustide-teste-{}", rustide_container::folder_id(folder));
    let _ = std::process::Command::new("docker").args(["volume", "rm", "-f", &v]).output();
}

#[test]
#[ignore = "needs Docker and an image with Python"]
fn tools_in_a_container() {
    let config = format!("{{\"image\": \"IMAGEM\", {}}}", tools());
    let (_env, folder, made) = container_project("conteiner ferramentas", &config);
    with_tools(&folder);
    let mut h = harness(&folder);
    h.state_mut().actions.push(super::Action::Run("remote-containers.reopenInContainer".into(), None));
    h.run_steps(3);
    h.get_by_label_contains("./ola");
    check_tools(&mut h);
    // Again, nothing is asked.
    h.state_mut().actions.push(super::Action::Run("remote-containers.reopenLocally".into(), None));
    h.run_steps(4);
    h.state_mut().actions.push(super::Action::Run("remote-containers.reopenInContainer".into(), None));
    wait_ssh(&mut h, "the same container", &|w| w.far_place().is_some());
    assert!(h.state().dialog.is_none());
    drop((h, made));
    drop_volume(&folder);
}

#[test]
#[ignore = "needs Docker and an image with Python"]
fn tools_in_a_compose_service() {
    let config = format!("{{\"dockerComposeFile\": \"compose.yml\", \"service\": \"app\", \"workspaceFolder\": \"/app\", {}}}", tools());
    let (_env, folder, made) = container_project("conteiner compose ferramentas", &config);
    with_tools(&folder);
    let image = std::env::var("RUSTIDE_CONTAINER_IMAGE").unwrap();
    let compose = format!(
        "services:\n  app:\n    image: {image}\n    command: [\"sh\", \"-c\", \"echo $$HOME > /tmp/casa; sleep infinity\"]\n    volumes:\n      - ..:/app\n"
    );
    std::fs::write(folder.join(".devcontainer").join("compose.yml"), compose).unwrap();
    let mut h = harness(&folder);
    h.state_mut().actions.push(super::Action::Run("remote-containers.reopenInContainer".into(), None));
    h.run_steps(3);
    check_tools(&mut h);
    // The command of the project still runs, with its own variable.
    h.state_mut().run_in_terminal("cat /tmp/casa; echo acabou", None);
    wait_ssh(&mut h, "its command", &|w| screens(w).lines().any(|l| l.trim() == "acabou"));
    assert!(screens(h.state()).lines().any(|l| l.trim() == "/root"));
    drop((h, made));
    drop_volume(&folder);
}

/// Turning the sync on from the gear, with a folder that another computer already uses.
#[test]
fn settings_go_from_one_computer_to_the_other() {
    use rustide_sync::{Place, FILE};
    let env = setup("sincronia");
    let user = env.profile.join("User");
    let cloud = env.folder.join("nuvem");
    std::fs::create_dir_all(&cloud).unwrap();
    std::fs::write(
        user.join("settings.json"),
        "{\n  // meu\n  \"update.check\": false,\n  \"editor.fontSize\": 15,\n  \"extensions.autoCheckUpdates\": false\n}\n",
    )
    .unwrap();
    let there = serde_json::json!({ "version": 1, "seen": { "x": 1 }, "extensions": [], "files": {
        "settings.json": "{\"editor.fontSize\": 20, \"editor.tabSize\": 2}", "keybindings.json": "[]", "profiles/Aulas/settings.json": "{}" } });
    std::fs::write(cloud.join(FILE), there.to_string()).unwrap();

    let mut h = harness(&env.folder);
    h.get_by_label("Gerenciar").simulate_click();
    h.run_steps(3);
    h.get_by_label("Sincronizar entre computadores...").simulate_click();
    h.run_steps(4);
    assert!(h.query_by_label("Outra pasta...").is_some(), "the box did not open");
    h.state_mut().sync_join(Place::Folder(cloud.clone()));
    let start = std::time::Instant::now();
    while h.query_by_label("Usar as do outro").is_none() {
        assert!(start.elapsed().as_secs() < 20, "the choice did not show up");
        std::thread::sleep(std::time::Duration::from_millis(20));
        h.step();
    }
    // The box takes its place in the middle.
    h.run_steps(3);
    assert!(!h.state().sync_on() && std::fs::read_to_string(user.join("settings.json")).unwrap().contains("15"));
    h.get_by_label("Usar as do outro").simulate_click();
    run_until(&mut h, "the settings to arrive", |wb| wb.sync_on() && wb.settings.get("editor.fontSize") == 20);
    h.run_steps(3);
    assert_eq!(h.state().settings.get("editor.tabSize"), 2);
    let text = std::fs::read_to_string(user.join("settings.json")).unwrap();
    assert!(text.contains("// meu") && user.join("profiles").join("Aulas").is_dir(), "{text}");
    assert!((h.state().font_size - 20.0).abs() < 0.1, "the editor did not take the new size");

    // A change made here goes by itself.
    h.state_mut().settings.set_user("editor.wordWrap", "on".into()).unwrap();
    run_until(&mut h, "the change to go", |_| std::fs::read_to_string(cloud.join(FILE)).is_ok_and(|t| t.contains("editor.wordWrap")));
    h.run_steps(3);
    h.get_by_label("Desligar").simulate_click();
    h.run_steps(4);
    assert!(!h.state().sync_on() && cloud.join(FILE).exists());
    assert_eq!(h.state().settings.get("editor.fontSize"), 20);
}

/// A window that starts with the sync on takes what came while it was closed, but not over a file
/// being edited.
#[test]
fn a_file_being_edited_holds_the_sync() {
    use rustide_sync::{Parts, Place, State, FILE};
    let env = setup("sincronia-edita");
    let user = env.profile.join("User");
    let cloud = env.folder.join("nuvem");
    std::fs::create_dir_all(&cloud).unwrap();
    State::new(Place::Folder(cloud.clone()), Parts::default()).save(&env.profile.join("sync")).unwrap();
    let mut h = harness(&env.folder);
    let file = user.join("settings.json");
    h.state_mut().open_path(&file, None, false);
    h.run_steps(2);
    let id = h.state().active_doc_id().unwrap();
    h.state_mut().docs.get_mut(&id).unwrap().ed.replace_ranges(vec![(0, 0, " ".into())]);
    let wait = std::time::Instant::now();
    while wait.elapsed() < std::time::Duration::from_secs(5) {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(!cloud.join(FILE).exists(), "it ran with a file being edited");
    h.state_mut().save_doc(id, false);
    run_until(&mut h, "the first round", |_| cloud.join(FILE).exists());
}
