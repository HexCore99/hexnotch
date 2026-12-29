use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::atomic::{AtomicBool, Ordering},
};
use url::Url;

const LIST: &str = "https://www.googleapis.com/auth/calendar.calendarlist.readonly";
const EVENTS: &str = "https://www.googleapis.com/auth/calendar.events";
const TOKEN: &str = "https://oauth2.googleapis.com/token";
const CLIENT: &str = match option_env!("HEXNOTCH_GOOGLE_CLIENT_ID") {
    Some(s) => s,
    None => "",
};
pub fn configured() -> bool {
    CLIENT.ends_with(".apps.googleusercontent.com")
}

pub fn nonce() -> Result<String> {
    Ok(URL_SAFE_NO_PAD.encode(credentials::random().ok_or(Error::Local)?))
}

fn callback(line: &str, state: &str) -> Option<Result<String>> {
    let path = line.strip_prefix("GET /?")?.split_once(' ')?.0;
    let pairs =
        url::form_urlencoded::parse(path.as_bytes()).collect::<std::collections::HashMap<_, _>>();
    if pairs.get("state")? != state {
        return None;
    }
    Some(
        pairs
            .get("code")
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .ok_or(Error::Cancelled),
    )
}

pub struct Session {
    agent: ureq::Agent,
    access: String,
    expiry: Instant,
}
impl Default for Session {
    fn default() -> Self {
        Self {
            agent: crate::update::agent(Duration::from_secs(18), 0),
            access: String::new(),
            expiry: Instant::now(),
        }
    }
}
impl Session {
    fn token(&mut self, fields: &[(&str, &str)]) -> Result<Option<String>> {
        if !configured() {
            return Err(Error::Setup);
        }
        let mut form = fields.to_vec();
        form.push(("client_id", CLIENT));
        if let Some(secret) = option_env!("HEXNOTCH_GOOGLE_CLIENT_SECRET").filter(|s| !s.is_empty())
        {
            form.push(("client_secret", secret))
        }
        self.exchange(TOKEN, &form)
    }
    fn exchange(&mut self, url: &str, form: &[(&str, &str)]) -> Result<Option<String>> {
        let response = self
            .agent
            .post(url)
            .config()
            .http_status_as_error(false)
            .build()
            .send_form(form.iter().copied())
            .map_err(|_| Error::Offline)?;
        let body = decode(response).map_err(|e| match e {
            Error::Http(400 | 401 | 403) => Error::Auth,
            other => other,
        })?;
        self.accept(&body)
    }
    fn accept(&mut self, body: &Value) -> Result<Option<String>> {
        if let Some(scope) = body["scope"].as_str()
            && ![LIST, EVENTS]
                .iter()
                .all(|s| scope.split_whitespace().any(|v| v == *s))
        {
            return Err(Error::Auth);
        }
        self.access = body["access_token"].as_str().ok_or(Error::Auth)?.to_owned();
        self.expiry = Instant::now()
            + Duration::from_secs(
                body["expires_in"].as_u64().unwrap_or(3600).clamp(90, 86400) - 60,
            );
        Ok(body["refresh_token"].as_str().map(String::from))
    }
    pub fn authorize(
        &mut self,
        send: &async_channel::Sender<Update>,
        cancel: &AtomicBool,
    ) -> Result<Vec<u8>> {
        if !configured() {
            return Err(Error::Setup);
        }
        let (code, verifier, redirect) = Self::request_code(CLIENT, send, cancel)?;
        let refresh = self
            .token(&[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("code_verifier", &verifier),
                ("redirect_uri", &redirect),
            ])?
            .ok_or(Error::Auth)?;
        credentials::transform(refresh.as_bytes(), true).ok_or(Error::Local)
    }
    fn request_code(
        client: &str,
        send: &async_channel::Sender<Update>,
        cancel: &AtomicBool,
    ) -> Result<(String, String, String)> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|_| Error::Local)?;
        let redirect = format!(
            "http://{}/",
            listener.local_addr().map_err(|_| Error::Local)?
        );
        listener.set_nonblocking(true).map_err(|_| Error::Local)?;
        let verifier = nonce()?;
        let state = nonce()?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let mut url = Url::parse("https://accounts.google.com/o/oauth2/v2/auth").unwrap();
        url.query_pairs_mut().extend_pairs([
            ("client_id", client),
            ("redirect_uri", &redirect),
            ("response_type", "code"),
            ("scope", &format!("{LIST} {EVENTS}")),
            ("access_type", "offline"),
            ("prompt", "consent select_account"),
            ("state", &state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
        ]);
        send.try_send(Update::Browser(url.into()))
            .map_err(|_| Error::Cancelled)?;
        let start = Instant::now();
        let code = loop {
            if start.elapsed() > Duration::from_secs(180)
                || cancel.load(Ordering::Relaxed)
                || send.is_closed()
            {
                return Err(Error::Cancelled);
            }
            match listener.accept() {
                Ok((mut stream, _)) => {
                    if stream.set_nonblocking(false).is_err() {
                        continue;
                    }
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut line = String::new();
                    let Ok(_) = BufReader::new((&stream).take(8192)).read_line(&mut line) else {
                        continue;
                    };
                    let Some(result) = callback(&line, &state) else {
                        continue;
                    };
                    let _=stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\nConnection: close\r\n\r\nReturn to HexNotch to check your Google Calendar connection. You can close this tab.");
                    break result?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(100))
                }
                _ => return Err(Error::Local),
            }
        };
        Ok((code, verifier, redirect))
    }
    pub fn refresh(&mut self, encrypted: &[u8]) -> Result<Option<Vec<u8>>> {
        if self.expiry > Instant::now() {
            return Ok(None);
        }
        let token = credentials::transform(encrypted, false).ok_or(Error::Auth)?;
        self.token(&[
            ("grant_type", "refresh_token"),
            (
                "refresh_token",
                std::str::from_utf8(&token).map_err(|_| Error::Auth)?,
            ),
        ])?
        .map(|v| credentials::transform(v.as_bytes(), true).ok_or(Error::Local))
        .transpose()
    }
}

fn decode(mut response: ureq::http::Response<ureq::Body>) -> Result<Value> {
    let status = response.status().as_u16();
    if status == 204 {
        return Ok(Value::Null);
    }
    let data = response
        .body_mut()
        .with_config()
        .limit(32 * 1024 * 1024)
        .read_to_vec()
        .map_err(|_| Error::Offline)?;
    if status == 403 && String::from_utf8_lossy(&data).contains("LimitExceeded") {
        return Err(Error::Offline);
    }
    if !(200..300).contains(&status) {
        return Err(Error::Http(status));
    }
    serde_json::from_slice(&data).map_err(|_| Error::Offline)
}

pub trait Api {
    fn call(
        &mut self,
        method: &str,
        path: &[&str],
        query: &[(&str, &str)],
        body: &Value,
        etag: &str,
    ) -> Result<Value>;
    fn get(&mut self, cal: &str, id: &str) -> Result<Value> {
        self.call(
            "GET",
            &["calendars", cal, "events", id],
            &[],
            &Value::Null,
            "",
        )
    }
    fn list(&mut self, path: &[&str], query: &[(&str, &str)]) -> Result<Vec<Value>> {
        let mut rows = vec![];
        let mut page = String::new();
        loop {
            let mut params = query.to_vec();
            if !page.is_empty() {
                params.push(("pageToken", &page))
            }
            let v = self.call("GET", path, &params, &Value::Null, "")?;
            if let Some(items) = v["items"].as_array() {
                rows.extend(items.iter().cloned())
            }
            let Some(next) = v["nextPageToken"].as_str().filter(|s| !s.is_empty()) else {
                return Ok(rows);
            };
            if next == page {
                return Err(Error::Offline);
            }
            page = next.to_owned();
        }
    }
    fn calendars(&mut self) -> Result<Vec<Calendar>> {
        self.list(
            &["users", "me", "calendarList"],
            &[("minAccessRole", "reader"), ("showHidden", "true")],
        )?
        .into_iter()
        .map(|v| serde_json::from_value(v).map_err(|_| Error::Offline))
        .collect()
    }
}
impl Api for Session {
    fn call(
        &mut self,
        method: &str,
        path: &[&str],
        query: &[(&str, &str)],
        body: &Value,
        etag: &str,
    ) -> Result<Value> {
        let mut url = Url::parse("https://www.googleapis.com/calendar/v3").unwrap();
        url.path_segments_mut().unwrap().extend(path);
        url.query_pairs_mut().extend_pairs(query);
        self.request(method, &url, body, etag)
    }
}
impl Session {
    fn request(&self, method: &str, url: &Url, body: &Value, etag: &str) -> Result<Value> {
        let request = match method {
            "GET" => self.agent.get(url.as_str()).force_send_body(),
            "DELETE" => self.agent.delete(url.as_str()).force_send_body(),
            "PATCH" => self.agent.patch(url.as_str()),
            "POST" => self.agent.post(url.as_str()),
            _ => return Err(Error::Local),
        };
        let mut request = request
            .config()
            .http_status_as_error(false)
            .build()
            .header("Authorization", format!("Bearer {}", self.access));
        if !etag.is_empty() {
            request = request.header("If-Match", etag)
        }
        let result = if body.is_null() {
            request.send_empty()
        } else {
            request
                .header("Content-Type", "application/json")
                .send(body.to_string())
        };
        decode(result.map_err(|_| Error::Offline)?)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loopback_binds_state_and_denial() {
        assert!(callback("GET /?state=wrong&code=abc HTTP/1.1", "xyz").is_none());
        assert!(matches!(
            callback("GET /?state=xyz&error=access_denied HTTP/1.1", "xyz"),
            Some(Err(Error::Cancelled))
        ));
        assert_eq!(
            callback("GET /?state=xyz&code=a%2Bb HTTP/1.1", "xyz")
                .unwrap()
                .unwrap(),
            "a+b"
        );
        assert_eq!(nonce().unwrap().len(), 43);
    }
    #[test]
    fn requires_both_grants() {
        let mut session = Session::default();
        assert!(
            session
                .accept(&json!({"scope":LIST,"access_token":"x"}))
                .is_err()
        );
        assert_eq!(session.accept(&json!({"scope":format!("{EVENTS} {LIST}"),"access_token":"x","refresh_token":"r"})).unwrap().unwrap(),"r");
    }

    #[test]
    fn browser_callback_completes_pkce_on_loopback() {
        let (tx, rx) = async_channel::unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let waiter = std::thread::spawn(move || Session::request_code("test", &tx, &flag));
        let Update::Browser(url) = rx.recv_blocking().unwrap() else {
            panic!("expected browser")
        };
        let url = Url::parse(&url).unwrap();
        let pairs = url
            .query_pairs()
            .collect::<std::collections::HashMap<_, _>>();
        let redirect = Url::parse(&pairs["redirect_uri"]).unwrap();
        assert_eq!(redirect.host_str(), Some("127.0.0.1"));
        let mut sock =
            std::net::TcpStream::connect(("127.0.0.1", redirect.port().unwrap())).unwrap();
        sock.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
        write!(
            sock,
            "GET /?code=demo&state={} HTTP/1.1\r\nHost: localhost\r\n\r\n",
            pairs["state"]
        )
        .unwrap();
        let mut response = String::new();
        sock.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 200"));
        let (code, verifier, callback) = waiter.join().unwrap().unwrap();
        assert_eq!(code, "demo");
        assert_eq!(pairs["redirect_uri"], callback);
        assert_eq!(
            pairs["code_challenge"],
            URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
        );
        cancel.store(true, Ordering::Relaxed);
        let (tx, _rx) = async_channel::unbounded();
        assert_eq!(
            Session::request_code("test", &tx, &cancel).unwrap_err(),
            Error::Cancelled
        );
    }

    #[test]
    fn local_service_exercises_wire_format_and_revoked_access() {
        let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = Url::parse(&format!("http://{}/events", server.local_addr().unwrap())).unwrap();
        let responder = std::thread::spawn(move || {
            for (method, status, reply) in [
                (
                    "POST",
                    "200 OK",
                    r#"{"access_token":"demo","refresh_token":"keep"}"#,
                ),
                ("GET", "200 OK", r#"{"items":[]}"#),
                ("POST", "200 OK", r#"{"id":"created"}"#),
                ("PATCH", "412 Precondition Failed", "{}"),
                ("DELETE", "204 No Content", ""),
                ("POST", "400 Bad Request", r#"{"error":"invalid_grant"}"#),
            ] {
                let (mut stream, _) = server.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut headers = String::new();
                while !headers.ends_with("\r\n\r\n") {
                    assert_ne!(reader.read_line(&mut headers).unwrap(), 0);
                }
                assert!(headers.starts_with(method));
                let headers = headers.to_ascii_lowercase();
                let len = headers
                    .lines()
                    .find_map(|s| s.strip_prefix("content-length: "))
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(0);
                let mut data = vec![0; len];
                reader.read_exact(&mut data).unwrap();
                if headers.contains("application/x-www-form-urlencoded") {
                    assert_eq!(data, b"grant_type=refresh_token");
                } else {
                    assert!(headers.contains("authorization: bearer demo"));
                    if method == "PATCH" || method == "DELETE" {
                        assert!(headers.contains("if-match: v1"))
                    }
                    if method == "POST" || method == "PATCH" {
                        assert_eq!(
                            serde_json::from_slice::<Value>(&data).unwrap()["summary"],
                            "Meeting"
                        )
                    }
                }
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                )
                .unwrap();
            }
        });
        let mut session = Session {
            agent: ureq::Agent::config_builder()
                .proxy(None)
                .timeout_global(Some(Duration::from_secs(4)))
                .build()
                .into(),
            ..Default::default()
        };
        let form = [("grant_type", "refresh_token")];
        assert_eq!(
            session.exchange(url.as_str(), &form).unwrap().unwrap(),
            "keep"
        );
        assert_eq!(
            session.request("GET", &url, &Value::Null, "").unwrap()["items"],
            json!([])
        );
        let event = json!({"summary":"Meeting"});
        assert_eq!(
            session.request("POST", &url, &event, "").unwrap()["id"],
            "created"
        );
        assert_eq!(
            session.request("PATCH", &url, &event, "v1").unwrap_err(),
            Error::Http(412)
        );
        assert!(
            session
                .request("DELETE", &url, &Value::Null, "v1")
                .unwrap()
                .is_null()
        );
        assert_eq!(
            session.exchange(url.as_str(), &form).unwrap_err(),
            Error::Auth
        );
        responder.join().unwrap();
    }
}
