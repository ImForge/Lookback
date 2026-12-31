//! Signing in with the browser.
//!
//! Google and Microsoft send the browser back to an address on this PC, where
//! Lookback listens for a moment. The address holds a code, which only works
//! together with a secret that never left Lookback (this is called PKCE). So
//! nobody who sees the code can use it.

use std::{
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    thread,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use lookback_config::Cloud;
use percent_encoding::percent_decode_str;
use sha2::{Digest, Sha256};

use crate::{
    Error, Result, Service,
    account::{check_token, strange},
    google,
    http::{Http, query},
};

/// How long people have to sign in.
const PATIENCE: Duration = Duration::from_secs(600);

/// Lets the person sign in, and returns the key to keep.
///
/// `open` shows a web page in the browser. This waits until the person is done,
/// or until `go_on` says false.
pub fn sign_in(
    service: &Service,
    open: impl FnOnce(&str) -> std::result::Result<(), String>,
    go_on: impl Fn() -> bool,
) -> Result<String> {
    // Only programs on this PC can reach this address.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(local)?;
    listener.set_nonblocking(true).map_err(local)?;
    let port = listener.local_addr().map_err(local)?.port();
    // Microsoft only accepts the name here, and Google prefers the number.
    let back = match service.cloud {
        Cloud::GoogleDrive => format!("http://127.0.0.1:{port}"),
        Cloud::OneDrive => format!("http://localhost:{port}"),
    };
    let secret = random()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(&secret));
    // Tells our own sign-in from one that somebody else started.
    let state = random()?;
    let page = query(&[
        ("client_id", &service.id),
        ("redirect_uri", &back),
        ("response_type", "code"),
        ("scope", service.scope()),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("prompt", "select_account"),
    ]);
    open(&format!("{}?{page}", service.addresses.sign_in)).map_err(Error::Refused)?;

    let code = wait_for_code(&listener, &state, go_on)?;
    let mut fields = vec![
        ("client_id", service.id.as_str()),
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("code_verifier", &secret),
        ("redirect_uri", &back),
    ];
    if let Some(secret) = &service.secret {
        fields.push(("client_secret", secret));
    }
    let answer = check_token(Http::new().form(&service.addresses.token, &fields)?)?;
    // Google lets people leave out a permission and still sign in.
    let given = answer["scope"].as_str().unwrap_or_default();
    if service.cloud == Cloud::GoogleDrive && !given.split(' ').any(|s| s == google::SCOPE) {
        let text = "Google did not get your permission to save files. Sign in again, and leave \
                    the box for Google Drive ticked.";
        return Err(Error::Refused(text.to_owned()));
    }
    let key = answer["refresh_token"].as_str();
    Ok(key.ok_or_else(strange)?.to_owned())
}

fn local(error: impl std::fmt::Display) -> Error {
    Error::Refused(format!("Lookback could not wait for the browser: {error}"))
}

/// 43 characters that nobody can guess.
fn random() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(local)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn wait_for_code(listener: &TcpListener, state: &str, go_on: impl Fn() -> bool) -> Result<String> {
    let start = Instant::now();
    while go_on() && start.elapsed() < PATIENCE {
        match listener.accept() {
            Ok((browser, _)) => match answer(browser, state) {
                Some(result) => return result,
                // Browsers also ask for an icon, or connect without asking.
                None => continue,
            },
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
            }
            Err(error) => return Err(local(error)),
        }
    }
    Err(Error::Stopped)
}

/// Reads what the browser brings. `None` if it is something else.
fn answer(mut browser: TcpStream, state: &str) -> Option<Result<String>> {
    browser.set_nonblocking(false).ok()?;
    let patience = Some(Duration::from_secs(2));
    browser.set_read_timeout(patience).ok()?;
    browser.set_write_timeout(patience).ok()?;
    let mut lines = BufReader::new(browser.try_clone().ok()?.take(64 * 1024)).lines();
    let first = lines.next()?.ok()?;
    // Closing before everything is read would break the connection off.
    for line in lines {
        if line.ok()?.is_empty() {
            break;
        }
    }
    let result = read_request(&first, state);
    let (status, text) = match &result {
        None => ("404 Not Found", "There is nothing here."),
        Some(Ok(_)) => (
            "200 OK",
            "Almost done. You can close this page and go back to Lookback.",
        ),
        Some(Err(_)) => (
            "200 OK",
            "Lookback did not get your permission. You can close this page.",
        ),
    };
    let page = format!(
        "<!doctype html><meta charset=utf-8><title>Lookback</title><body style=\"font:18px \
         system-ui;background:#12151c;color:#e8ebf2;display:grid;place-items:center;height:90vh\">\
         <p>{text}"
    );
    // The code is used already if the browser does not wait for the page.
    let _ = write!(
        browser,
        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nCache-Control: \
         no-store\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
    result
}

/// Finds the code in a line such as `GET /?code=123&state=abc HTTP/1.1`.
fn read_request(line: &str, state: &str) -> Option<Result<String>> {
    let address = line.strip_prefix("GET /?")?.split(' ').next()?;
    let find = |wanted: &str| {
        let mut fields = address.split('&').filter_map(|field| field.split_once('='));
        let (_, value) = fields.find(|(name, _)| *name == wanted)?;
        let value = value.replace('+', " ");
        Some(percent_decode_str(&value).decode_utf8().ok()?.into_owned())
    };
    if find("state")? != state {
        return None;
    }
    if let Some(code) = find("code") {
        return Some(Ok(code));
    }
    Some(Err(match find("error")?.as_str() {
        "access_denied" => Error::Stopped,
        word => Error::Refused(find("error_description").unwrap_or_else(|| word.to_owned())),
    }))
}
