//! SHA-256 hashing and ed25519 signing of the registry index.

use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::error::{Error, IoContext, Result};

/// SHA-256 of a file, lower-case hex.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path).ctx(|| format!("opening {}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f
            .read(&mut buf)
            .ctx(|| format!("reading {}", path.display()))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// What a file looked like when it was hashed: its size and last change, in nanoseconds.
type Seen = (u64, u128, String);

fn seen_hashes() -> &'static std::sync::Mutex<std::collections::HashMap<String, Seen>> {
    static SEEN: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, Seen>>> =
        std::sync::OnceLock::new();
    SEEN.get_or_init(Default::default)
}

/// Set when an entry is inserted, updated or removed since the last save; `save_hash_memory`
/// writes only when it is set. Starts false: a fresh process with an unchanged cache writes
/// nothing.
fn dirty() -> &'static AtomicBool {
    static DIRTY: std::sync::OnceLock<AtomicBool> = std::sync::OnceLock::new();
    DIRTY.get_or_init(|| AtomicBool::new(false))
}

fn stamp(path: &Path) -> Option<(u64, u128)> {
    let m = std::fs::metadata(path).ok()?;
    let t = m
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some((m.len(), t.as_nanos()))
}

/// [`sha256_file`] for checks that run often (the health check of every installed file): a file
/// whose size and last change are what they were when it was last hashed in this run, or in an
/// earlier run kept with [`load_hash_memory`], is not read again. Switching between builds with
/// gigabytes of mods then takes no time after the first look.
pub fn sha256_file_seen(path: &Path) -> Result<String> {
    seen_hash(path, stamp(path))
}

/// [`sha256_file_seen`] with the metadata already read for `path` by a caller that had to stat the
/// file to know it is there, so it is not statted a second time.
pub(crate) fn sha256_file_seen_meta(path: &Path, meta: &std::fs::Metadata) -> Result<String> {
    let now = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|t| (meta.len(), t.as_nanos()));
    seen_hash(path, now)
}

fn seen_hash(path: &Path, now: Option<(u64, u128)>) -> Result<String> {
    let key = path.to_string_lossy().to_lowercase();
    // A file that cannot be statted (missing or gone) loses its cached entry here rather than by a
    // full stat sweep of every cached path on save.
    if now.is_none() {
        forget_hash(path);
    }
    if let Some((len, at)) = now
        && let Some((l, a, sha)) = seen_hashes().lock().ok().and_then(|m| m.get(&key).cloned())
        && l == len
        && a == at
    {
        return Ok(sha);
    }
    let sha = sha256_file(path)?;
    if let Some((len, at)) = now
        && let Ok(mut m) = seen_hashes().lock()
    {
        m.insert(key, (len, at, sha.clone()));
        dirty().store(true, Ordering::Relaxed);
    }
    Ok(sha)
}

/// Drops the cached hash for `path`, if present, and marks the cache dirty only when an entry was
/// actually removed.
pub(crate) fn forget_hash(path: &Path) {
    let key = path.to_string_lossy().to_lowercase();
    if let Ok(mut m) = seen_hashes().lock()
        && m.remove(&key).is_some()
    {
        dirty().store(true, Ordering::Relaxed);
    }
}

/// Records the hash aVIary has just verified for the file now at `path` (for example after a
/// rename), with the file's current size and last change, so the next check does not read it
/// again. `sha` must be the verified hash of what is at `path` now.
pub(crate) fn remember_hash(path: &Path, sha: &str) {
    let Some((len, at)) = stamp(path) else {
        return;
    };
    let key = path.to_string_lossy().to_lowercase();
    if let Ok(mut m) = seen_hashes().lock() {
        m.insert(key, (len, at, sha.to_owned()));
        dirty().store(true, Ordering::Relaxed);
    }
}

/// Reads the hashes an earlier run kept (`file`), so the first health check after starting is quick
/// too. A missing or damaged file is treated as an empty cache; if this process already holds
/// hashes, they are marked for saving so they still reach the file.
pub fn load_hash_memory(file: &Path) {
    let kept = std::fs::read(file).ok().and_then(|bytes| {
        serde_json::from_slice::<std::collections::HashMap<String, Seen>>(&bytes).ok()
    });
    let Some(kept) = kept else {
        if let Ok(m) = seen_hashes().lock()
            && !m.is_empty()
        {
            dirty().store(true, Ordering::Relaxed);
        }
        return;
    };
    if let Ok(mut m) = seen_hashes().lock() {
        for (k, v) in kept {
            m.entry(k).or_insert(v);
        }
    }
}

/// Keeps the hashes of this run for the next one. Writes only when an entry was inserted, updated
/// or removed in this process; entries of files that are gone are pruned lazily by
/// `sha256_file_seen`, not by a stat sweep here.
pub fn save_hash_memory(file: &Path) {
    if !dirty().swap(false, Ordering::Relaxed) {
        return;
    }
    let bytes = match seen_hashes().lock() {
        Ok(m) => serde_json::to_vec(&*m),
        Err(_) => {
            dirty().store(true, Ordering::Relaxed);
            return;
        }
    };
    if let Ok(bytes) = bytes {
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = file.with_extension("tmp");
        if std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, file).is_ok() {
            return;
        }
    }
    // Nothing reached the file: try again on the next call.
    dirty().store(true, Ordering::Relaxed);
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Public key of the official aVIary registry. The app refuses an official index not signed by it.
pub const OFFICIAL_PUBLIC_KEY: &str = "KKw72u6HhVBbzhwQ3R2Joe+0QqtFpDpha4jct1qmIPM=";

/// A new random signing key, as (secret, public) base64 strings.
pub fn generate_keypair() -> (String, String) {
    let mut seed = [0u8; 32];
    rand::fill(&mut seed);
    let sk = SigningKey::from_bytes(&seed);
    (
        B64.encode(sk.to_bytes()),
        B64.encode(sk.verifying_key().to_bytes()),
    )
}

/// Signs `data` with a base64 secret key; returns the base64 signature.
pub fn sign(secret_b64: &str, data: &[u8]) -> Result<String> {
    let bytes: [u8; 32] = B64
        .decode(secret_b64.trim())
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| Error::Invalid("secret key is not 32 bytes of base64".into()))?;
    let sk = SigningKey::from_bytes(&bytes);
    Ok(B64.encode(sk.sign(data).to_bytes()))
}

/// Checks a base64 signature over `data` against a base64 public key.
pub fn verify(public_b64: &str, data: &[u8], signature_b64: &str) -> Result<()> {
    let pk: [u8; 32] = B64
        .decode(public_b64.trim())
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or(Error::BadSignature)?;
    let pk = VerifyingKey::from_bytes(&pk).map_err(|_| Error::BadSignature)?;
    let sig: [u8; 64] = B64
        .decode(signature_b64.trim())
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or(Error::BadSignature)?;
    pk.verify(data, &Signature::from_bytes(&sig))
        .map_err(|_| Error::BadSignature)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_and_verify() {
        let (sk, pk) = generate_keypair();
        let data = b"{\"schema\":1}";
        let sig = sign(&sk, data).unwrap();
        verify(&pk, data, &sig).unwrap();
    }

    #[test]
    fn one_changed_byte_fails() {
        let (sk, pk) = generate_keypair();
        let mut data = b"{\"schema\":1,\"mods\":[]}".to_vec();
        let sig = sign(&sk, &data).unwrap();
        data[3] ^= 1;
        assert!(matches!(verify(&pk, &data, &sig), Err(Error::BadSignature)));
    }

    #[test]
    fn wrong_key_fails() {
        let (sk, _) = generate_keypair();
        let (_, other) = generate_keypair();
        let sig = sign(&sk, b"x").unwrap();
        assert!(verify(&other, b"x", &sig).is_err());
        assert!(verify(&other, b"x", "garbage").is_err());
    }
}
