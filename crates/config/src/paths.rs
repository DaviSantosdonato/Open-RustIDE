//! Where Open RustIDE keeps user data (VS Code: `%APPDATA%\Code\User`, `~/.config/Code/User`,
//! `~/Library/Application Support/Code/User`).

use std::path::PathBuf;

pub fn user_data_dir() -> PathBuf {
    // Lets checks and screenshots run against an empty profile instead of the person's own.
    if let Some(d) = std::env::var_os("OPEN_RUSTIDE_DATA_DIR") {
        return PathBuf::from(d);
    }
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    };
    base.unwrap_or_else(|| PathBuf::from(".")).join("Open RustIDE")
}

/// Folders of the settings profiles, one each.
pub fn profiles_dir() -> PathBuf {
    user_data_dir().join("User").join("profiles")
}

fn active_profile_file() -> PathBuf {
    user_data_dir().join("User").join("profile.txt")
}

/// Names of the profiles besides the default one, in order.
pub fn profiles() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(profiles_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort_by_key(|n| n.to_lowercase());
    v
}

/// The profile in use; none for the default one, or when its folder is gone.
pub fn active_profile() -> Option<String> {
    let name = std::fs::read_to_string(active_profile_file()).ok()?.trim().to_string();
    profiles().into_iter().find(|p| *p == name)
}

pub fn set_active_profile(name: Option<&str>) -> std::io::Result<()> {
    let f = active_profile_file();
    match name {
        Some(n) => {
            std::fs::create_dir_all(profiles_dir())?;
            std::fs::write(f, n)
        }
        None if f.exists() => std::fs::remove_file(f),
        None => Ok(()),
    }
}

/// Where the settings, keybindings and snippets of the profile in use are.
pub fn user_dir() -> PathBuf {
    match active_profile() {
        Some(p) => profiles_dir().join(p),
        None => user_data_dir().join("User"),
    }
}

pub fn user_settings_file() -> PathBuf {
    user_dir().join("settings.json")
}

pub fn user_keybindings_file() -> PathBuf {
    user_dir().join("keybindings.json")
}

pub fn state_file() -> PathBuf {
    user_data_dir().join("state.json")
}

/// User extensions folder (`~/.open-rustide/extensions`, like `~/.vscode/extensions`).
pub fn extensions_dir() -> PathBuf {
    // An isolated profile keeps its own extensions too.
    if let Some(d) = std::env::var_os("OPEN_RUSTIDE_DATA_DIR") {
        return PathBuf::from(d).join("extensions");
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_default();
    home.join(".open-rustide").join("extensions")
}
