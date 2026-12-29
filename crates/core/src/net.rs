//! HTTP(S) and `file://` fetching. HTTPS only for remote hosts, rustls, no certificate exceptions.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::error::{Error, IoContext, Result};

/// A stop signal a download loop checks every chunk: `cancel()` sets it, the next read ends with
/// `Error::Cancelled`. Shared and Clone so a caller can keep one handle and hand out another.
#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks a running operation to stop at the next check.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Whether [`Cancel::cancel`] was called.
    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// `Err(Error::Cancelled)` once cancelled, `Ok(())` otherwise.
    pub fn check(&self) -> Result<()> {
        if self.cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// The answer to a GET.
pub enum Fetched {
    Body {
        bytes: Vec<u8>,
        etag: Option<String>,
    },
    /// The server said our cached copy (by ETag) is still current.
    NotModified,
}

/// Progress callback: (bytes so far, total if known).
pub type Progress<'a> = &'a (dyn Fn(u64, Option<u64>) + Sync);

pub trait Http: Send + Sync {
    fn get(&self, url: &str, headers: &[(&str, &str)], etag: Option<&str>) -> Result<Fetched>;
    /// Streams `url` into `dest`, stopping with an error past `max_bytes`.
    fn download(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        dest: &Path,
        max_bytes: u64,
        progress: Progress,
    ) -> Result<()>;

    /// [`Http::download`], but [`Cancel::cancel`] stops it between chunks. Defaults to a plain
    /// download so existing implementations keep working.
    fn download_cancellable(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        dest: &Path,
        max_bytes: u64,
        progress: Progress,
        cancel: &Cancel,
    ) -> Result<()> {
        cancel.check()?;
        self.download(url, headers, dest, max_bytes, progress)
    }
}

pub struct Net {
    client: reqwest::blocking::Client,
}

impl Net {
    pub fn new() -> Result<Self> {
        let client = reqwest::blocking::Client::builder()
            .user_agent(concat!(
                "aVIary/",
                env!("CARGO_PKG_VERSION"),
                " (+https://github.com/CrumbleCode/aVIary)"
            ))
            .https_only(true)
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(600))
            .build()
            .map_err(|e| Error::Network(e.to_string()))?;
        Ok(Self { client })
    }
}

fn file_url_path(url: &str) -> Option<PathBuf> {
    // `file:///C:/x` on Windows names a drive, not the root folder: the slash before `C:` goes.
    // `file:///home/x` on Linux and macOS keeps it, or the path would be relative.
    let rest = url.strip_prefix("file://")?;
    let decoded = rest.replace("%20", " ");
    let decoded = match decoded.strip_prefix('/') {
        Some(p) if p.as_bytes().get(1) == Some(&b':') => p.to_string(),
        _ => decoded,
    };
    Some(PathBuf::from(decoded))
}

/// Turns a local path into a `file:///` URL.
pub fn file_url(path: &Path) -> String {
    let s = path
        .to_string_lossy()
        .replace('\\', "/")
        .replace(' ', "%20");
    format!("file:///{}", s.trim_start_matches('/'))
}

fn net_err(e: reqwest::Error) -> Error {
    Error::Network(e.to_string())
}

impl Http for Net {
    fn get(&self, url: &str, headers: &[(&str, &str)], etag: Option<&str>) -> Result<Fetched> {
        if let Some(p) = file_url_path(url) {
            let bytes = fs::read(&p).map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => Error::NotFound(url.to_string()),
                _ => Error::Network(format!("{url}: {e}")),
            })?;
            return Ok(Fetched::Body { bytes, etag: None });
        }
        let mut req = self.client.get(url);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        if let Some(t) = etag {
            req = req.header("If-None-Match", t);
        }
        let resp = req.send().map_err(net_err)?;
        let status = resp.status();
        if status == reqwest::StatusCode::NOT_MODIFIED {
            return Ok(Fetched::NotModified);
        }
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(Error::NotFound(url.to_string()));
        }
        if !status.is_success() {
            return Err(Error::Network(format!("{url}: HTTP {status}")));
        }
        let etag = resp
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let bytes = resp.bytes().map_err(net_err)?.to_vec();
        Ok(Fetched::Body { bytes, etag })
    }

    fn download(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        dest: &Path,
        max_bytes: u64,
        progress: Progress,
    ) -> Result<()> {
        self.download_cancellable(url, headers, dest, max_bytes, progress, &Cancel::new())
    }

    fn download_cancellable(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        dest: &Path,
        max_bytes: u64,
        progress: Progress,
        cancel: &Cancel,
    ) -> Result<()> {
        cancel.check()?;
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).ctx(|| format!("creating {}", parent.display()))?;
        }
        // What an earlier attempt already wrote is kept: the server is asked for the rest only.
        let (mut reader, total, have): (Box<dyn Read>, Option<u64>, u64) = if let Some(p) =
            file_url_path(url)
        {
            let f = fs::File::open(&p).map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => Error::NotFound(url.to_string()),
                _ => Error::Network(format!("{url}: {e}")),
            })?;
            let len = f.metadata().ok().map(|m| m.len());
            (Box::new(f), len, 0)
        } else {
            let have = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
            let mut req = self.client.get(url);
            for (k, v) in headers {
                req = req.header(*k, *v);
            }
            if have > 0 {
                req = req.header("Range", format!("bytes={have}-"));
            }
            let resp = req.send().map_err(net_err)?;
            let status = resp.status();
            if status == reqwest::StatusCode::NOT_FOUND {
                return Err(Error::NotFound(url.to_string()));
            }
            if have > 0 && status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
                // What was kept does not belong to this file any more: start at the first byte.
                // A kept file that cannot be removed would make the retry ask for the same range
                // again and again, so a failed delete is an error, not a retry.
                fs::remove_file(dest).map_err(|e| Error::Network(format!("{url}: {e}")))?;
                return self.download_cancellable(url, headers, dest, max_bytes, progress, cancel);
            }
            if !status.is_success() {
                return Err(Error::Network(format!("{url}: HTTP {status}")));
            }
            if have > 0 && status == reqwest::StatusCode::PARTIAL_CONTENT {
                let total = resp.content_length().map(|n| n + have);
                (Box::new(resp), total, have)
            } else {
                // The whole file (a server that ignores the range header): begin again.
                let total = resp.content_length();
                (Box::new(resp), total, 0)
            }
        };
        if total.is_some_and(|t| t > max_bytes) {
            return Err(Error::UnsafeArchive(format!(
                "download is larger than {} MB",
                max_bytes >> 20
            )));
        }
        let mut out = if have > 0 {
            fs::OpenOptions::new()
                .append(true)
                .open(dest)
                .ctx(|| format!("writing {}", dest.display()))?
        } else {
            fs::File::create(dest).ctx(|| format!("writing {}", dest.display()))?
        };
        let mut buf = vec![0u8; 1 << 16];
        let mut done = have;
        loop {
            cancel.check()?;
            let n = reader
                .read(&mut buf)
                .map_err(|e| Error::Network(format!("{url}: {e}")))?;
            if n == 0 {
                break;
            }
            done += n as u64;
            if done > max_bytes {
                return Err(Error::UnsafeArchive(format!(
                    "download is larger than {} MB",
                    max_bytes >> 20
                )));
            }
            out.write_all(&buf[..n])
                .ctx(|| format!("writing {}", dest.display()))?;
            progress(done, total);
        }
        out.sync_all()
            .ctx(|| format!("writing {}", dest.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn a_local_path_survives_its_file_url() {
        let path = std::env::temp_dir()
            .join("aviary net test with space")
            .join("zips")
            .join("k2.zip");
        let url = file_url(&path);
        assert!(url.starts_with("file:///"), "{url}");
        assert_eq!(file_url_path(&url), Some(path));
    }

    #[test]
    fn a_windows_drive_path_is_read_from_its_file_url() {
        assert_eq!(
            file_url_path("file:///C:/Users/someone/zips/k2.zip"),
            Some(PathBuf::from("C:/Users/someone/zips/k2.zip"))
        );
        assert_eq!(
            file_url_path("file:///C:/Program%20Files/x.zip"),
            Some(PathBuf::from("C:/Program Files/x.zip"))
        );
    }

    /// A plain-HTTP client for a server on 127.0.0.1 (the real one is HTTPS only).
    fn local() -> Net {
        Net {
            client: reqwest::blocking::Client::builder()
                .https_only(false)
                .build()
                .unwrap(),
        }
    }

    fn body() -> Vec<u8> {
        (0..100_000u32).map(|i| (i * 31) as u8).collect()
    }

    /// Answers the next `times` requests with `answer(request text)` and hands back the request
    /// texts, so a test can see what the client asked for.
    fn serve(
        times: usize,
        answer: impl Fn(&str) -> Vec<u8> + Send + 'static,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            listener.set_nonblocking(true).unwrap();
            let started = std::time::Instant::now();
            let mut last = started;
            while seen.len() < times && started.elapsed().as_secs() < 10 {
                match listener.accept() {
                    Ok((mut s, _)) => {
                        s.set_nonblocking(false).unwrap();
                        let mut buf = [0u8; 8192];
                        let n = s.read(&mut buf).unwrap();
                        let req = String::from_utf8_lossy(&buf[..n]).to_string();
                        seen.push(req.clone());
                        s.write_all(&answer(&req)).unwrap();
                        s.flush().unwrap();
                        last = std::time::Instant::now();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        // The client may be done asking: stop a second after the last request.
                        if !seen.is_empty() && last.elapsed().as_secs() >= 1 {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(e) => panic!("accept: {e}"),
                }
            }
            seen
        });
        (format!("http://{addr}/mod.zip"), handle)
    }

    fn response(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
        let mut out = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",
            body.len()
        )
        .into_bytes();
        out.extend_from_slice(body);
        out
    }

    fn range_start(req: &str) -> Option<usize> {
        req.to_lowercase()
            .lines()
            .find_map(|l| l.strip_prefix("range: bytes=").map(|v| v.to_string()))
            .and_then(|v| v.strip_suffix('-').map(|s| s.parse().unwrap()))
    }

    #[test]
    fn a_download_that_was_cut_off_goes_on_where_it_stopped() {
        let whole = body();
        let b = whole.clone();
        let (url, server) = serve(1, move |req| {
            let start = range_start(req).unwrap_or_else(|| panic!("no Range header in {req}"));
            response(
                "206 Partial Content",
                &format!(
                    "Content-Range: bytes {start}-{}/{}\r\n",
                    b.len() - 1,
                    b.len()
                ),
                &b[start..],
            )
        });
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("x.part");
        fs::write(&dest, &whole[..40_000]).unwrap();
        let first = AtomicU64::new(u64::MAX);
        let progress = |done: u64, _: Option<u64>| {
            let _ = first.compare_exchange(u64::MAX, done, Ordering::SeqCst, Ordering::SeqCst);
        };
        local()
            .download(&url, &[], &dest, 1 << 20, &progress)
            .unwrap();
        let seen = server.join().unwrap();
        assert_eq!(range_start(&seen[0]), Some(40_000), "{}", seen[0]);
        assert_eq!(fs::read(&dest).unwrap(), whole);
        assert!(
            first.load(Ordering::SeqCst) >= 40_000,
            "progress started over at {}",
            first.load(Ordering::SeqCst)
        );
    }

    #[test]
    fn a_server_that_ignores_the_range_header_starts_the_file_again() {
        let whole = body();
        let b = whole.clone();
        let (url, _server) = serve(1, move |_| response("200 OK", "", &b));
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("x.part");
        fs::write(&dest, &whole[..40_000]).unwrap();
        let noop = |_: u64, _: Option<u64>| {};
        local().download(&url, &[], &dest, 1 << 20, &noop).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), whole);
    }

    #[test]
    fn a_range_the_server_refuses_starts_the_file_again() {
        let whole = body();
        let b = whole.clone();
        let (url, server) = serve(2, move |req| {
            if range_start(req).is_some() {
                response(
                    "416 Range Not Satisfiable",
                    &format!("Content-Range: bytes */{}\r\n", b.len()),
                    &[],
                )
            } else {
                response("200 OK", "", &b)
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("x.part");
        fs::write(&dest, &whole[..40_000]).unwrap();
        let noop = |_: u64, _: Option<u64>| {};
        local().download(&url, &[], &dest, 1 << 20, &noop).unwrap();
        let seen = server.join().unwrap();
        assert_eq!(range_start(&seen[1]), None, "{}", seen[1]);
        assert_eq!(fs::read(&dest).unwrap(), whole);
    }

    #[test]
    fn cancelling_a_download_keeps_the_bytes_already_written() {
        let whole = body();
        let b = whole.clone();
        let (url, _server) = serve(1, move |_| response("200 OK", "", &b));
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("x.part");
        let cancel = Cancel::new();
        let c = cancel.clone();
        let first = Arc::new(AtomicU64::new(u64::MAX));
        let f = first.clone();
        // The first chunk lands, then the stop signal comes: the next read must refuse.
        let progress = move |done: u64, _: Option<u64>| {
            let _ = f.compare_exchange(u64::MAX, done, Ordering::SeqCst, Ordering::SeqCst);
            c.cancel();
        };
        let err = local()
            .download_cancellable(&url, &[], &dest, 1 << 20, &progress, &cancel)
            .unwrap_err();
        assert!(matches!(err, Error::Cancelled), "{err}");
        let got = fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
        assert!(got > 0, "no bytes were kept");
        assert!(got < whole.len() as u64, "it did not stop");
        assert!(
            first.load(Ordering::SeqCst) >= got,
            "progress reported {} before {} bytes were kept",
            first.load(Ordering::SeqCst),
            got
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_refused_range_whose_kept_file_cannot_be_removed_fails_instead_of_looping() {
        use std::os::unix::fs::PermissionsExt;
        let (url, server) = serve(2, |_: &str| {
            response(
                "416 Range Not Satisfiable",
                "Content-Range: bytes */4\r\n",
                &[],
            )
        });
        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join("locked");
        fs::create_dir_all(&locked).unwrap();
        let dest = locked.join("x.part");
        fs::write(&dest, b"stale").unwrap();
        // Deleting the kept file fails in a read-only folder; asking for the same range again
        // would repeat forever.
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
        let noop = |_: u64, _: Option<u64>| {};
        let r = local().download(&url, &[], &dest, 1 << 20, &noop);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        let seen = server.join().unwrap();
        let err = r.unwrap_err();
        assert!(matches!(err, Error::Network(_)), "{err}");
        assert_eq!(seen.len(), 1, "it asked the server again: {:?}", seen);
    }
}
