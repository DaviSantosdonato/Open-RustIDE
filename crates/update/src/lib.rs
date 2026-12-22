//! Updates: the newest release on GitHub that is newer than this build and has a file for this
//! platform, downloaded and checked against the SHA-256 that GitHub publishes for it.
#![forbid(unsafe_code)]

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

pub const RELEASES_URL: &str = "https://api.github.com/repos/OpenWorld-lab/Open-RustIDE/releases?per_page=10";

/// Largest download accepted.
const MAX_BYTES: u64 = 300 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub size: u64,
    /// Lowercase hex, when GitHub lists a digest for the file.
    pub sha256: Option<String>,
    /// The release's page, for notes.
    pub page: String,
}

/// The end of the release file name for this platform, as the release workflow names them.
pub fn asset_suffix() -> &'static str {
    if cfg!(windows) {
        "-windows-x64.exe"
    } else if cfg!(target_os = "macos") {
        "-macos-arm64"
    } else {
        "-linux-x64"
    }
}

/// Whether dotted version `a` is newer than `b` (`v` prefixes ignored; a pre-release such as
/// `1.0.0-rc1` is older than `1.0.0`).
pub fn is_newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| {
        let v = v.trim().trim_start_matches('v');
        let (core, pre) = match v.split_once('-') {
            Some((c, p)) => (c, Some(p.to_string())),
            None => (v, None),
        };
        let nums: Vec<u64> = core.split('.').map(|x| x.parse().unwrap_or(0)).collect();
        (nums, pre)
    };
    let (na, pa) = parse(a);
    let (nb, pb) = parse(b);
    for i in 0..na.len().max(nb.len()) {
        let (x, y) = (na.get(i).copied().unwrap_or(0), nb.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    match (pa, pb) {
        (None, Some(_)) => true,
        (Some(x), Some(y)) => x > y,
        _ => false,
    }
}

/// The newest release in a `GET /releases` answer that is newer than `current` and has a file
/// ending in `suffix`. Drafts are skipped; pre-releases count, since every release so far is one.
pub fn pick(releases: &Value, current: &str, suffix: &str) -> Option<Release> {
    let mut best: Option<Release> = None;
    for r in releases.as_array()? {
        if r["draft"] == true {
            continue;
        }
        let Some(tag) = r["tag_name"].as_str() else { continue };
        let version = tag.trim_start_matches('v').to_string();
        if !is_newer(&version, current) || best.as_ref().is_some_and(|b| !is_newer(&version, &b.version)) {
            continue;
        }
        let asset = r["assets"].as_array().into_iter().flatten().find(|a| a["name"].as_str().is_some_and(|n| n.ends_with(suffix)));
        let Some(a) = asset else { continue };
        let Some(url) = a["browser_download_url"].as_str().filter(|u| u.starts_with("https://")) else { continue };
        best = Some(Release {
            version,
            url: url.to_string(),
            size: a["size"].as_u64().unwrap_or(0),
            sha256: a["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).map(str::to_lowercase),
            page: r["html_url"].as_str().unwrap_or("").to_string(),
        });
    }
    best
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(900))
        .user_agent(concat!("open-rustide/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// Asks GitHub for a release newer than `current`.
pub fn check(url: &str, current: &str) -> Result<Option<Release>, String> {
    let resp = agent().get(url).set("Accept", "application/vnd.github+json").call().map_err(|e| format!("Não deu para consultar as versões: {e}"))?;
    let text = resp.into_string().map_err(|e| format!("Resposta inválida do GitHub: {e}"))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("Resposta inválida do GitHub: {e}"))?;
    Ok(pick(&v, current, asset_suffix()))
}

/// Hex SHA-256 of some bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Downloads the release file to `dest`, refusing it if it is too big or its SHA-256 differs.
pub fn download(r: &Release, dest: &Path) -> Result<(), String> {
    let resp = agent().get(&r.url).call().map_err(|e| format!("Não deu para baixar: {e}"))?;
    let mut bytes = Vec::new();
    resp.into_reader().take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|e| format!("Download interrompido: {e}"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("O arquivo da versão nova é grande demais".into());
    }
    if r.size > 0 && bytes.len() as u64 != r.size {
        return Err(format!("Download incompleto: {} de {} bytes", bytes.len(), r.size));
    }
    if let Some(want) = &r.sha256 {
        let got = sha256_hex(&bytes);
        if &got != want {
            return Err("O arquivo baixado não confere com o SHA-256 publicado; nada foi instalado".into());
        }
    }
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = dest.with_extension("part");
    std::fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
    }
    std::fs::rename(&tmp, dest).map_err(|e| e.to_string())
}

/// How a replaced executable is named while its process may still be running.
fn aside_prefix(exe: &Path) -> String {
    format!("{}.old-", exe.file_name().unwrap_or_default().to_string_lossy())
}

/// Puts `new` in the place of `exe`, even while `exe` is running: the old file is renamed aside
/// (Windows allows that for a running program) and comes back if the new one can't take its place.
/// The path stays the same, so shortcuts keep working.
pub fn swap_in(new: &Path, exe: &Path) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("Não deu para trocar {}: {e}", exe.display());
    let dir = exe.parent().ok_or("Pasta do executável inválida")?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let tag = format!("{}-{stamp}", std::process::id());
    let fresh = dir.join(format!("{}.new-{tag}", exe.file_name().unwrap_or_default().to_string_lossy()));
    let aside = dir.join(format!("{}{tag}", aside_prefix(exe)));
    // Copied first: the download may be on another disk, and a rename never leaves half a file.
    if let Err(e) = std::fs::copy(new, &fresh) {
        let _ = std::fs::remove_file(&fresh);
        return Err(fail(e));
    }
    let done = std::fs::rename(exe, &aside).and_then(|_| {
        std::fs::rename(&fresh, exe).inspect_err(|_| {
            let _ = std::fs::rename(&aside, exe);
        })
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&fresh);
    }
    done.map_err(fail)?;
    remove_leftovers(exe);
    Ok(())
}

/// Deletes the executables replaced by past updates. One still running stays for the next time.
pub fn remove_leftovers(exe: &Path) {
    let prefix = aside_prefix(exe);
    let Some(entries) = exe.parent().and_then(|d| std::fs::read_dir(d).ok()) else { return };
    for e in entries.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&prefix)) {
        let _ = std::fs::remove_file(e.path());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn versions_compare() {
        assert!(is_newer("0.3.0", "0.2.0"));
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(is_newer("1.0.0", "1.0.0-rc1"));
        assert!(!is_newer("1.0.0-rc1", "1.0.0"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
    }

    #[test]
    fn picks_the_newest_release_with_a_file_for_this_platform() {
        let asset = |v: &str, os: &str| json!({"name": format!("open-rustide-{v}-{os}"), "size": 10, "digest": "sha256:ABCD", "browser_download_url": format!("https://example.org/{v}/{os}")});
        let v = json!([
            {"tag_name": "v0.5.0", "draft": true, "assets": [asset("0.5.0", "windows-x64.exe")]},
            {"tag_name": "v0.4.0", "draft": false, "assets": [asset("0.4.0", "linux-x64")]},
            {"tag_name": "v0.3.0", "draft": false, "prerelease": true, "html_url": "https://example.org/r/0.3.0", "assets": [asset("0.3.0", "windows-x64.exe")]},
            {"tag_name": "v0.2.5", "draft": false, "assets": [asset("0.2.5", "windows-x64.exe")]},
            {"tag_name": "v0.1.0", "draft": false, "assets": [asset("0.1.0", "windows-x64.exe")]}
        ]);
        let r = pick(&v, "0.2.0", "-windows-x64.exe").unwrap();
        assert_eq!((r.version.as_str(), r.sha256.as_deref(), r.page.as_str()), ("0.3.0", Some("abcd"), "https://example.org/r/0.3.0"));
        assert_eq!(pick(&v, "0.2.0", "-linux-x64").unwrap().version, "0.4.0");
        assert_eq!(pick(&v, "0.4.0", "-windows-x64.exe"), None);
    }

    /// The names the release workflow uses carry no version, so the README can link to them.
    #[test]
    fn picks_files_named_without_the_version() {
        let v = json!([{"tag_name": "v0.4.9", "assets": [{"name": "open-rustide-windows-x64.exe", "browser_download_url": "https://example.org/a"}]}]);
        assert_eq!(pick(&v, "0.4.8", "-windows-x64.exe").unwrap().version, "0.4.9");
    }

    #[test]
    fn swaps_the_executable_in_place() {
        let dir = std::env::temp_dir().join(format!("rustide-swap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("app")).unwrap();
        let (new, exe) = (dir.join("novo.bin"), dir.join("app").join("app.exe"));
        std::fs::write(&new, b"v2").unwrap();
        std::fs::write(&exe, b"v1").unwrap();
        std::fs::write(dir.join("app").join("outro.txt"), b"fica").unwrap();
        swap_in(&new, &exe).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"v2");
        assert_eq!(std::fs::read_dir(dir.join("app")).unwrap().count(), 2, "only the app and the unrelated file");
        // A download that is gone leaves the app as it was.
        assert!(swap_in(&dir.join("nada.bin"), &exe).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"v2");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hashes() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    /// Against the real repository: an old version finds a release, downloads it and the
    /// SHA-256 matches. Network, so `cargo test -p rustide-update -- --ignored`.
    #[test]
    #[ignore]
    fn live_github_check_and_download() {
        let r = check(RELEASES_URL, "0.0.1").unwrap().expect("a release");
        assert!(r.sha256.is_some(), "GitHub lists a digest");
        let dest = std::env::temp_dir().join(format!("rustide-update-{}", std::process::id())).join("novo.bin");
        download(&r, &dest).unwrap();
        assert_eq!(std::fs::metadata(&dest).unwrap().len(), r.size);
        let _ = std::fs::remove_dir_all(dest.parent().unwrap());
        assert_eq!(check(RELEASES_URL, "99.0.0").unwrap(), None);
        let bad = Release { sha256: Some("00".repeat(32)), ..r };
        assert!(download(&bad, &std::env::temp_dir().join("rustide-update-bad.bin")).unwrap_err().contains("SHA-256"));
    }
}
