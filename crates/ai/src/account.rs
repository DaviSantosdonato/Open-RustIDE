//! The Open World account: signing up and in, the credit left and codes that add to it. The other
//! end is a New API panel (<https://github.com/QuantumNous/new-api>).
//!
//! The password goes to the panel once, to get a key made for the editor, and is kept nowhere.
//! Only the key is kept, in the vault, as any other service's. Google and GitHub open in the
//! browser, and the `app/` folder of the project's server brings the person back here.

use crate::{safe_url, Key};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const ID: &str = "openworld";
/// The address of the panel, once there is a public one. Empty: only who sets
/// `ai.openworld.url` sees the provider.
pub const PANEL: &str = "";
/// The name of the key in the person's account: they can revoke it there.
const KEY_NAME: &str = "Open RustIDE";
/// The panel takes a session for 15 minutes; a bit less, so it does not end on the way.
const SESSION: Duration = Duration::from_secs(14 * 60);
pub const NAME_MAX: usize = 20;
pub const PASSWORD_MIN: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    /// Wrong name or password.
    Wrong,
    /// Somebody has this name.
    Taken,
    /// The panel asks for a step only its site has: a captcha, a second factor.
    OnSite,
    /// New accounts are closed.
    Closed,
    /// The panel does not take codes yet.
    NoCodes,
    BadCode,
    /// The code sent by e-mail does not match.
    BadMailCode,
    MailTaken,
    /// The person gave up in the browser.
    Cancelled,
    /// Nobody came back from the browser.
    NoAnswer,
    /// The credit does not pay for the plan.
    NoCredit,
    /// The plan is gone, or the person had it as many times as allowed.
    PlanClosed,
    /// The purchase went out and no answer came: it may have worked.
    Unsure,
    /// Sign in again.
    Session,
    TooMany,
    Unreachable(String),
    Said(String),
}

/// How the panel counts and shows money.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coin {
    /// How many units make a dollar.
    pub per_dollar: f64,
    /// How many reais make a dollar, when the panel shows everything in reais.
    pub reais: Option<f64>,
}

impl Coin {
    fn of(status: &Value) -> Coin {
        let number = |k: &str| status[k].as_f64().filter(|n| *n > 0.0);
        let custom = status["quota_display_type"] == "CUSTOM" && status["custom_currency_symbol"] == "R$";
        Coin { per_dollar: number("quota_per_unit").unwrap_or(500_000.0), reais: number("custom_currency_exchange_rate").filter(|_| custom) }
    }

    /// The amount in the money it is shown in.
    pub fn amount(&self, units: i64) -> f64 {
        units as f64 / self.per_dollar * self.reais.unwrap_or(1.0)
    }
}

/// Money in the panel's own units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Credit {
    pub left: i64,
    pub used: i64,
    pub coin: Coin,
}

/// How long a plan lasts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lasts {
    Months(i64),
    Days(i64),
    /// Something else: only the site tells.
    Other,
}

/// A plan for sale, paid with the credit of the account.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub id: i64,
    pub name: String,
    pub line: String,
    /// In the panel's units, as the credit.
    pub price: i64,
    /// How much it lets the person use; 0 is no limit.
    pub amount: i64,
    pub lasts: Lasts,
}

/// A plan the person has.
#[derive(Clone, Debug, PartialEq)]
pub struct Sub {
    pub name: String,
    pub amount: i64,
    pub used: i64,
    /// When it ends, in seconds since 1970.
    pub until: i64,
}

impl Sub {
    /// The days left, today included; 0 is over.
    pub fn days(&self) -> i64 {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        (self.until - now + 86_399).max(0) / 86_400
    }

    pub fn to_json(&self) -> Value {
        json!({"name": self.name, "amount": self.amount, "used": self.used, "until": self.until})
    }

    pub fn from_json(v: &Value) -> Option<Sub> {
        Some(Sub { name: v["name"].as_str()?.into(), amount: v["amount"].as_i64()?, used: v["used"].as_i64()?, until: v["until"].as_i64()? })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plans {
    pub sale: Vec<Plan>,
    pub mine: Vec<Sub>,
}

/// Lives only in memory.
#[derive(Clone)]
pub struct Session {
    token: Key,
    since: Instant,
}

impl Session {
    pub fn alive(&self) -> bool {
        self.since.elapsed() < SESSION
    }
}

pub struct Entered {
    pub name: String,
    pub key: Key,
    pub session: Session,
    pub credit: Credit,
    pub plans: Option<Plans>,
}

/// The address the models are at.
pub fn api_url(panel: &str) -> String {
    format!("{}/v1", panel.trim().trim_end_matches('/'))
}

struct Panel {
    url: String,
    agent: ureq::Agent,
}

impl Panel {
    fn new(url: &str) -> Result<Panel, Problem> {
        let url = url.trim().trim_end_matches('/');
        let url = url.strip_suffix("/v1").unwrap_or(url).to_string();
        if !safe_url(&url) {
            return Err(Problem::Unreachable(url));
        }
        // No redirects: the password goes to this address and nowhere else.
        let agent =
            ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(15)).timeout(Duration::from_secs(30)).redirects(0).user_agent("open-rustide").build();
        Ok(Panel { url, agent })
    }

    fn ask(&self, method: &str, path: &str, token: Option<&Key>, body: Option<Value>) -> Result<Value, Problem> {
        let mut r = self.agent.request(method, &format!("{}{path}", self.url));
        if let Some(t) = token {
            r = r.set("authorization", &format!("Bearer {}", t.0));
        }
        let r = match body {
            Some(b) => r.set("content-type", "application/json").send_string(&b.to_string()),
            None => r.call(),
        };
        let r = match r {
            Ok(r) | Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => return Err(Problem::Unreachable(t.message().map(String::from).unwrap_or_else(|| t.kind().to_string()))),
        };
        let code = r.status();
        let mut s = String::new();
        r.into_reader().take(2_000_000).read_to_string(&mut s).map_err(|e| Problem::Unreachable(e.to_string()))?;
        match code {
            401 => return Err(Problem::Session),
            429 => return Err(Problem::TooMany),
            _ => {}
        }
        let v: Value = serde_json::from_str(&s).map_err(|_| Problem::Unreachable(format!("HTTP {code}")))?;
        // One of its answers says `code: true` instead.
        if code < 300 && (v["success"] == true || v["code"] == true) {
            return Ok(v["data"].clone());
        }
        Err(problem(&v, code))
    }

    fn status(&self) -> Result<Value, Problem> {
        self.ask("GET", "/api/status", None, None)
    }

    /// Whether the server has the page that brings a sign-in of the browser back to the editor.
    fn has_bridge(&self) -> bool {
        let r = self.agent.get(&format!("{}/app/logins.json", self.url)).call().ok();
        let mut s = String::new();
        r.is_some_and(|r| r.into_reader().take(10_000).read_to_string(&mut s).is_ok()) && serde_json::from_str::<Value>(&s).is_ok_and(|v| v["ponte"] == 1)
    }

    /// Once the panel let the person in: gets the editor's key.
    fn finish(&self, v: &Value) -> Result<Entered, Problem> {
        // Without a token, it asks for a second factor.
        let token = v["access_token"].as_str().map(|t| Key(t.into())).ok_or(Problem::OnSite)?;
        let user = &v["user"];
        let coin = Coin::of(&self.status()?);
        let text = |k: &str| user[k].as_str().filter(|t| !t.is_empty());
        Ok(Entered {
            name: text("email").or(text("username")).unwrap_or("").into(),
            key: editor_key(self, &token)?,
            plans: self.plans(&token, &coin).ok(),
            session: Session { token, since: Instant::now() },
            credit: Credit { left: user["quota"].as_i64().unwrap_or(0), used: user["used_quota"].as_i64().unwrap_or(0), coin },
        })
    }

    /// The plans for sale and the ones the person has. Takes a session: the key does not show them.
    fn plans(&self, token: &Key, coin: &Coin) -> Result<Plans, Problem> {
        let list = self.ask("GET", "/api/subscription/plans", Some(token), None)?;
        let own = self.ask("GET", "/api/subscription/self", Some(token), None)?;
        let text = |v: &Value| v.as_str().unwrap_or("").to_string();
        let all: Vec<&Value> = list.as_array().into_iter().flatten().map(|p| &p["plan"]).collect();
        let plan = |p: &&Value| {
            let n = p["duration_value"].as_i64().unwrap_or(0);
            Some(Plan {
                id: p["id"].as_i64()?,
                name: text(&p["title"]),
                line: text(&p["subtitle"]),
                price: (p["price_amount"].as_f64()? * coin.per_dollar).ceil() as i64,
                amount: p["total_amount"].as_i64()?,
                lasts: match p["duration_unit"].as_str() {
                    Some("month") => Lasts::Months(n),
                    Some("year") => Lasts::Months(n * 12),
                    Some("day") => Lasts::Days(n),
                    _ => Lasts::Other,
                },
            })
        };
        let sub = |s: &Value| {
            let s = &s["subscription"];
            let name = all.iter().find(|p| p["id"] == s["plan_id"]).map(|p| text(&p["title"])).unwrap_or_default();
            Some(Sub { name, amount: s["amount_total"].as_i64()?, used: s["amount_used"].as_i64()?, until: s["end_time"].as_i64()? })
        };
        Ok(Plans {
            sale: all.iter().filter(|p| p["allow_balance_pay"] != false).filter_map(plan).collect(),
            mine: own["subscriptions"].as_array().into_iter().flatten().filter_map(sub).collect(),
        })
    }
}

fn problem(v: &Value, code: u16) -> Problem {
    // The key of the message stays the same in every language.
    let said = v["message_key"].as_str().filter(|k| !k.is_empty()).or(v["message"].as_str()).unwrap_or("");
    match said {
        s if s.starts_with("Username or password is incorrect") => Problem::Wrong,
        s if s.starts_with("Username already exists") => Problem::Taken,
        s if s.starts_with("Email verification is enabled") => Problem::OnSite,
        s if s.starts_with("Verification code is incorrect") => Problem::BadMailCode,
        s if s.starts_with("Email address is already in use") => Problem::MailTaken,
        s if s.contains("registration has been disabled") => Problem::Closed,
        s if s.contains("confirm compliance terms") => Problem::NoCodes,
        s if s.starts_with("Redemption failed") => Problem::BadCode,
        s if s.starts_with("Insufficient balance") => Problem::NoCredit,
        s if ["Purchase limit for this plan", "Subscription plan is not enabled", "This plan does not allow balance"].iter().any(|k| s.starts_with(k)) => {
            Problem::PlanClosed
        }
        "" => Problem::Said(format!("HTTP {code}")),
        _ => Problem::Said(v["message"].as_str().unwrap_or(said).chars().take(300).collect()),
    }
}

/// What the panel takes, so the window shows only what works.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Door {
    /// New accounts confirm their e-mail with a code.
    pub email: bool,
    pub terms: bool,
    pub privacy: bool,
    /// Takes no new accounts with a password.
    pub closed: bool,
    /// Only its site lets people in with a password (a captcha).
    pub on_site: bool,
    /// The sign-ins of the browser: id and name.
    pub social: Vec<(String, String)>,
}

pub fn door(url: &str) -> Result<Door, Problem> {
    look(&Panel::new(url)?)
}

fn look(p: &Panel) -> Result<Door, Problem> {
    let s = p.status()?;
    let on = |k: &str| s[k] == true;
    let text = |v: &Value| v.as_str().map(String::from);
    let mut social: Vec<(String, String)> =
        s["custom_oauth_providers"].as_array().into_iter().flatten().filter_map(|o| Some((text(&o["slug"])?, text(&o["name"])?))).collect();
    if on("github_oauth") {
        social.push(("github".into(), "GitHub".into()));
    }
    // Google first: it is the one most people have.
    social.sort_by_key(|(id, _)| (id != "google", id != "github", id != "gitlab"));
    if !social.is_empty() && !p.has_bridge() {
        social.clear();
    }
    Ok(Door {
        email: on("email_verification"),
        terms: on("user_agreement_enabled"),
        privacy: on("privacy_policy_enabled"),
        closed: s["register_enabled"] == false || s["password_register_enabled"] == false,
        on_site: on("turnstile_check") || on("password_login_encryption_enabled"),
        social,
    })
}

/// What a new account takes besides the password.
pub struct New {
    pub email: String,
    pub code: String,
}

/// A name for the account out of the e-mail: the panel wants one, of up to 20 letters.
fn name_from(email: &str) -> String {
    use std::hash::{BuildHasher, Hasher};
    let base: String = email.split('@').next().unwrap_or("").chars().filter(char::is_ascii_alphanumeric).take(12).collect();
    let n = std::collections::hash_map::RandomState::new().build_hasher().finish() % 10_000_000;
    format!("{}-{n:07}", base.to_lowercase())
}

/// Signs in, making the account first when it is new, and gets the editor's key. `who` is the
/// name or the e-mail.
pub fn enter(url: &str, who: &str, password: &str, new: Option<New>) -> Result<Entered, Problem> {
    let p = Panel::new(url)?;
    let d = look(&p)?;
    if d.on_site {
        return Err(Problem::OnSite);
    }
    let mut who = who.trim().to_string();
    if let Some(n) = new {
        if d.closed {
            return Err(Problem::Closed);
        }
        let mut body = json!({"username": who, "password": password});
        if d.email {
            who = name_from(&n.email);
            body = json!({"username": who, "password": password, "email": n.email.trim(), "verification_code": n.code.trim()});
        }
        p.ask("POST", "/api/user/register", None, Some(body))?;
    }
    let v = p.ask("POST", "/api/user/login", None, Some(json!({"username": who, "password": password})))?;
    p.finish(&v)
}

/// Asks for a code to be sent to the e-mail of a new account.
pub fn send_code(url: &str, email: &str) -> Result<(), Problem> {
    Panel::new(url)?.ask("GET", &format!("/api/verification?email={}", enc(email.trim())), None, None).map(|_| ())
}

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Signs in through the browser (Google, GitHub): `open` gets the address, and this waits for the
/// person to come back. `done` and `cancelled` are what the browser then says.
pub fn enter_social(url: &str, login: &str, cancel: &AtomicBool, says: [&str; 3], open: impl FnOnce(String)) -> Result<Entered, Problem> {
    let io = |e: std::io::Error| Problem::Said(e.to_string());
    let p = Panel::new(url)?;
    let v = p.ask("POST", "/api/oauth/state", None, Some(json!({"provider": login, "intent": "login"})))?;
    let state = v["flow_token"].as_str().ok_or_else(|| Problem::Said("the panel did not start the sign-in".into()))?;
    let srv = TcpListener::bind("127.0.0.1:0").map_err(io)?;
    let port = srv.local_addr().map_err(io)?.port();
    open(format!("{}/app/entrar.html?login={}&estado={}&porta={port}", p.url, enc(login), enc(state)));
    let back = wait_browser(&srv, state, cancel, says)?;
    // The panel trades the code with Google or GitHub.
    let v = p.ask("GET", &format!("/api/oauth/{}?{back}", enc(login)), None, None)?;
    p.finish(&v)
}

/// Waits for the browser to come back from this very sign-in. Gives what came after the `?`.
fn wait_browser(srv: &TcpListener, state: &str, cancel: &AtomicBool, [done, cancelled, close]: [&str; 3]) -> Result<String, Problem> {
    srv.set_nonblocking(true).map_err(|e| Problem::Said(e.to_string()))?;
    let end = Instant::now() + Duration::from_secs(300);
    let (raw, coded) = (format!("state={state}"), format!("state={}", enc(state)));
    while Instant::now() < end {
        if cancel.load(Ordering::Relaxed) {
            return Err(Problem::Cancelled);
        }
        let Ok((mut c, _)) = srv.accept() else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let _ = c.set_nonblocking(false);
        let _ = c.set_read_timeout(Some(Duration::from_secs(5)));
        let mut line = String::new();
        let _ = BufReader::new((&c).take(16_384)).read_line(&mut line);
        let query = line.split_whitespace().nth(1).and_then(|t| t.strip_prefix("/callback?")).unwrap_or("");
        // Anything else that knocks on this port is ignored.
        let mine = query.split('&').any(|q| q == raw || q == coded);
        let good = mine && query.split('&').any(|q| q.starts_with("code="));
        let (status, title, text) = match (mine, good) {
            (false, _) => ("404 Not Found", "404", ""),
            (_, true) => ("200 OK", done, close),
            _ => ("200 OK", cancelled, close),
        };
        let page = format!(
            "<!doctype html><meta charset=utf-8><meta name=viewport content='width=device-width'><title>Open World</title><style>:root{{color-scheme:light dark}}body{{margin:0;min-height:100vh;display:grid;place-items:center;font:16px/1.5 system-ui;text-align:center}}</style><div><h1>{title}</h1><p>{text}</p></div>"
        );
        let _ = write!(c, "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len());
        if good {
            return Ok(query.to_string());
        } else if mine {
            return Err(Problem::Cancelled);
        }
    }
    Err(Problem::NoAnswer)
}

/// The key made for the editor: the one from before, or a new one.
fn editor_key(p: &Panel, token: &Key) -> Result<Key, Problem> {
    let find = || -> Result<Option<i64>, Problem> {
        let v = p.ask("GET", "/api/token/?p=1&page_size=100", Some(token), None)?;
        let good = |t: &&Value| t["name"] == KEY_NAME && t["status"] == 1 && t["unlimited_quota"] == true && t["expired_time"] == -1;
        Ok(v["items"].as_array().into_iter().flatten().find(good).and_then(|t| t["id"].as_i64()))
    };
    let id = match find()? {
        Some(id) => id,
        None => {
            // Without a limit of its own: what limits it is the credit of the account.
            let new = json!({"name": KEY_NAME, "expired_time": -1, "unlimited_quota": true, "allow_user_quota_query": true});
            p.ask("POST", "/api/token/", Some(token), Some(new))?;
            find()?.ok_or_else(|| Problem::Said("the panel did not make the key".into()))?
        }
    };
    let v = p.ask("POST", &format!("/api/token/{id}/key"), Some(token), None)?;
    let k = v["key"].as_str().filter(|k| !k.is_empty()).ok_or_else(|| Problem::Said("the panel did not give the key".into()))?;
    Ok(Key(if k.starts_with("sk-") { k.into() } else { format!("sk-{k}") }))
}

/// What is left, with the key only. The panel takes few of these: about 20 in 20 minutes.
pub fn credit(url: &str, key: &Key) -> Result<Credit, Problem> {
    let p = Panel::new(url)?;
    let v = p.ask("GET", "/api/usage/token/", Some(key), None)?;
    let user = &v["user_quota"];
    let left = user["total_available"].as_i64().ok_or_else(|| Problem::Said("this key does not show the credit".into()))?;
    Ok(Credit { left, used: user["total_used"].as_i64().unwrap_or(0), coin: Coin::of(&p.status()?) })
}

/// Turns a code into credit. Gives how many units it added.
pub fn redeem(url: &str, session: &Session, code: &str) -> Result<i64, Problem> {
    if !session.alive() {
        return Err(Problem::Session);
    }
    let v = Panel::new(url)?.ask("POST", "/api/user/topup", Some(&session.token), Some(json!({"key": code.trim()})))?;
    v.as_i64().ok_or_else(|| Problem::Said("the panel did not say how much was added".into()))
}

/// The plans, while the session lasts.
pub fn plans(url: &str, session: &Session, coin: &Coin) -> Result<Plans, Problem> {
    if !session.alive() {
        return Err(Problem::Session);
    }
    Panel::new(url)?.plans(&session.token, coin)
}

/// Takes a plan, paid with the credit. `None`: it worked, and the new list did not come.
pub fn subscribe(url: &str, session: &Session, id: i64, coin: &Coin) -> Result<Option<Plans>, Problem> {
    if !session.alive() {
        return Err(Problem::Session);
    }
    let p = Panel::new(url)?;
    p.ask("POST", "/api/subscription/balance/pay", Some(&session.token), Some(json!({"plan_id": id}))).map_err(|e| match e {
        Problem::Unreachable(_) => Problem::Unsure,
        e => e,
    })?;
    Ok(p.plans(&session.token, coin).ok())
}

/// Whether an error of the chat means the credit is over.
pub fn is_out_of_credit(error: &str) -> bool {
    let l = error.to_lowercase();
    l.contains("insufficient_user_quota") || (l.contains("quota") && ["insufficient", "not enough", "exhausted"].iter().any(|w| l.contains(w)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_errors() {
        assert_eq!(api_url(" https://a.com/ "), "https://a.com/v1");
        assert_eq!(Panel::new("https://a.com/v1").ok().map(|p| p.url), Some("https://a.com".into()));
        assert!(Panel::new("http://a.com").is_err(), "a password never goes in the open");
        assert!(PANEL.is_empty() || safe_url(PANEL));
        let said = |k: &str| problem(&json!({"message": "traduzida", "message_key": k}), 200);
        assert_eq!(said("Username already exists or has been deleted"), Problem::Taken);
        assert_eq!(said("Other"), Problem::Said("traduzida".into()));
        assert_eq!(said("Verification code is incorrect or has expired"), Problem::BadMailCode);
        assert_eq!(enc("a+b@c.com"), "a%2Bb%40c.com");
        for mail in ["davi.santos.donato.comprido@a.com", "@", "é@a.com"] {
            assert!((1..=NAME_MAX).contains(&name_from(mail).chars().count()), "{mail}");
        }
        assert_eq!(problem(&json!({}), 500), Problem::Said("HTTP 500".into()));
        assert!(is_out_of_credit("User quota is insufficient (HTTP 403)") && !is_out_of_credit("rate limit"));
    }
}
