//! Searching and installing extensions from an open registry (Open VSX by default,
//! `extensions.registry.url`). Network work runs on background threads.

use super::{Severity, Workbench};
use rustide_extensions::registry::{self, Listing};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

pub enum Msg {
    Search(String, Result<Vec<Listing>, String>),
    Installed(String, Result<Box<rustide_extensions::Extension>, String>),
    Updates(Vec<Listing>),
    Popular(Vec<Listing>),
    Details(String, Option<Box<Listing>>),
}

#[derive(Default)]
pub struct Market {
    /// Query typed, and when it last changed (searches wait for typing to settle).
    seen: String,
    changed: Option<Instant>,
    /// Query the current results are for.
    pub searched: String,
    pub results: Vec<Listing>,
    pub error: Option<String>,
    pub searching: bool,
    /// Extension being downloaded and installed.
    pub installing: Option<String>,
    /// Newer releases of installed extensions, by lower-case id.
    pub updates: std::collections::HashMap<String, Listing>,
    updates_checked: bool,
    /// New versions to put in by themselves, one after the other.
    queue: Vec<Listing>,
    quiet: bool,
    first_tick: Option<Instant>,
    /// The most downloaded ones, asked for once when the view first opens.
    pub popular: Vec<Listing>,
    popular_asked: bool,
    /// What the registry says of the extensions whose page was opened; `None` while it is asked
    /// or when it knows nothing. A search answers without the README.
    pub details: std::collections::HashMap<String, Option<Listing>>,
    asking: usize,
    rx: Vec<Receiver<Msg>>,
}

impl Workbench {
    pub(super) fn registry_url(&self) -> String {
        let u = self.settings.string("extensions.registry.url");
        if u.trim().is_empty() {
            registry::DEFAULT_URL.into()
        } else {
            u
        }
    }

    /// Looks for newer releases of the person's own installed extensions, once per session.
    fn market_check_updates(&mut self) {
        // Not while the editor is still starting.
        let settled = self.market.first_tick.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(20) || self.view == super::View::Extensions;
        if self.market.updates_checked || !settled || !self.settings.bool("extensions.autoCheckUpdates", true) {
            return;
        }
        self.market.updates_checked = true;
        let root = rustide_config::paths::extensions_dir();
        let own: Vec<(String, String)> = self.extensions.iter().filter(|e| e.path.starts_with(&root)).map(|e| (e.id.clone(), e.version.clone())).collect();
        if own.is_empty() {
            return;
        }
        let base = self.registry_url();
        let (tx, rx) = channel();
        self.market.rx.push(rx);
        std::thread::spawn(move || {
            let found =
                own.into_iter().filter_map(|(id, v)| registry::latest(&base, &id).ok().flatten().filter(|l| registry::is_newer(&l.version, &v))).collect();
            let _ = tx.send(Msg::Updates(found));
        });
    }

    /// Installs these by itself, one after the other.
    pub fn market_enqueue(&mut self, list: Vec<Listing>) {
        self.market.queue.extend(list);
    }

    pub fn market_tick(&mut self) {
        self.market_check_updates();
        if self.market.installing.is_none() {
            if let Some(l) = self.market.queue.pop() {
                self.market.quiet = true;
                self.market_install(l);
            }
        }
        if !self.market.popular_asked && self.view == super::View::Extensions && self.settings.bool("extensions.showPopular", true) {
            self.market.popular_asked = true;
            let base = self.registry_url();
            let (tx, rx) = channel();
            self.market.rx.push(rx);
            std::thread::spawn(move || {
                // Without a connection the section stays out; searching says what is wrong.
                let _ = tx.send(Msg::Popular(registry::popular(&base).unwrap_or_default()));
            });
        }
        let q = self.ext_query.trim().to_string();
        if q != self.market.seen {
            self.market.seen = q.clone();
            self.market.changed = Some(Instant::now());
        }
        let settled = self.market.changed.is_some_and(|t| t.elapsed() > Duration::from_millis(450));
        if q.chars().count() >= 2 && q != self.market.searched && settled && !self.market.searching {
            self.market.searching = true;
            self.market.searched = q.clone();
            let base = self.registry_url();
            let (tx, rx) = channel();
            self.market.rx.push(rx);
            std::thread::spawn(move || {
                let r = registry::search(&base, &q);
                let _ = tx.send(Msg::Search(q, r));
            });
        }
        let mut done = Vec::new();
        self.market.rx.retain(|rx| match rx.try_recv() {
            Ok(m) => {
                done.push(m);
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(_) => false,
        });
        for m in done {
            match m {
                Msg::Search(q, r) => {
                    self.market.searching = false;
                    if q == self.market.searched {
                        match r {
                            Ok(l) => {
                                self.market.results = l;
                                self.market.error = None;
                            }
                            Err(e) => self.market.error = Some(e),
                        }
                    }
                }
                Msg::Details(id, l) => {
                    self.market.asking -= 1;
                    self.market.details.insert(id, l.map(|l| *l));
                }
                Msg::Popular(list) => self.market.popular = list,
                Msg::Updates(list) => {
                    if self.settings.bool("extensions.autoUpdate", true) {
                        self.market.queue.extend(list.iter().cloned());
                    }
                    self.market.updates = list.into_iter().map(|l| (l.id.to_lowercase(), l)).collect();
                }
                Msg::Installed(id, r) => {
                    self.market.installing = None;
                    self.market.updates.remove(&id.to_lowercase());
                    let quiet = std::mem::take(&mut self.market.quiet);
                    match r {
                        Ok(e) => {
                            // The extensions start again once, after the last one.
                            if self.market.queue.is_empty() {
                                self.restart_ext_host();
                            }
                            if quiet {
                                self.log(
                                    crate::i18n::t("Extensões"),
                                    &crate::tf!("{} agora está na versão {}", "{} is now at version {}", e.display_name, e.version),
                                );
                            } else {
                                self.selected_extension = Some(e.id.clone());
                                self.notify(Severity::Info, &crate::tf!("{} {} instalada.", "{} {} installed.", e.display_name, e.version));
                            }
                        }
                        Err(err) => self.notify(Severity::Error, &crate::tf!("Não deu para instalar {id}: {err}", "Couldn't install {id}: {err}")),
                    }
                }
            }
        }
    }

    /// Asks the registry about the extension whose page is open, once. True while it answers.
    pub fn market_details(&mut self, id: &str) -> bool {
        let key = id.to_lowercase();
        if !self.market.details.contains_key(&key) {
            self.market.details.insert(key.clone(), None);
            self.market.asking += 1;
            let (base, id) = (self.registry_url(), id.to_string());
            let (tx, rx) = channel();
            self.market.rx.push(rx);
            std::thread::spawn(move || {
                let l = registry::latest(&base, &id).ok().flatten().map(Box::new);
                let _ = tx.send(Msg::Details(key, l));
            });
        }
        self.market.asking > 0
    }

    /// What the registry says of an extension, if it was asked about it.
    pub fn listing(&self, id: &str) -> Option<&Listing> {
        let m = &self.market;
        let key = id.to_lowercase();
        m.updates
            .get(&key)
            .or_else(|| m.details.get(&key).and_then(|d| d.as_ref()))
            .or_else(|| m.results.iter().chain(&m.popular).find(|l| l.id.eq_ignore_ascii_case(id)))
    }

    /// No search, update check or install is still running.
    pub fn market_idle(&self) -> bool {
        self.market.rx.is_empty() && (self.market.updates_checked || !self.settings.bool("extensions.autoCheckUpdates", true))
    }

    /// What the button of a listing says, and whether it does something now.
    pub fn install_state(&self, id: &str) -> (&'static str, bool) {
        let free = self.market.installing.is_none();
        if self.market.installing.as_deref() == Some(id) {
            (crate::i18n::t("Baixando..."), false)
        } else if self.market.updates.contains_key(&id.to_lowercase()) {
            (crate::i18n::t("Atualizar"), free)
        } else if self.extensions.iter().any(|e| e.id.eq_ignore_ascii_case(id)) {
            (crate::i18n::t("Instalada"), false)
        } else {
            (crate::i18n::t("Instalar"), free)
        }
    }

    /// Turns the code of an extension on or off in the profile in use.
    pub fn set_extension_enabled(&mut self, id: &str, on: bool) {
        let off = self.settings.get("extensions.disabled").as_array().cloned().unwrap_or_default();
        let mut list: Vec<serde_json::Value> = off.into_iter().filter(|x| !x.as_str().is_some_and(|x| x.eq_ignore_ascii_case(id))).collect();
        if !on {
            list.push(id.into());
        }
        let _ = self.settings.set_user("extensions.disabled", if list.is_empty() { serde_json::Value::Null } else { list.into() });
        self.pending_settings_apply = true;
    }

    pub fn market_install(&mut self, l: Listing) {
        if self.market.installing.is_some() {
            return;
        }
        self.market.installing = Some(l.id.clone());
        let root = rustide_config::paths::extensions_dir();
        let (tx, rx) = channel();
        self.market.rx.push(rx);
        std::thread::spawn(move || {
            let r = registry::install(&l, &root).map(Box::new);
            let _ = tx.send(Msg::Installed(l.id.clone(), r));
        });
    }
}

/// 1234567 -> "1,2 mi", 4321 -> "4,3 mil".
pub fn short_count(n: u64) -> String {
    if crate::i18n::is_english() {
        return match n {
            0..=999 => n.to_string(),
            1_000..=999_999 => format!("{}K", n / 1000),
            _ => format!("{:.1}M", n as f64 / 1e6),
        };
    }
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1} mil", n as f64 / 1e3).replace('.', ","),
        _ => format!("{:.1} mi", n as f64 / 1e6).replace('.', ","),
    }
}
