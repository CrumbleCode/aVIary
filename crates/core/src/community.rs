//! Comments, "works / does not work" votes and favourites. The service is in `community/`.
//!
//! Reading, voting and favourites need no account. For writing, the player signs in on the site of GitHub,
//! Discord or Fluxer; the browser hands a one-time code back through `aviary://login/<code>`, which
//! only works together with a secret that never left this program.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::config::write_json_atomic;
use crate::error::{Error, Result};

/// Where the service runs. `None`: aVIary shows no comments and no votes.
const SERVICE: Option<&str> = Some("https://aviary-community.aviary-mods.workers.dev");

const PROVIDERS: [&str; 3] = ["github", "discord", "fluxer"];
const MAX_ANSWER: u64 = 1 << 20;

/// Who is signed in, as shown in the app.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Me {
    pub name: String,
    pub provider: String,
    #[serde(default)]
    pub admin: bool,
}

/// The favourites of one mod, and when they were counted (ms).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FavoriteCount {
    pub count: u64,
    pub at: u64,
}

/// The favourites of all mods of the official list, and when they were counted (ms).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct FavoriteCounts {
    pub counts: BTreeMap<String, u64>,
    pub at: u64,
}

/// `community.json` in aVIary's data folder.
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    /// A random name for this copy of aVIary, so one player has one vote.
    #[serde(default)]
    voter: String,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    me: Option<Me>,
    /// This player's votes: mod, then build.
    #[serde(default)]
    votes: BTreeMap<String, BTreeMap<String, bool>>,
}

pub struct Community {
    url: String,
    file: PathBuf,
    client: reqwest::blocking::Client,
    /// The secret of the sign-in that is under way.
    verifier: Mutex<Option<String>>,
    /// Reading, changing and writing `community.json` is one step.
    saved: Mutex<()>,
}

fn secret() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

/// A test service on this computer may go without TLS, nothing else.
fn usable(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://127.0.0.1:")
}

fn id_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

impl Community {
    /// `None` when this version of aVIary has no service (`AVIARY_COMMUNITY_URL` names a test one).
    pub fn open(home: &std::path::Path) -> Option<Self> {
        let url = std::env::var("AVIARY_COMMUNITY_URL")
            .ok()
            .or_else(|| SERVICE.map(str::to_string))?;
        Self::at(&url, home)
    }

    pub(crate) fn at(url: &str, home: &std::path::Path) -> Option<Self> {
        let url = url.trim_end_matches('/').to_string();
        if !usable(&url) {
            return None;
        }
        let client = reqwest::blocking::Client::builder()
            .user_agent(concat!("aVIary/", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .build()
            .ok()?;
        Some(Self {
            url,
            file: home.join("community.json"),
            client,
            verifier: Mutex::new(None),
            saved: Mutex::new(()),
        })
    }

    fn load(&self) -> Saved {
        std::fs::read(&self.file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn change<T>(&self, f: impl FnOnce(&mut Saved) -> T) -> Result<T> {
        let _one = self.saved.lock().unwrap_or_else(|p| p.into_inner());
        let mut s = self.load();
        let out = f(&mut s);
        write_json_atomic(&self.file, &s)?;
        Ok(out)
    }

    fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<Value> {
        let token = self.load().token;
        let mut req = self.client.request(method, format!("{}{path}", self.url));
        if let Some(t) = &token {
            req = req.bearer_auth(t);
        }
        if let Some(b) = body {
            req = req
                .header("content-type", "application/json")
                .body(b.to_string());
        }
        let resp = req.send().map_err(|e| {
            Error::Community(if e.is_timeout() { "busy" } else { "offline" }.into())
        })?;
        let status = resp.status();
        let mut bytes = vec![];
        resp.take(MAX_ANSWER)
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Community("offline".into()))?;
        let answer: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if status.is_success() && !answer.is_null() {
            return Ok(answer);
        }
        // Signed out on the other side (expired, or removed there): forget it here as well.
        if status == reqwest::StatusCode::UNAUTHORIZED && token.is_some() {
            self.change(|s| {
                s.token = None;
                s.me = None;
            })?;
        }
        let kind = answer["error"].as_str().filter(|k| id_ok(k));
        Err(Error::Community(kind.unwrap_or("busy").into()))
    }

    pub fn me(&self) -> Option<Me> {
        self.load().me
    }

    /// The votes and newest comments of a mod, with this player's own votes as `my_votes`.
    pub fn read(&self, mod_id: &str, before: Option<u64>) -> Result<Value> {
        let page = before.map(|b| format!("?before={b}")).unwrap_or_default();
        let mut v = self.call(
            reqwest::Method::GET,
            &format!("/v1/mods/{}{page}", checked(mod_id)?),
            None,
        )?;
        v["my_votes"] = json!(self.load().votes.get(mod_id).cloned().unwrap_or_default());
        Ok(v)
    }

    pub fn write(
        &self,
        mod_id: &str,
        body: &str,
        build: Option<&str>,
        version: Option<&str>,
    ) -> Result<Value> {
        self.call(
            reqwest::Method::POST,
            &format!("/v1/mods/{}/comments", checked(mod_id)?),
            Some(json!({"body": body, "build": build, "version": version})),
        )
    }

    pub fn remove(&self, id: u64) -> Result<()> {
        self.call(reqwest::Method::DELETE, &format!("/v1/comments/{id}"), None)
            .map(drop)
    }

    pub fn report(&self, id: u64) -> Result<()> {
        self.call(
            reqwest::Method::POST,
            &format!("/v1/comments/{id}/report"),
            None,
        )
        .map(drop)
    }

    /// The random name of this copy of aVIary, made on first use.
    fn voter(&self) -> Result<String> {
        self.change(|s| {
            if s.voter.is_empty() {
                s.voter = secret();
            }
            s.voter.clone()
        })
    }

    /// Counts this copy of aVIary among the favourites of a mod, or not anymore. Gives the new number.
    pub fn favorite(&self, mod_id: &str, on: bool) -> Result<FavoriteCount> {
        let v = self.call(
            reqwest::Method::POST,
            &format!("/v1/mods/{}/favorite", checked(mod_id)?),
            Some(json!({"voter": self.voter()?, "on": on})),
        )?;
        serde_json::from_value(v).map_err(|_| Error::Community("busy".into()))
    }

    /// How many players have each mod among their favourites, up to ten minutes old.
    pub fn favorites(&self) -> Result<FavoriteCounts> {
        let v = self.call(reqwest::Method::GET, "/v1/favorites", None)?;
        serde_json::from_value(v).map_err(|_| Error::Community("busy".into()))
    }

    /// `works` `None` takes the vote back.
    pub fn vote(
        &self,
        mod_id: &str,
        build: &str,
        version: Option<&str>,
        works: Option<bool>,
    ) -> Result<()> {
        let voter = self.voter()?;
        self.call(
            reqwest::Method::POST,
            &format!("/v1/mods/{}/vote", checked(mod_id)?),
            Some(json!({"voter": voter, "build": build, "version": version, "works": works})),
        )?;
        self.change(|s| {
            let mine = s.votes.entry(mod_id.to_string()).or_default();
            match works {
                Some(w) => mine.insert(build.to_string(), w),
                None => mine.remove(build),
            };
            s.votes.retain(|_, b| !b.is_empty());
        })
    }

    /// The sites the service can sign players in with right now.
    pub fn providers(&self) -> Result<Vec<String>> {
        let v = self.call(reqwest::Method::GET, "/v1/providers", None)?;
        let all = v["providers"].as_array().cloned().unwrap_or_default();
        Ok(all
            .iter()
            .filter_map(|p| p.as_str())
            .filter(|p| PROVIDERS.contains(p))
            .map(str::to_string)
            .collect())
    }

    /// The page to open in the browser to sign in.
    pub fn login(&self, provider: &str) -> Result<String> {
        if !PROVIDERS.contains(&provider) {
            return Err(Error::Community("not_found".into()));
        }
        let v = secret();
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(v.as_bytes()));
        *self.verifier.lock().unwrap_or_else(|p| p.into_inner()) = Some(v);
        Ok(format!(
            "{}/login/{provider}?challenge={challenge}",
            self.url
        ))
    }

    /// The browser came back with a code. Without a sign-in started here it is refused.
    pub fn finish(&self, code: &str) -> Result<Me> {
        let taken = self
            .verifier
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        let Some(verifier) = taken.filter(|_| id_ok(code)) else {
            return Err(Error::Community("sign_in".into()));
        };
        let v = self.call(
            reqwest::Method::POST,
            "/v1/session",
            Some(json!({"code": code, "verifier": verifier})),
        )?;
        let me: Me =
            serde_json::from_value(v.clone()).map_err(|_| Error::Community("busy".into()))?;
        let token = v["token"]
            .as_str()
            .ok_or_else(|| Error::Community("busy".into()))?
            .to_string();
        self.change(|s| {
            s.token = Some(token);
            s.me = Some(me.clone());
        })?;
        Ok(me)
    }

    /// Signs out here in any case, also when the service cannot be reached.
    pub fn logout(&self) -> Result<()> {
        let _ = self.call(reqwest::Method::DELETE, "/v1/session", None);
        self.change(|s| {
            s.token = None;
            s.me = None;
        })
    }

    /// Removes the account and all its comments from the service.
    pub fn forget(&self) -> Result<()> {
        self.call(reqwest::Method::DELETE, "/v1/me", None)?;
        self.change(|s| {
            s.token = None;
            s.me = None;
        })
    }

    /// Comments a person has to decide about (moderators only).
    pub fn review(&self) -> Result<Value> {
        self.call(reqwest::Method::GET, "/v1/review", None)
    }

    pub fn decide(&self, id: u64, show: bool, ban: bool) -> Result<()> {
        self.call(
            reqwest::Method::POST,
            &format!("/v1/review/{id}"),
            Some(json!({"verdict": if show { "show" } else { "hide" }, "ban": ban})),
        )
        .map(drop)
    }
}

fn checked(mod_id: &str) -> Result<&str> {
    if id_ok(mod_id) {
        Ok(mod_id)
    } else {
        Err(Error::Community("not_found".into()))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Arc;

    /// Answers each request with the next canned answer and keeps what was asked.
    pub(crate) fn service(answers: Vec<(u16, &'static str)>) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(vec![]));
        let log = asked.clone();
        std::thread::spawn(move || {
            for (status, body) in answers {
                let (mut s, _) = l.accept().unwrap();
                let mut got = vec![];
                let mut buf = [0u8; 4096];
                loop {
                    let n = s.read(&mut buf).unwrap();
                    got.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&got).to_string();
                    let Some((head, rest)) = text.split_once("\r\n\r\n") else {
                        continue;
                    };
                    let len = head
                        .to_lowercase()
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length: ")?.parse::<usize>().ok())
                        .unwrap_or(0);
                    if rest.len() >= len {
                        log.lock().unwrap().push(text);
                        break;
                    }
                }
                write!(
                    s,
                    "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        (url, asked)
    }

    #[test]
    fn signs_in_only_when_it_asked_for_it() {
        let t = tempfile::tempdir().unwrap();
        let (url, asked) = service(vec![
            (
                200,
                r#"{"token":"tok","name":"octo","provider":"github","admin":false}"#,
            ),
            (401, r#"{"error":"sign_in"}"#),
        ]);
        let c = Community::at(&url, t.path()).unwrap();
        // A link from a web page, with no sign-in under way: nothing is even sent.
        assert!(matches!(c.finish("abc"), Err(Error::Community(k)) if k == "sign_in"));
        let page = c.login("github").unwrap();
        let verifier = c.verifier.lock().unwrap().clone().unwrap();
        assert!(page.ends_with(&URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))));
        assert!(!page.contains(&verifier));
        assert_eq!(c.finish("abc").unwrap().name, "octo");
        assert!(asked.lock().unwrap()[0].contains(&verifier));
        assert_eq!(c.me().unwrap().provider, "github");
        // Signed out over there: signed out here.
        assert!(c.write("eatme", "hi", None, None).is_err());
        assert!(asked.lock().unwrap()[1].contains("Bearer tok"));
        assert!(c.me().is_none());
        assert!(c.login("evil").is_err());
    }

    #[test]
    fn remembers_votes_and_keeps_one_voter() {
        let t = tempfile::tempdir().unwrap();
        let (url, asked) = service(vec![
            (200, r#"{"votes":{}}"#),
            (
                200,
                r#"{"votes":{"vodka":{"yes":1,"no":0}},"comments":[],"more":false}"#,
            ),
            (429, r#"{"error":"slow_down"}"#),
            (200, r#"{"votes":{}}"#),
        ]);
        let c = Community::at(&url, t.path()).unwrap();
        c.vote("eatme", "vodka", Some("1.0"), Some(true)).unwrap();
        assert_eq!(c.read("eatme", None).unwrap()["my_votes"]["vodka"], true);
        // Refused: the old vote stands.
        assert!(
            matches!(c.vote("eatme", "vodka", None, Some(false)), Err(Error::Community(k)) if k == "slow_down")
        );
        assert!(c.load().votes["eatme"]["vodka"]);
        c.vote("eatme", "vodka", None, None).unwrap();
        assert!(c.load().votes.is_empty());
        let voter = c.load().voter;
        assert!(
            asked
                .lock()
                .unwrap()
                .iter()
                .filter(|a| a.contains(&voter))
                .count()
                == 3
        );
        assert!(c.read("../me", None).is_err());
    }

    #[test]
    fn offers_only_sites_it_knows() {
        let t = tempfile::tempdir().unwrap();
        let (url, _) = service(vec![(200, r#"{"providers":["github","evil",3,"fluxer"]}"#)]);
        let c = Community::at(&url, t.path()).unwrap();
        assert_eq!(c.providers().unwrap(), ["github", "fluxer"]);
    }

    #[test]
    fn only_a_safe_address_is_used() {
        let t = tempfile::tempdir().unwrap();
        assert!(Community::at("http://example.com", t.path()).is_none());
        assert!(Community::at("https://example.com/", t.path()).is_some());
    }
}
