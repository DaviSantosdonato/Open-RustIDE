//! Updates: the newest release on GitLab or GitHub that is newer than this build and has a file for
//! this platform, downloaded and checked against the SHA-256 published with it. Their APIs are not
//! used: GitHub's answers only 60 questions an hour to each internet address.
#![forbid(unsafe_code)]

use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

/// A place that publishes releases.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Host {
    GitLab,
    GitHub,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub host: Host,
    /// The address of the releases page.
    pub releases: String,
}

/// Where releases come from, the preferred one first.
pub fn sources() -> [Source; 3] {
    [
        Source { host: Host::GitLab, releases: "https://gitlab.com/openworld-lab-group/Open-RustIDE/-/releases".into() },
        Source { host: Host::GitHub, releases: "https://github.com/OpenWorld-lab/Open-RustIDE/releases".into() },
        Source { host: Host::GitHub, releases: "https://github.com/DaviSantosdonato/Open-RustIDE/releases".into() },
    ]
}

impl Source {
    fn latest_url(&self) -> String {
        match self.host {
            Host::GitLab => format!("{}/permalink/latest", self.releases),
            Host::GitHub => format!("{}/latest", self.releases),
        }
    }

    fn file(&self, version: &str, name: &str) -> String {
        match self.host {
            Host::GitLab => format!("{}/v{version}/downloads/{name}", self.releases),
            Host::GitHub => format!("{}/download/v{version}/{name}", self.releases),
        }
    }

    fn page(&self, version: &str) -> String {
        match self.host {
            Host::GitLab => format!("{}/v{version}", self.releases),
            Host::GitHub => format!("{}/tag/v{version}", self.releases),
        }
    }

    /// The version at the end of a release page's address; `None` for any other page.
    fn version_in(&self, address: &str) -> Option<String> {
        let marker = match self.host {
            Host::GitLab => "/-/releases/v",
            Host::GitHub => "/releases/tag/v",
        };
        let (_, v) = address.rsplit_once(marker)?;
        let ok = v.starts_with(|c: char| c.is_ascii_digit()) && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
        ok.then(|| v.to_string())
    }
}

/// Largest download accepted.
const MAX_BYTES: u64 = 300 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub url: String,
    /// Lowercase hex, from the release's `SHA256SUMS.txt`.
    pub sha256: String,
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

/// The file for this platform in a release, by its `SHA256SUMS.txt`. A file may still be on its way:
/// the macOS one arrives after the others.
fn pick(source: &Source, version: &str, sums: &str, suffix: &str) -> Option<Release> {
    let (sha256, name) =
        sums.lines().filter_map(|l| l.split_once([' ', '\t'])).map(|(h, n)| (h, n.trim_start().trim_start_matches('*'))).find(|(_, n)| n.ends_with(suffix))?;
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) || name.contains('/') {
        return None;
    }
    Some(Release { version: version.to_string(), url: source.file(version, name), sha256: sha256.to_lowercase(), page: source.page(version) })
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(900))
        .user_agent(concat!("open-rustide/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// What release `version` has for this platform, if its file is there already.
pub fn release(source: &Source, version: &str) -> Result<Option<Release>, String> {
    let resp = agent().get(&source.file(version, "SHA256SUMS.txt")).call().map_err(|e| format!("Não deu para consultar as versões: {e}"))?;
    let sums = resp.into_string().map_err(|e| format!("Resposta inválida do {:?}: {e}", source.host))?;
    Ok(pick(source, version, &sums, asset_suffix()))
}

/// The newest version among the sources, and where it is. One that doesn't answer is left out; it
/// is an error only when none answers.
pub fn newest(sources: &[Source]) -> Result<(String, &Source), String> {
    let answers = std::thread::scope(|s| {
        let asked: Vec<_> = sources.iter().map(|x| s.spawn(|| latest(x))).collect();
        asked.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("Não deu para consultar as versões".into()))).collect::<Vec<_>>()
    });
    let mut best: Option<(String, &Source)> = None;
    let mut errors = Vec::new();
    for (source, answer) in sources.iter().zip(answers) {
        match answer {
            Ok(v) if best.as_ref().is_none_or(|(b, _)| is_newer(&v, b)) => best = Some((v, source)),
            Ok(_) => {}
            Err(e) => errors.push(e),
        }
    }
    best.ok_or_else(|| errors.join("; "))
}

/// A source's newest version, by where its "latest release" page leads. The page itself is not
/// read, so this is light enough to ask often.
pub fn latest(source: &Source) -> Result<String, String> {
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(std::time::Duration::from_secs(20))
        .user_agent(concat!("open-rustide/", env!("CARGO_PKG_VERSION")))
        .build();
    let resp = agent.head(&source.latest_url()).call().map_err(|e| format!("Não deu para consultar as versões: {e}"))?;
    let to = resp.header("location").unwrap_or("");
    source.version_in(to).ok_or_else(|| format!("Resposta inválida do {:?}: sem a versão mais nova", source.host))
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
    if sha256_hex(&bytes) != r.sha256 {
        return Err("O arquivo baixado não confere com o SHA-256 publicado; nada foi instalado".into());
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
    fn picks_the_file_for_this_platform() {
        let (a, b) = ("AB".repeat(32), "cd".repeat(32));
        let sums = format!("{a}  open-rustide-linux-x64\n{b} *open-rustide-windows-x64.exe\nzz  open-rustide-macos-arm64\n");
        let hub = Source { host: Host::GitHub, releases: "https://example.org/r".into() };
        let lab = Source { host: Host::GitLab, ..hub.clone() };
        let r = pick(&hub, "0.4.9", &sums, "-linux-x64").unwrap();
        assert_eq!((r.version.as_str(), r.sha256), ("0.4.9", "ab".repeat(32)));
        assert_eq!((r.url.as_str(), r.page.as_str()), ("https://example.org/r/download/v0.4.9/open-rustide-linux-x64", "https://example.org/r/tag/v0.4.9"));
        let r = pick(&lab, "0.4.9", &sums, "-linux-x64").unwrap();
        assert_eq!((r.url.as_str(), r.page.as_str()), ("https://example.org/r/v0.4.9/downloads/open-rustide-linux-x64", "https://example.org/r/v0.4.9"));
        assert_eq!(pick(&hub, "0.4.9", &sums, "-windows-x64.exe").unwrap().sha256, b);
        assert_eq!(pick(&hub, "0.4.9", &sums, "-macos-arm64"), None, "not a SHA-256");
        assert_eq!(pick(&hub, "0.4.9", "", "-linux-x64"), None);
    }

    /// A server that always redirects to the same address.
    fn redirects(to: &'static str) -> String {
        use std::io::Write;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let _ = c.read(&mut [0u8; 2048]);
                let _ = write!(c, "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });
        address
    }

    #[test]
    fn takes_the_newest_of_the_two_places() {
        let find = |lab: &'static str, hub: &'static str| {
            let list = [Source { host: Host::GitLab, releases: redirects(lab) }, Source { host: Host::GitHub, releases: redirects(hub) }];
            newest(&list).map(|(v, s)| (v, s.host))
        };
        let (lab, gone) = ("https://x/g/p/-/releases/v0.4.22", "https://x/users/sign_in");
        assert_eq!(find(lab, "https://x/p/releases/tag/v0.4.21"), Ok(("0.4.22".into(), Host::GitLab)));
        assert_eq!(find(lab, "https://x/p/releases/tag/v0.4.30"), Ok(("0.4.30".into(), Host::GitHub)));
        assert_eq!(find(lab, "https://x/p/releases/tag/v0.4.22"), Ok(("0.4.22".into(), Host::GitLab)), "the same: the first place");
        assert_eq!(find(lab, gone), Ok(("0.4.22".into(), Host::GitLab)));
        assert_eq!(find(gone, "https://x/p/releases/tag/v0.4.21"), Ok(("0.4.21".into(), Host::GitHub)));
        assert!(find(gone, "https://x/p/-/releases/v1/../../evil").is_err());
        // The third place counts when the other two are gone.
        let list = [(Host::GitLab, gone), (Host::GitHub, gone), (Host::GitHub, "https://x/q/releases/tag/v0.4.24")]
            .map(|(host, to)| Source { host, releases: redirects(to) });
        let (version, from) = newest(&list).unwrap();
        assert_eq!((version.as_str(), from), ("0.4.24", &list[2]));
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

    /// Against the real places: the newest release is found and downloaded, and the
    /// SHA-256 matches. Network, so `cargo test -p rustide-update -- --ignored`.
    #[test]
    #[ignore]
    fn live_check_and_download() {
        let list = sources();
        let (version, source) = newest(&list).unwrap();
        let r = release(source, &version).unwrap().expect("a file for this platform");
        let dest = std::env::temp_dir().join(format!("rustide-update-{}", std::process::id())).join("novo.bin");
        download(&r, &dest).unwrap();
        assert!(std::fs::metadata(&dest).unwrap().len() > 1_000_000);
        let _ = std::fs::remove_dir_all(dest.parent().unwrap());
        assert!(release(source, "0.0.0").is_err());
        let bad = Release { sha256: "00".repeat(32), ..r };
        assert!(download(&bad, &std::env::temp_dir().join("rustide-update-bad.bin")).unwrap_err().contains("SHA-256"));
    }
}
