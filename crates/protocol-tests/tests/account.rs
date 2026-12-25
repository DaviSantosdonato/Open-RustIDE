//! The Open World account against a stand-in of its panel, with the sign-ins of the browser.

use rustide_ai::account::{door, enter, enter_social, send_code, subscribe, Lasts, New, Problem};
use rustide_protocol_tests::service::Service;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};

const SAYS: [&str; 3] = ["feito", "cancelado", "feche"];

fn panel(logins: bool) -> (Service, String) {
    let s = Service::start();
    s.logins.store(logins, Ordering::Relaxed);
    let url = s.url.trim_end_matches("/v1").to_string();
    (s, url)
}

fn get(port: &str, path: &str) -> String {
    let mut c = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
    write!(c, "GET {path} HTTP/1.1\r\nhost: x\r\n\r\n").unwrap();
    let mut s = String::new();
    let _ = c.read_to_string(&mut s);
    s
}

#[test]
fn shows_only_what_the_panel_takes() {
    let (_s, url) = panel(false);
    assert_eq!(door(&url), Ok(Default::default()));
    let (_s, url) = panel(true);
    let d = door(&url).unwrap();
    assert_eq!(d.social.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["google", "github"]);
    assert!(d.email && d.terms && !d.privacy && !d.closed && !d.on_site);
}

#[test]
fn a_new_account_confirms_its_email() {
    let (s, url) = panel(true);
    send_code(&url, " ana@exemplo.com ").unwrap();
    let new = |code: &str| enter(&url, "ana@exemplo.com", "senha-boa", Some(New { email: "ana@exemplo.com".into(), code: code.into() }));
    assert_eq!(new("000000").err(), Some(Problem::BadMailCode));
    assert!(s.bodies("/api/user/login").is_empty());
    assert_eq!(new(" 123456 ").ok().unwrap().key.0, "sk-panel");
    let sent = s.bodies("/api/user/register").pop().unwrap();
    assert!(sent["email"] == "ana@exemplo.com" && sent["username"].as_str().unwrap().starts_with("ana-"), "{sent}");
}

#[test]
fn signs_in_through_the_browser() {
    let (_s, url) = panel(true);
    // The browser: first a stranger knocks on the port, then the right answer comes.
    let browser = |back: &'static str| {
        move |u: String| {
            assert!(u.contains("/app/entrar.html?login=google&estado=estado%2B1&porta="), "{u}");
            let port = u.rsplit('=').next().unwrap().to_string();
            std::thread::spawn(move || {
                assert!(get(&port, "/callback?code=roubado&state=outro").contains("404"));
                get(&port, &format!("/callback?{back}"));
            });
        }
    };
    let on = AtomicBool::new(false);
    let e = enter_social(&url, "google", &on, SAYS, browser("code=c1&state=estado%2B1")).ok().unwrap();
    assert_eq!((e.name.as_str(), e.key.0.as_str()), ("ana@exemplo.com", "sk-panel"));
    let no = enter_social(&url, "google", &on, SAYS, browser("error=access_denied&state=estado%2B1"));
    assert_eq!(no.err(), Some(Problem::Cancelled));
    let off = AtomicBool::new(true);
    assert_eq!(enter_social(&url, "google", &off, SAYS, |_| {}).err(), Some(Problem::Cancelled));
}

#[test]
fn a_plan_is_paid_with_the_credit() {
    let (_s, url) = panel(false);
    let e = enter(&url, "ana", "senha-boa", None).unwrap_or_else(|p| panic!("{p:?}"));
    let plans = e.plans.unwrap();
    assert_eq!(plans.sale.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Plus", "Pro"], "only what credit pays for");
    assert_eq!((plans.sale[0].price, plans.sale[0].lasts), (500_000, Lasts::Months(1)));
    assert!(plans.mine.is_empty());
    let buy = |id| subscribe(&url, &e.session, id, &e.credit.coin);
    assert_eq!(buy(3), Err(Problem::NoCredit));
    assert_eq!(buy(9), Err(Problem::PlanClosed));
    assert_eq!(buy(5), Err(Problem::Unsure), "it may have worked");
    let mine = buy(2).unwrap().unwrap().mine;
    assert_eq!((mine[0].name.as_str(), mine[0].used, mine[0].days()), ("Plus", 100_000, 30));
}
