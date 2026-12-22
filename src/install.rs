//! Installing with no installer program: the executable copies itself to a per-user folder
//! (no administrator rights), and on Windows adds a Start menu shortcut and an entry in
//! Installed apps, whose "Uninstall" runs `open-rustide --uninstall`. On Linux it adds a
//! `.desktop` file. Updates reuse the same path: the new executable runs `--install`, waits for
//! the old one to close, and replaces it.

use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(windows)]
const UNINSTALL_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenRustIDE";

/// Where Open RustIDE installs: `%LOCALAPPDATA%\Programs\Open RustIDE` on Windows,
/// `~/.local/share/open-rustide` elsewhere. `OPEN_RUSTIDE_INSTALL_DIR` overrides it.
pub fn install_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("OPEN_RUSTIDE_INSTALL_DIR") {
        return PathBuf::from(d);
    }
    if cfg!(windows) {
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        base.join("Programs").join("Open RustIDE")
    } else {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        home.join(".local").join("share").join("open-rustide")
    }
}

/// Where this process's executable was when it started. Asked once: after an update swaps the
/// file, some systems answer with the old one's new name.
pub fn exe_path() -> Option<PathBuf> {
    static EXE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    EXE.get_or_init(|| std::env::current_exe().ok()).clone()
}

/// Whether updates may replace this executable by themselves: not a developer's build, which
/// lives in cargo's `target`.
pub fn updates_itself() -> bool {
    let Some(exe) = exe_path() else { return false };
    let parts: Vec<_> = exe.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    !parts.windows(2).any(|w| w[0] == "target" && (w[1] == "release" || w[1] == "debug"))
}

/// The version Installed apps shows, after an update swapped the installed copy.
pub fn note_version(version: &str) {
    #[cfg(windows)]
    if is_installed() {
        let _ = hidden(std::process::Command::new("reg").args(["add", UNINSTALL_KEY, "/v", "DisplayVersion", "/t", "REG_SZ", "/d", version, "/f"])).status();
    }
    #[cfg(not(windows))]
    let _ = version;
}

pub fn installed_exe() -> PathBuf {
    install_dir().join(if cfg!(windows) { "open-rustide.exe" } else { "open-rustide" })
}

/// Whether this process runs the installed copy.
pub fn is_installed() -> bool {
    let canon = |p: &Path| std::fs::canonicalize(p).ok();
    match (exe_path().and_then(|p| canon(&p)), canon(&installed_exe())) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

#[derive(Clone, Copy)]
pub struct Options {
    /// Start menu shortcut and Installed apps entry (or a `.desktop` file).
    pub shortcuts: bool,
    /// Open the installed copy afterwards.
    pub launch: bool,
}

/// Installs this executable and returns where it went.
pub fn install(opts: Options) -> Result<PathBuf, String> {
    let src = exe_path().ok_or("Não deu para achar o executável")?;
    let dest = installed_exe();
    copy_in(&src, &dest, Duration::from_secs(60))?;
    if opts.shortcuts {
        add_shortcuts(&dest)?;
    }
    if opts.launch {
        std::process::Command::new(&dest).spawn().map_err(|e| format!("Instalado, mas não deu para abrir: {e}"))?;
    }
    Ok(dest)
}

/// Copies `src` over `dest`. A running older copy can't be replaced, so this retries until it
/// closes or `wait` runs out. Copying onto itself does nothing.
fn copy_in(src: &Path, dest: &Path, wait: Duration) -> Result<(), String> {
    if std::fs::canonicalize(src).ok().is_some_and(|s| std::fs::canonicalize(dest).ok() == Some(s)) {
        return Ok(());
    }
    let dir = dest.parent().ok_or("Pasta de instalação inválida")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("Não deu para criar {}: {e}", dir.display()))?;
    let tmp = dest.with_extension("new");
    std::fs::copy(src, &tmp).map_err(|e| format!("Não deu para copiar para {}: {e}", dir.display()))?;
    let start = std::time::Instant::now();
    loop {
        match std::fs::rename(&tmp, dest) {
            Ok(()) => return Ok(()),
            Err(e) if start.elapsed() >= wait => {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("O Open RustIDE ainda está aberto em {}; feche-o e tente de novo ({e})", dest.display()));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(250)),
        }
    }
}

#[cfg(windows)]
fn hidden(cmd: &mut std::process::Command) -> &mut std::process::Command {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000) // CREATE_NO_WINDOW
}

#[cfg(windows)]
fn start_menu_link() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join(r"Microsoft\Windows\Start Menu\Programs\Open RustIDE.lnk")
}

#[cfg(windows)]
fn add_shortcuts(exe: &Path) -> Result<(), String> {
    use std::process::Command;
    // Paths go through the environment, so no quoting can break the script.
    let script = "$s=(New-Object -ComObject WScript.Shell).CreateShortcut($env:ORIDE_LNK);$s.TargetPath=$env:ORIDE_EXE;$s.WorkingDirectory=$env:ORIDE_DIR;$s.Description='Open RustIDE';$s.Save()";
    let ok = hidden(Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", script]))
        .env("ORIDE_LNK", start_menu_link())
        .env("ORIDE_EXE", exe)
        .env("ORIDE_DIR", exe.parent().unwrap_or(exe))
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        return Err("Não deu para criar o atalho no menu Iniciar".into());
    }
    let size_kb = std::fs::metadata(exe).map(|m| m.len() / 1024).unwrap_or(0).to_string();
    let exe_s = exe.to_string_lossy().into_owned();
    let dir_s = exe.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let uninstall = format!("\"{exe_s}\" --uninstall");
    let values: [(&str, &str, &str); 9] = [
        ("DisplayName", "REG_SZ", "Open RustIDE"),
        ("DisplayVersion", "REG_SZ", env!("CARGO_PKG_VERSION")),
        ("Publisher", "REG_SZ", "Open World"),
        ("DisplayIcon", "REG_SZ", &exe_s),
        ("InstallLocation", "REG_SZ", &dir_s),
        ("UninstallString", "REG_SZ", &uninstall),
        ("NoModify", "REG_DWORD", "1"),
        ("NoRepair", "REG_DWORD", "1"),
        ("EstimatedSize", "REG_DWORD", &size_kb),
    ];
    for (name, kind, data) in values {
        let ok =
            hidden(Command::new("reg").args(["add", UNINSTALL_KEY, "/v", name, "/t", kind, "/d", data, "/f"])).status().map(|s| s.success()).unwrap_or(false);
        if !ok {
            return Err(format!("Não deu para registrar o Open RustIDE em Aplicativos instalados ({name})"));
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn desktop_file() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join(".local/share/applications/open-rustide.desktop")
}

#[cfg(not(windows))]
fn add_shortcuts(exe: &Path) -> Result<(), String> {
    let f = desktop_file();
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=Open RustIDE\nComment=Editor de código nativo\nExec=\"{}\" %F\nTerminal=false\nCategories=Development;IDE;TextEditor;\n",
        exe.display()
    );
    std::fs::write(&f, text).map_err(|e| e.to_string())
}

/// Removes the shortcut and the Installed apps entry, then deletes the installed executable
/// once this process has closed. Settings and extensions stay in the user data folder.
pub fn uninstall() -> Result<(), String> {
    let exe = installed_exe();
    #[cfg(windows)]
    {
        use std::process::Command;
        let _ = std::fs::remove_file(start_menu_link());
        let _ = hidden(Command::new("reg").args(["delete", UNINSTALL_KEY, "/f"])).status();
        // The running executable can't delete itself: a hidden shell does it a moment later.
        // `rmdir` without /s only removes the folder if nothing else is left in it.
        let line = format!("ping -n 3 127.0.0.1 >nul & del /f /q \"{}\" & rmdir \"{}\"", exe.display(), install_dir().display());
        // cmd reads its own quoting, so the line goes through untouched.
        use std::os::windows::process::CommandExt;
        hidden(Command::new("cmd").raw_arg(format!("/c {line}"))).spawn().map_err(|e| e.to_string())?;
    }
    #[cfg(not(windows))]
    {
        let _ = std::fs::remove_file(desktop_file());
        let _ = std::fs::remove_file(&exe);
        let _ = std::fs::remove_dir(install_dir());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_in_and_replaces_an_older_copy() {
        let dir = std::env::temp_dir().join(format!("rustide-install-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("new.bin");
        std::fs::write(&src, b"v2").unwrap();
        let dest = dir.join("Programs").join("app.bin");
        copy_in(&src, &dest, Duration::from_secs(1)).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"v2");
        std::fs::write(&src, b"v3").unwrap();
        copy_in(&src, &dest, Duration::from_secs(1)).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"v3");
        assert!(!dest.with_extension("new").exists(), "no leftover");
        copy_in(&dest, &dest, Duration::from_secs(1)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file that is open for running can't be replaced; on Windows an open handle without
    /// delete sharing stands in for that, and the copy gives up with a clear message.
    #[cfg(windows)]
    #[test]
    fn a_locked_copy_fails_with_a_message() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("rustide-install-lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (src, dest) = (dir.join("new.bin"), dir.join("app.bin"));
        std::fs::write(&src, b"v2").unwrap();
        std::fs::write(&dest, b"v1").unwrap();
        let lock = std::fs::OpenOptions::new().read(true).share_mode(1).open(&dest).unwrap();
        let e = copy_in(&src, &dest, Duration::from_millis(600)).unwrap_err();
        assert!(e.contains("ainda está aberto"), "{e}");
        drop(lock);
        assert_eq!(std::fs::read(&dest).unwrap(), b"v1");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
