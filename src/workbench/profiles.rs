//! Settings profiles (VS Code `userDataProfile`): each one is a folder with its own settings,
//! keybindings and snippets. The default profile is the `User` folder itself.

use super::commands::PROFILE_EXT;
use super::quick_input::PickItem;
use super::{Action, Dialog, Severity, Workbench};
use rustide_config::paths;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The files of a profile in one JSON, in the layout VS Code gives `.code-profile` files: each
/// part is JSON written as text.
fn pack(name: &str, dir: &Path) -> Value {
    let read = |f: &str| std::fs::read_to_string(dir.join(f)).ok();
    let mut out = json!({ "name": name });
    if let Some(t) = read("settings.json") {
        out["settings"] = json!(json!({ "settings": t }).to_string());
    }
    if let Some(t) = read("keybindings.json") {
        out["keybindings"] = json!(json!({ "keybindings": t }).to_string());
    }
    let snippets: serde_json::Map<String, Value> = std::fs::read_dir(dir.join("snippets"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.file_name().to_string_lossy().into_owned(), json!(std::fs::read_to_string(e.path()).ok()?))))
        .collect();
    if !snippets.is_empty() {
        out["snippets"] = json!(json!({ "snippets": snippets }).to_string());
    }
    out
}

/// Writes what `pack` made into `dir`.
fn unpack(v: &Value, dir: &Path) -> Result<(), String> {
    let part = |k: &str| v[k].as_str().and_then(|t| serde_json::from_str::<Value>(t).ok()).map(|p| p[k].clone()).unwrap_or(Value::Null);
    let (settings, keys, snippets) = (part("settings"), part("keybindings"), part("snippets"));
    if settings.is_null() && keys.is_null() && snippets.is_null() {
        return Err(crate::i18n::t("o arquivo não é um perfil").into());
    }
    let write = |to: PathBuf, t: &Value| match t.as_str() {
        Some(t) => std::fs::write(&to, t).map_err(|e| format!("{}: {e}", to.display())),
        None => Ok(()),
    };
    std::fs::create_dir_all(dir.join("snippets")).map_err(|e| e.to_string())?;
    write(dir.join("settings.json"), &settings)?;
    write(dir.join("keybindings.json"), &keys)?;
    for (name, text) in snippets.as_object().into_iter().flatten() {
        // Only a file name: nothing in the file can choose another folder.
        let plain = Path::new(name).file_name().is_some_and(|f| f.to_str() == Some(name));
        if plain && rustide_files::ops::validate_name(name).is_ok() {
            write(dir.join("snippets").join(name), text)?;
        }
    }
    Ok(())
}

fn copy_files(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to.join("snippets"))?;
    for f in ["settings.json", "keybindings.json"] {
        if from.join(f).exists() {
            std::fs::copy(from.join(f), to.join(f))?;
        }
    }
    for e in std::fs::read_dir(from.join("snippets")).into_iter().flatten().flatten() {
        std::fs::copy(e.path(), to.join("snippets").join(e.file_name()))?;
    }
    Ok(())
}

/// A folder name for a new profile, or what is wrong with it.
fn new_folder(name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    rustide_files::ops::validate_name(name)?;
    let dir = paths::profiles_dir().join(name);
    let taken = paths::profiles().iter().any(|p| p.to_lowercase() == name.to_lowercase());
    if name.contains(['/', '\\']) || name.starts_with('.') || name.ends_with('.') {
        return Err(crate::i18n::t("Esse nome não serve para um perfil").into());
    }
    if taken || name == crate::i18n::t("Padrão") {
        return Err(crate::tf!("Já existe um perfil chamado {name}", "There is already a profile named {name}"));
    }
    Ok(dir)
}

impl Workbench {
    pub fn switch_profile(&mut self, name: Option<&str>) {
        if let Err(e) = paths::set_active_profile(name) {
            self.notify(Severity::Error, &crate::tf!("Não deu para trocar de perfil: {e}", "Couldn't switch profile: {e}"));
            return;
        }
        self.reload_profile();
        let name = name.unwrap_or(crate::i18n::t("Padrão"));
        self.status(&crate::tf!("Perfil: {name}", "Profile: {name}"));
    }

    /// Reads the files of the profile in use again.
    pub fn reload_profile(&mut self) {
        self.settings.user_file = paths::user_settings_file();
        self.settings.reload();
        self.keybindings = super::load_keybindings(&self.extensions);
        self.snippet_cache.clear();
        self.fonts_loaded = false;
        self.pending_settings_apply = true;
    }

    /// The list of profiles; `cmd` runs with the name of the one chosen.
    pub fn pick_profile(&mut self, title: &str, cmd: &str, with_default: bool) {
        let active = paths::active_profile();
        let mark = |on: bool| if on { crate::i18n::t("em uso").to_string() } else { String::new() };
        let mut items = Vec::new();
        if with_default {
            items.push(PickItem {
                label: crate::i18n::t("Padrão").into(),
                detail: mark(active.is_none()),
                action: Action::Run(cmd.into(), Some(json!({ "name": null }))),
            });
        }
        for p in paths::profiles() {
            items.push(PickItem { label: p.clone(), detail: mark(active.as_deref() == Some(&p)), action: Action::Run(cmd.into(), Some(json!({ "name": p }))) });
        }
        if with_default {
            items.push(PickItem {
                label: crate::i18n::t("Criar um perfil...").into(),
                detail: String::new(),
                action: Action::Run("workbench.profiles.actions.createProfile".into(), None),
            });
        }
        self.open_picker(title, items);
    }

    pub fn new_profile(&mut self, name: &str, copy: bool) {
        let made = new_folder(name).and_then(|dir| {
            let from = paths::user_dir();
            if copy { copy_files(&from, &dir) } else { std::fs::create_dir_all(&dir) }.map_err(|e| e.to_string())
        });
        match made {
            Ok(()) => self.switch_profile(Some(name.trim())),
            Err(e) => self.notify(Severity::Error, &e),
        }
    }

    /// Asks before deleting; the files go to the editor's trash folder.
    pub fn ask_delete_profile(&mut self, name: &str) {
        self.dialog = Some(Dialog::Confirm {
            title: crate::tf!("Apagar o perfil '{name}'?", "Delete profile '{name}'?"),
            detail: crate::i18n::t("As configurações, os atalhos e os snippets dele vão para a pasta trash dos dados do editor.").into(),
            action: "deleteProfile".into(),
            target: paths::profiles_dir().join(name),
        });
    }

    pub fn delete_profile(&mut self, dir: &Path) {
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned());
        if paths::active_profile() == name {
            self.switch_profile(None);
        }
        if let Err(e) = self.move_to_trash(dir) {
            self.notify(Severity::Error, &e);
        }
    }

    pub fn export_profile(&mut self, to: &Path) {
        let name = paths::active_profile().unwrap_or_else(|| crate::i18n::t("Padrão").into());
        let text = serde_json::to_string_pretty(&pack(&name, &paths::user_dir())).unwrap_or_default();
        match std::fs::write(to, text) {
            Ok(()) => self.status(&crate::tf!("Perfil gravado em {}", "Profile saved to {}", to.display())),
            Err(e) => self.notify(Severity::Error, &format!("{}: {e}", to.display())),
        }
    }

    pub fn import_profile(&mut self, from: &Path) {
        let read = std::fs::read_to_string(from).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()));
        let done = read.and_then(|v| {
            let stem = from.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let wanted = v["name"].as_str().filter(|n| *n != crate::i18n::t("Padrão")).unwrap_or(&stem).to_string();
            // A name in use gets a number.
            let (name, dir) = (1..100)
                .map(|n| if n == 1 { wanted.clone() } else { format!("{wanted} {n}") })
                .find_map(|n| new_folder(&n).ok().map(|d| (n, d)))
                .ok_or_else(|| crate::i18n::t("Esse nome não serve para um perfil").to_string())?;
            unpack(&v, &dir)?;
            Ok(name)
        });
        match done {
            Ok(name) => self.switch_profile(Some(name.trim())),
            Err(e) => self.notify(Severity::Error, &crate::tf!("Não deu para ler o perfil: {e}", "Couldn't read the profile: {e}")),
        }
    }

    pub fn profile_file_dialog(&mut self, save: bool) {
        let d = rfd::FileDialog::new().add_filter(crate::i18n::t("Perfil"), &[PROFILE_EXT]);
        if save {
            let name = paths::active_profile().unwrap_or_else(|| "perfil".into());
            if let Some(f) = d.set_file_name(format!("{name}.{PROFILE_EXT}")).save_file() {
                self.export_profile(&f);
            }
        } else if let Some(f) = d.pick_file() {
            self.import_profile(&f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_survives_the_file() {
        let base = std::env::temp_dir().join(format!("rustide-perfil-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(a.join("snippets")).unwrap();
        std::fs::write(a.join("settings.json"), "// nota\n{ \"editor.tabSize\": 3 }").unwrap();
        std::fs::write(a.join("snippets").join("rust.json"), "{}").unwrap();
        let mut v = pack("Aulas", &a);
        assert_eq!(v["name"], "Aulas");
        // A file from elsewhere cannot write outside the profile.
        let bad = json!({ "snippets": { "../fora.json": "x", "rust.json": "{}" } });
        v["snippets"] = json!(bad.to_string());
        unpack(&v, &b).unwrap();
        assert_eq!(std::fs::read_to_string(b.join("settings.json")).unwrap(), "// nota\n{ \"editor.tabSize\": 3 }");
        assert!(b.join("snippets").join("rust.json").exists() && !b.join("fora.json").exists() && !b.join("keybindings.json").exists());
        assert!(unpack(&json!({ "name": "x" }), &base.join("c")).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }
}
