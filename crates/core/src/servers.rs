//! The public servers of AmericasM (<https://americasm.tech>), a multiplayer apart from aVIary: its
//! list, read only while the player looks at it, and the link that opens one server in the AmericasM
//! already on this PC. aVIary neither brings nor downloads that program.
//!
//! What a server says of itself is written by whoever runs it: it is shortened, cleaned and shown
//! as plain text, and only an id of the exact shape goes into the link.

use std::collections::HashSet;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::error::{Error, IoContext, Result};

/// The website of AmericasM, where a player gets it.
pub const SITE: &str = "https://americasm.tech";
const LIST: &str = "https://americasm.tech/v1/directory";
/// A longer answer is not the list.
const MAX_ANSWER: u64 = 4 << 20;
const MAX_SERVERS: usize = 500;

/// One public server, ready to show.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Server {
    pub id: String,
    pub name: String,
    pub about: String,
    pub tags: Vec<String>,
    pub players: u32,
    pub places: u32,
    /// Only players its owner let in can join.
    pub whitelist: bool,
}

/// Asks for the list. Nothing about the player or this PC is sent.
pub fn fetch() -> Result<Vec<Server>> {
    let net = |e: reqwest::Error| Error::Network(e.to_string());
    let answer = reqwest::blocking::Client::builder()
        .user_agent(concat!("aVIary/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .build()
        .and_then(|c| c.get(LIST).send())
        .map_err(net)?;
    let status = answer.status();
    if !status.is_success() {
        return Err(Error::Network(format!("{LIST}: HTTP {status}")));
    }
    let mut bytes = Vec::new();
    answer
        .take(MAX_ANSWER + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| Error::Network(e.to_string()))?;
    if bytes.len() as u64 > MAX_ANSWER {
        return Err(Error::Other("the server list is too long".into()));
    }
    read(&bytes)
}

/// The servers in the answer, the fullest first. One that is not well formed is left out.
fn read(answer: &[u8]) -> Result<Vec<Server>> {
    let all: Vec<Value> =
        serde_json::from_slice(answer).ctx(|| "the server list of AmericasM".into())?;
    let mut seen = HashSet::new();
    let mut servers: Vec<Server> = all
        .iter()
        .filter_map(server)
        .filter(|s| seen.insert(s.id.clone()))
        .collect();
    servers.sort_by_key(|s| std::cmp::Reverse(s.players));
    servers.truncate(MAX_SERVERS);
    Ok(servers)
}

fn server(s: &Value) -> Option<Server> {
    let id = s["server_id"].as_str().filter(|id| id_ok(id))?;
    let name = clean(s["name"].as_str()?, 80);
    if name.is_empty() {
        return None;
    }
    let count = |key: &str| s[key].as_u64().filter(|n| *n <= 100_000).unwrap_or(0) as u32;
    let tags = s["tags"].as_array().into_iter().flatten();
    Some(Server {
        id: id.into(),
        name,
        about: clean(s["description"].as_str().unwrap_or_default(), 200),
        tags: tags
            .filter_map(Value::as_str)
            .map(|t| clean(t, 24))
            .filter(|t| !t.is_empty())
            .take(5)
            .collect(),
        players: count("players"),
        places: count("max_players"),
        whitelist: s["whitelisted"].as_bool().unwrap_or(false),
    })
}

/// `cta:` and 32 lowercase hexadecimal digits.
fn id_ok(id: &str) -> bool {
    id.strip_prefix("cta:").is_some_and(|hex| {
        hex.len() == 32 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// One line of at most `max` letters, without control characters or those that turn the direction
/// of the text around.
fn clean(text: &str, max: usize) -> String {
    let plain: String = text
        .chars()
        .map(|c| match c {
            '\u{2028}' | '\u{2029}' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .filter(|c| {
            !matches!(c, '\u{061c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        })
        .collect();
    let line = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max {
        return line;
    }
    let cut: String = line.chars().take(max).collect();
    format!("{}…", cut.trim_end())
}

/// The link that opens AmericasM on this server. It connects and starts the game by itself.
pub fn join_link(id: &str) -> Result<String> {
    if !id_ok(id) {
        return Err(Error::Invalid("not a server of AmericasM".into()));
    }
    Ok(format!("americasm://connect/{id}"))
}

/// The program in the command Windows keeps for a kind of link:
/// `"C:\...\AmericasM.exe" --connect-uri "%1"`.
pub fn program_of(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    let program = match command.strip_prefix('"') {
        Some(rest) => rest.split_once('"')?.0,
        None => command.split_whitespace().next()?,
    };
    (!program.is_empty()).then(|| program.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn id(n: u32) -> String {
        format!("cta:{n:032x}")
    }

    #[test]
    fn the_fullest_server_comes_first() {
        let list = json!([
            { "server_id": id(1), "name": "Empty", "players": 0, "max_players": 64, "tags": ["rp"], "server_version": "6.4.2" },
            { "server_id": id(2), "name": "Busy", "description": "Serious RP", "players": 6, "max_players": 128, "tags": ["rp", 7, "", "eu"], "whitelisted": true },
        ]);
        let servers = read(list.to_string().as_bytes()).unwrap();
        assert_eq!(
            servers[0],
            Server {
                id: id(2),
                name: "Busy".into(),
                about: "Serious RP".into(),
                tags: vec!["rp".into(), "eu".into()],
                players: 6,
                places: 128,
                whitelist: true,
            }
        );
        assert_eq!(servers[1].name, "Empty");
    }

    #[test]
    fn a_malformed_server_does_not_spoil_the_others() {
        let list = json!([
            null, "text", {}, { "server_id": "cta:../../x", "name": "Path" }, { "server_id": id(1) },
            { "server_id": id(2), "name": " \u{202e}\n" },
            { "server_id": id(3), "name": "Kept", "players": -4, "max_players": "64", "tags": "rp", "description": 7, "whitelisted": "yes" },
            { "server_id": id(3), "name": "Again" },
        ]);
        let servers = read(list.to_string().as_bytes()).unwrap();
        assert_eq!(servers.len(), 1);
        let kept = &servers[0];
        assert_eq!((kept.name.as_str(), kept.about.as_str()), ("Kept", ""));
        assert_eq!((kept.players, kept.places, kept.whitelist), (0, 0, false));
        assert!(kept.tags.is_empty());
    }

    #[test]
    fn an_answer_that_is_no_list_is_an_error() {
        for answer in ["", "{\"error\":1}", "<html>"] {
            assert_eq!(
                read(answer.as_bytes()).unwrap_err().kind(),
                "other",
                "{answer}"
            );
        }
    }

    #[test]
    fn what_a_server_says_is_one_short_plain_line() {
        assert_eq!(clean("a\u{0}b\r\n\t c\u{202e}d\u{200b}", 80), "a b cd");
        assert_eq!(clean("🌴🌴🌴🌴", 3), "🌴🌴🌴…");
        assert_eq!(clean("ab cd", 3), "ab…");
    }

    #[test]
    fn only_a_whole_id_goes_into_the_link() {
        assert_eq!(
            join_link(&id(10)).unwrap(),
            format!("americasm://connect/{}", id(10))
        );
        for bad in [
            String::new(),
            "cta:1".into(),
            id(10).to_uppercase(),
            format!("{} ", id(1)),
            format!("{}&x=1", id(1)),
            format!("{}\" --x", id(1)),
        ] {
            assert!(join_link(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_program_is_taken_from_the_command_of_the_link() {
        assert_eq!(
            program_of(r#""C:\A b\AmericasM.exe" --connect-uri "%1""#),
            Some(PathBuf::from(r"C:\A b\AmericasM.exe"))
        );
        assert_eq!(
            program_of(r"C:\AmericasM.exe %1"),
            Some(PathBuf::from(r"C:\AmericasM.exe"))
        );
        for bad in ["", "  ", "\"", "\"\" %1"] {
            assert_eq!(program_of(bad), None, "{bad}");
        }
    }
}
