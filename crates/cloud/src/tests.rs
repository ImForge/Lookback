//! Uploads to a small server on this PC that behaves like Google Drive and
//! OneDrive, also when things go wrong.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Cursor, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use lookback_config::Cloud;
use percent_encoding::percent_decode_str;
use serde_json::{Value, json};

use crate::{Account, Error, Keep, Service, hash::fingerprint, sign_in};

/// What the server has, and how it should misbehave.
#[derive(Default)]
struct State {
    /// Files and folders: their id, and what the service tells about them.
    files: Vec<Value>,
    /// Bytes that arrived for each running upload, with name, folder and size.
    uploads: HashMap<String, (Vec<u8>, String, String, usize)>,
    /// All requests, such as `PUT /session/1`.
    asked: Vec<String>,
    /// Breaks the connection off after these pieces, before the answer.
    break_after: Vec<usize>,
    /// Pieces so far.
    pieces: usize,
    /// Takes only half of these pieces.
    half: Vec<usize>,
    /// Answers every piece with this.
    piece_error: Option<(u16, Value)>,
    damage: bool,
    key_is_wrong: bool,
    /// Passes that have ended.
    ended: Vec<String>,
    passes: usize,
    scope: &'static str,
}

struct Server {
    address: String,
    cloud: Cloud,
    state: Arc<Mutex<State>>,
}

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl Server {
    fn new(cloud: Cloud) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(State {
            scope: "https://www.googleapis.com/auth/drive.file",
            ..State::default()
        }));
        let server = Self {
            address: address.clone(),
            cloud,
            state: state.clone(),
        };
        thread::spawn(move || {
            for browser in listener.incoming() {
                let mut stream = browser.unwrap();
                let Some(request) = read(&stream) else {
                    continue;
                };
                let answer = state.lock().unwrap().answer(cloud, &address, &request);
                if let Some((status, headers, body)) = answer {
                    let body = if body.is_null() {
                        String::new()
                    } else {
                        body.to_string()
                    };
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
                        body.len()
                    );
                }
            }
        });
        server
    }

    fn service(&self) -> Service {
        let mut service = Service::new(self.cloud, "lookback", Some("not so secret"));
        service.addresses.token = format!("{}/token", self.address);
        service.addresses.files = self.address.clone();
        service.wait = Duration::from_millis(1);
        service
    }

    fn account(&self) -> (Account, Kept) {
        let kept = Kept(Arc::new(Mutex::new(Some("key 0".to_owned()))));
        (Account::new(self.service(), kept.clone()), kept)
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// Names and contents, without folders.
    fn clips(&self) -> Vec<(String, Vec<u8>)> {
        let state = self.state();
        let clips = state.files.iter().filter(|file| file["bytes"].is_array());
        clips
            .map(|file| {
                let bytes = file["bytes"].as_array().unwrap().iter();
                let bytes = bytes.map(|b| b.as_u64().unwrap() as u8).collect();
                (file["name"].as_str().unwrap().to_owned(), bytes)
            })
            .collect()
    }
}

fn read(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut words = line.split(' ');
    let (method, address) = (words.next()?.to_owned(), words.next()?.to_owned());
    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let Some((name, value)) = line.trim().split_once(": ") else {
            break;
        };
        headers.insert(name.to_lowercase(), value.to_owned());
    }
    let length = headers
        .get("content-length")
        .map_or(0, |n| n.parse().unwrap());
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    let (path, query) = address.split_once('?').unwrap_or((&address, ""));
    Some(Request {
        method,
        path: decode(path),
        query: fields(query),
        headers,
        body,
    })
}

fn decode(text: &str) -> String {
    percent_decode_str(text).decode_utf8().unwrap().into_owned()
}

fn fields(text: &str) -> HashMap<String, String> {
    let fields = text.split('&').filter_map(|field| field.split_once('='));
    fields.map(|(k, v)| (k.to_owned(), decode(v))).collect()
}

type Answer = Option<(u16, String, Value)>;

impl State {
    fn answer(&mut self, cloud: Cloud, address: &str, request: &Request) -> Answer {
        let Request { method, path, .. } = request;
        self.asked.push(format!("{method} {path}"));
        let good = |body: Value| Some((200, String::new(), body));
        if path == "/token" {
            let form = fields(std::str::from_utf8(&request.body).unwrap());
            assert_eq!(form["client_id"], "lookback");
            assert_eq!(form["client_secret"], "not so secret");
            if self.key_is_wrong {
                return Some((400, String::new(), json!({ "error": "invalid_grant" })));
            }
            if form["grant_type"] == "authorization_code" {
                assert_eq!(form["code"], "a/code");
                assert!(form["code_verifier"].len() >= 43);
                return good(json!({ "access_token": "x", "refresh_token": "new key",
                                    "scope": self.scope }));
            }
            assert_eq!(form["refresh_token"], format!("key {}", self.passes));
            self.passes += 1;
            return good(json!({ "access_token": format!("pass {}", self.passes),
                                "expires_in": 3600,
                                "refresh_token": format!("key {}", self.passes) }));
        }
        if let Some(id) = path.strip_prefix("/session/") {
            assert!(!request.headers.contains_key("authorization"));
            return self.piece(cloud, id, request);
        }
        let pass = request.headers["authorization"].strip_prefix("Bearer ");
        if self.ended.contains(&pass.unwrap().to_owned()) {
            return Some((401, String::new(), Value::Null));
        }
        let about: Value = serde_json::from_slice(&request.body).unwrap_or_default();
        if method == "DELETE" {
            let id = path.rsplit('/').next().unwrap();
            self.files.retain(|file| file["id"] != id);
            return Some((204, String::new(), Value::Null));
        }
        match cloud {
            Cloud::GoogleDrive if path == "/upload/drive/v3/files" => {
                let size = request.headers["x-upload-content-length"].parse().unwrap();
                let id = self.start(&about["name"], &about["parents"][0], size);
                Some((
                    200,
                    format!("Location: {address}/session/{id}\r\n"),
                    Value::Null,
                ))
            }
            Cloud::GoogleDrive if method == "POST" => {
                let mut folder = about;
                folder["id"] = format!("folder{}", self.files.len()).into();
                folder["webViewLink"] = "https://drive/folder".into();
                self.files.push(folder.clone());
                good(folder)
            }
            Cloud::GoogleDrive => {
                let q = &request.query["q"];
                assert!(q.ends_with(" and trashed = false"));
                let matches = |file: &&Value| {
                    let name = file["name"].as_str().unwrap().replace('\'', r"\'");
                    let parent = file["parents"][0].as_str().unwrap_or_default();
                    let marked = file["appProperties"]["lookback"] == "clips";
                    (q.contains("appProperties has") && marked)
                        || (q.contains(&format!("name = '{name}'"))
                            && q.contains(&format!("'{parent}' in parents")))
                };
                let found: Vec<_> = self.files.iter().filter(matches).collect();
                good(json!({ "files": found }))
            }
            Cloud::OneDrive => {
                let rest = path.strip_prefix("/v1.0/me/drive/special/approot").unwrap();
                if rest.is_empty() {
                    return good(json!({ "webUrl": "https://onedrive/folder" }));
                }
                let rest = rest.strip_prefix(":/").unwrap();
                if let Some(place) = rest.strip_suffix(":/createUploadSession") {
                    assert!(about["item"].get("fileSize").is_none());
                    let (folder, name) = place.split_once('/').unwrap();
                    let id = self.start(&name.into(), &folder.into(), 0);
                    return good(json!({ "uploadUrl": format!("{address}/session/{id}") }));
                }
                let (folder, name) = rest.split_once('/').unwrap();
                let same = |f: &&Value| f["name"] == name && f["parents"][0] == folder;
                match self.files.iter().find(same) {
                    Some(file) => good(file.clone()),
                    None => Some((404, String::new(), json!({}))),
                }
            }
        }
    }

    fn start(&mut self, name: &Value, folder: &Value, size: usize) -> String {
        let id = format!("s{}", self.asked.len());
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        let upload = (Vec::new(), text(name), text(folder), size);
        self.uploads.insert(id.clone(), upload);
        id
    }

    fn piece(&mut self, cloud: Cloud, id: &str, request: &Request) -> Answer {
        let gone = Some((404, String::new(), json!({})));
        let Some((bytes, name, folder, size)) = self.uploads.get_mut(id) else {
            return gone;
        };
        let mut lost = false;
        if !request.body.is_empty() {
            self.pieces += 1;
            if let Some((status, body)) = &self.piece_error {
                return Some((*status, String::new(), body.clone()));
            }
            let range = request.headers["content-range"]
                .strip_prefix("bytes ")
                .unwrap();
            let (range, total) = range.split_once('/').unwrap();
            *size = total.parse().unwrap();
            let (first, last) = range.split_once('-').unwrap();
            assert_eq!(first.parse::<usize>().unwrap(), bytes.len(), "no gaps");
            let last = last.parse::<usize>().unwrap();
            assert_eq!(last + 1 - bytes.len(), request.body.len());
            let taken = match self.half.contains(&self.pieces) {
                true => request.body.len() / 2,
                false => request.body.len(),
            };
            bytes.extend(&request.body[..taken]);
            lost = self.break_after.contains(&self.pieces);
        }
        let answer = if *size > 0 && bytes.len() == *size {
            if self.damage {
                bytes[0] ^= 1;
            }
            let (size, hash) = fingerprint(cloud, &mut bytes.as_slice()).unwrap();
            let file = match cloud {
                Cloud::GoogleDrive => json!({ "size": size.to_string(), "sha256Checksum": hash,
                                              "webViewLink": "https://drive/clip" }),
                Cloud::OneDrive => json!({ "size": size, "webUrl": "https://onedrive/clip",
                                           "file": { "hashes": { "quickXorHash": hash } } }),
            };
            let mut file = file;
            file["id"] = format!("file{}", self.files.len()).into();
            file["name"] = name.clone().into();
            file["parents"] = json!([folder.clone()]);
            file["bytes"] = json!(bytes.clone());
            self.files.push(file.clone());
            // OneDrive forgets the upload once it is complete.
            self.uploads.remove(id);
            Some((201, String::new(), file))
        } else {
            match cloud {
                Cloud::GoogleDrive if bytes.is_empty() => Some((308, String::new(), Value::Null)),
                Cloud::GoogleDrive => {
                    let range = format!("Range: bytes=0-{}\r\n", bytes.len() - 1);
                    Some((308, range, Value::Null))
                }
                Cloud::OneDrive => {
                    let next = json!({ "nextExpectedRanges": [format!("{}-", bytes.len())] });
                    let status = if request.method == "GET" { 200 } else { 202 };
                    Some((status, String::new(), next))
                }
            }
        };
        if lost { None } else { answer }
    }
}

#[derive(Clone)]
struct Kept(Arc<Mutex<Option<String>>>);

impl Keep for Kept {
    fn load(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }
    fn renew(&self, old: &str, new: &str) {
        let mut key = self.0.lock().unwrap();
        assert_eq!(key.as_deref(), Some(old));
        *key = Some(new.to_owned());
    }
    fn forget(&self, _: &str) {
        *self.0.lock().unwrap() = None;
    }
}

/// Three pieces and a bit.
fn clip() -> Vec<u8> {
    (0..53).collect()
}

const GAME: &str = "Baldur's Gate 3";
const NAME: &str = "2026-12-31 #1 & 100%.mp4";

fn upload(account: &mut Account) -> crate::Result<crate::Uploaded> {
    account.upload(&mut Cursor::new(clip()), GAME, NAME, &mut None, &mut |_| {
        true
    })
}

#[test]
fn a_clip_arrives_in_the_folder_of_its_game() {
    for cloud in Cloud::ALL {
        let server = Server::new(cloud);
        let (mut account, kept) = server.account();
        let mut parts = Vec::new();
        let done = account
            .upload(&mut Cursor::new(clip()), GAME, NAME, &mut None, &mut |p| {
                parts.push(p);
                true
            })
            .unwrap();
        assert!(done.link.unwrap().ends_with("/clip"));
        assert!(done.folder.ends_with("/folder"));
        assert_eq!(server.clips(), [(NAME.to_owned(), clip())]);
        assert_eq!(parts.len(), 4, "{parts:?}");
        assert!(parts.is_sorted());
        assert_eq!(kept.load().as_deref(), Some("key 1"), "the new key is kept");

        // The same clip once more changes nothing, and folders are used again.
        let files = server.state().files.len();
        upload(&mut account).unwrap();
        assert_eq!(server.state().files.len(), files);
        account
            .upload(
                &mut Cursor::new([1, 2]),
                GAME,
                "b.mp4",
                &mut None,
                &mut |_| true,
            )
            .unwrap();
        assert_eq!(server.state().files.len(), files + 1);
    }
}

#[test]
fn a_bad_connection_loses_nothing() {
    for cloud in Cloud::ALL {
        let server = Server::new(cloud);
        server.state().break_after = vec![1, 3];
        server.state().half = vec![2];
        let (mut account, _) = server.account();
        upload(&mut account).unwrap();
        assert_eq!(server.clips(), [(NAME.to_owned(), clip())], "{cloud:?}");
    }
}

#[test]
fn a_clip_is_there_once_when_the_last_answer_is_lost() {
    for cloud in Cloud::ALL {
        let server = Server::new(cloud);
        server.state().break_after = vec![4];
        let (mut account, _) = server.account();
        assert!(matches!(upload(&mut account), Err(Error::Unreachable(_))));
        upload(&mut account).unwrap();
        assert_eq!(server.clips().len(), 1, "{cloud:?}");
    }
}

#[test]
fn a_stopped_upload_goes_on_where_it_was() {
    for cloud in Cloud::ALL {
        let server = Server::new(cloud);
        let (mut account, _) = server.account();
        let mut unfinished = None;
        let mut file = Cursor::new(clip());
        let stopped = account.upload(&mut file, GAME, NAME, &mut unfinished, &mut |p| p < 0.5);
        assert_eq!(stopped, Err(Error::Stopped));
        assert_eq!(server.state().pieces, 2);
        account
            .upload(&mut file, GAME, NAME, &mut unfinished, &mut |_| true)
            .unwrap();
        assert_eq!(server.state().pieces, 4);
        assert_eq!(unfinished, None);
        assert_eq!(server.clips(), [(NAME.to_owned(), clip())]);
    }
}

#[test]
fn a_damaged_copy_does_not_count() {
    for cloud in Cloud::ALL {
        let server = Server::new(cloud);
        server.state().damage = true;
        let (mut account, _) = server.account();
        assert!(matches!(upload(&mut account), Err(Error::Unreachable(_))));
        assert!(server.clips().is_empty(), "it is removed");
    }
}

#[test]
fn problems_are_told_apart() {
    let google =
        |reason: &str| json!({ "error": { "message": "No", "errors": [{ "reason": reason }] } });
    let busy = Error::Unreachable("error 503".into());
    let full = json!({ "error": { "code": "quotaLimitReached" } });
    for (cloud, status, body, expected) in [
        (
            Cloud::GoogleDrive,
            403,
            google("storageQuotaExceeded"),
            Error::Full,
        ),
        (Cloud::OneDrive, 507, Value::Null, Error::Full),
        (Cloud::OneDrive, 403, full, Error::Full),
        (Cloud::OneDrive, 503, Value::Null, busy),
        (
            Cloud::GoogleDrive,
            403,
            google("other"),
            Error::Refused("No (error 403)".into()),
        ),
    ] {
        let server = Server::new(cloud);
        server.state().piece_error = Some((status, body));
        let (mut account, kept) = server.account();
        assert_eq!(upload(&mut account), Err(expected));
        assert!(kept.load().is_some());
    }
}

#[test]
fn a_pass_that_ended_early_is_replaced() {
    let server = Server::new(Cloud::OneDrive);
    server.state().ended = vec!["pass 1".to_owned()];
    let (mut account, _) = server.account();
    upload(&mut account).unwrap();
    assert_eq!(server.state().passes, 2);
}

#[test]
fn a_key_that_does_not_work_is_forgotten() {
    let server = Server::new(Cloud::GoogleDrive);
    server.state().key_is_wrong = true;
    let (mut account, kept) = server.account();
    assert_eq!(upload(&mut account), Err(Error::SignInNeeded));
    assert_eq!(kept.load(), None);
    assert!(!account.is_signed_in());
}

#[test]
fn a_dead_connection_is_not_a_reason_to_sign_in_again() {
    let server = Server::new(Cloud::GoogleDrive);
    let mut service = server.service();
    let unused = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    service.addresses.token = format!("http://{unused}/token");
    let kept = Kept(Arc::new(Mutex::new(Some("key 0".to_owned()))));
    let mut account = Account::new(service, kept.clone());
    assert!(matches!(upload(&mut account), Err(Error::Unreachable(_))));
    assert!(kept.load().is_some());
}

/// Does what the browser does: goes back to Lookback with what `answer` makes
/// of the state. Returns the page.
fn browse(page: &str, answer: impl Fn(&str) -> String) -> Vec<String> {
    let fields = fields(page.split_once('?').unwrap().1);
    assert_eq!(fields["code_challenge_method"], "S256");
    let back = fields["redirect_uri"].replace("localhost", "127.0.0.1");
    let place = back.strip_prefix("http://").unwrap().to_owned();
    let answer = answer(&fields["state"]);
    let requests = [
        "/favicon.ico".to_owned(),
        "/?code=evil&state=wrong".into(),
        answer,
    ];
    let ask = |path: String| {
        let mut stream = TcpStream::connect(&place).unwrap();
        write!(stream, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut page = String::new();
        stream.read_to_string(&mut page).unwrap();
        page
    };
    requests.map(ask).into()
}

fn try_sign_in(
    server: &Server,
    answer: fn(&str) -> String,
) -> (crate::Result<String>, Vec<String>) {
    let (send, pages) = std::sync::mpsc::channel();
    let open = |page: &str| {
        let page = page.to_owned();
        thread::spawn(move || send.send(browse(&page, answer)));
        Ok(())
    };
    let result = sign_in(&server.service(), open, || true);
    (result, pages.recv().unwrap())
}

#[test]
fn signing_in_gives_a_key() {
    for cloud in Cloud::ALL {
        let server = Server::new(cloud);
        let (key, pages) = try_sign_in(&server, |state| format!("/?state={state}&code=a%2Fcode"));
        assert_eq!(key.unwrap(), "new key");
        assert!(pages[0].starts_with("HTTP/1.1 404"));
        assert!(pages[1].starts_with("HTTP/1.1 404"), "not our sign-in");
        assert!(pages[2].contains("close this page"));
    }
}

#[test]
fn signing_in_can_be_refused() {
    let server = Server::new(Cloud::GoogleDrive);
    let refuse = |state: &str| format!("/?error=access_denied&state={state}");
    assert_eq!(try_sign_in(&server, refuse).0, Err(Error::Stopped));
    server.state().scope = "openid";
    let result = try_sign_in(&server, |state| format!("/?state={state}&code=a%2Fcode"));
    assert!(matches!(result.0, Err(Error::Refused(text)) if text.contains("ticked")));
    let stopped = sign_in(&server.service(), |_| Ok(()), || false);
    assert_eq!(stopped, Err(Error::Stopped));
}

/// Run it with `cargo test -p lookback-cloud -- --ignored`. It needs Windows,
/// because only there Lookback uses encrypted connections.
#[test]
#[ignore = "uses the internet"]
fn google_and_microsoft_answer() {
    for cloud in Cloud::ALL {
        let kept = Kept(Arc::new(Mutex::new(Some("no key".to_owned()))));
        let mut account = Account::new(Service::new(cloud, "nobody", None), kept);
        let result = upload(&mut account);
        // Google looks at the program first, and Microsoft at the key. Both
        // are wrong here, and each service says so.
        let answered = match cloud {
            Cloud::GoogleDrive => matches!(result, Err(Error::Refused(_))),
            Cloud::OneDrive => result == Err(Error::SignInNeeded),
        };
        assert!(answered, "{cloud:?}: {result:?}");
    }
}
