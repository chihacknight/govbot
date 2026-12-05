//! Signed messages for P2P: keys, a signed envelope, and verify.
//!
//! One envelope format carries every signed thing in the P2P design (the work manifest a
//! publisher signs, the result manifest a worker signs, and later the dataset "signed head"):
//! see `/mnt/ops/reports/p2p/design.md` and Sartaj's 2026-11-29 distribution record.
//!
//! The envelope follows DSSE (the in-toto / sigstore "Dead Simple Signing Envelope"): the
//! payload is carried as the exact bytes that were signed (base64), and the signature covers
//! `PAE(payload_type, payload)`. That avoids canonical JSON: a verifier never re-serialises.
//!
//! Keys are ed25519. A key id is the hex SHA-256 of the 32-byte public key. A keyring maps key
//! ids to public keys and the roles each key may sign for (e.g. `work`, `result`, `head`), which
//! is the small first step towards TUF roles and delegation.

use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chrono::{DateTime, Utc};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// Payload types: one per kind of signed message.
pub const TYPE_WORK: &str = "application/vnd.govbot.work+json";
pub const TYPE_RESULT: &str = "application/vnd.govbot.result+json";
pub const TYPE_HEAD: &str = "application/vnd.govbot.head+json";

/// The role a key needs to sign a payload type.
pub fn role_for(payload_type: &str) -> Option<&'static str> {
    match payload_type {
        TYPE_WORK => Some("work"),
        TYPE_RESULT => Some("result"),
        TYPE_HEAD => Some("head"),
        _ => None,
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

fn unhex(s: &str) -> Result<Vec<u8>> {
    if s.len() % 2 != 0 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("not hex");
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|e| anyhow!(e)))
        .collect()
}

pub fn key_id(public: &VerifyingKey) -> String {
    hex(&Sha256::digest(public.as_bytes()))
}

/// The public half as written to files and keyrings: `ed25519:<base64>`.
pub fn public_key_string(public: &VerifyingKey) -> String {
    format!("ed25519:{}", B64.encode(public.as_bytes()))
}

pub fn parse_public_key(s: &str) -> Result<VerifyingKey> {
    let b64 = s.strip_prefix("ed25519:").ok_or_else(|| anyhow!("public key must start with ed25519:"))?;
    let bytes: [u8; 32] = B64
        .decode(b64)?
        .try_into()
        .map_err(|_| anyhow!("ed25519 public key must be 32 bytes"))?;
    Ok(VerifyingKey::from_bytes(&bytes)?)
}

/// A new random signing key (32 bytes from the OS).
pub fn generate_key() -> Result<SigningKey> {
    let mut seed = [0u8; 32];
    getrandom::getrandom(&mut seed).map_err(|e| anyhow!("no OS randomness: {e}"))?;
    Ok(SigningKey::from_bytes(&seed))
}

/// Write `<dir>/<name>.key` (secret seed, hex, owner-only) and `<dir>/<name>.pub`.
/// Refuses to overwrite an existing secret key.
pub fn write_keypair(dir: &Path, name: &str, key: &SigningKey) -> Result<()> {
    fs::create_dir_all(dir)?;
    let secret = dir.join(format!("{name}.key"));
    if secret.exists() {
        bail!("{} already exists; not overwriting a key", secret.display());
    }
    write_private(&secret, hex(&key.to_bytes()).as_bytes())?;
    fs::write(dir.join(format!("{name}.pub")), public_key_string(&key.verifying_key()) + "\n")?;
    Ok(())
}

#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    f.write_all(bytes)?;
    Ok(())
}

#[cfg(not(unix))]
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    // Windows: the file inherits the user profile's ACL, which is owner-only by default.
    fs::write(path, bytes)?;
    Ok(())
}

pub fn read_signing_key(path: &Path) -> Result<SigningKey> {
    let text = fs::read_to_string(path).with_context(|| format!("reading key {}", path.display()))?;
    let bytes: [u8; 32] = unhex(text.trim())?
        .try_into()
        .map_err(|_| anyhow!("{}: a secret key is 32 bytes of hex", path.display()))?;
    Ok(SigningKey::from_bytes(&bytes))
}

/// DSSE pre-authentication encoding: what the signature actually covers.
fn pae(payload_type: &str, payload: &[u8]) -> Vec<u8> {
    let mut out = format!("DSSEv1 {} {} {} ", payload_type.len(), payload_type, payload.len()).into_bytes();
    out.extend_from_slice(payload);
    out
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EnvelopeSignature {
    pub keyid: String,
    pub sig: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Envelope {
    pub payload_type: String,
    /// base64 of the exact payload bytes that were signed
    pub payload: String,
    pub signatures: Vec<EnvelopeSignature>,
}

/// Sign `payload` (the exact bytes) as `payload_type`.
pub fn sign(payload_type: &str, payload: &[u8], key: &SigningKey) -> Envelope {
    let sig = key.sign(&pae(payload_type, payload));
    Envelope {
        payload_type: payload_type.to_string(),
        payload: B64.encode(payload),
        signatures: vec![EnvelopeSignature { keyid: key_id(&key.verifying_key()), sig: B64.encode(sig.to_bytes()) }],
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct KeyringEntry {
    pub public: String,
    pub roles: Vec<String>,
    /// Who this key belongs to, for people reading the keyring (e.g. "volunteer: alice laptop").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Trusted keys by key id. In v1 this is a file in the repo (invite-only keys).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Keyring {
    pub keys: BTreeMap<String, KeyringEntry>,
}

impl Keyring {
    pub fn load(path: &Path) -> Result<Self> {
        let k: Keyring = serde_json::from_slice(&fs::read(path).with_context(|| format!("reading keyring {}", path.display()))?)
            .with_context(|| format!("parsing keyring {}", path.display()))?;
        for (id, e) in &k.keys {
            let pk = parse_public_key(&e.public)?;
            if &key_id(&pk) != id {
                bail!("keyring entry {id} does not match its public key");
            }
        }
        Ok(k)
    }

    pub fn add(&mut self, public: &VerifyingKey, roles: &[&str], note: Option<String>) -> String {
        let id = key_id(public);
        self.keys.insert(
            id.clone(),
            KeyringEntry { public: public_key_string(public), roles: roles.iter().map(|r| r.to_string()).collect(), note },
        );
        id
    }
}

/// A verified envelope: the payload bytes and the key that vouched for them.
#[derive(Debug)]
pub struct Verified {
    pub payload: Vec<u8>,
    pub keyid: String,
}

/// Verify an envelope: at least one signature from a keyring key that holds the role for this
/// payload type. Any bad signature from a known key is an error (never skipped).
pub fn verify(env: &Envelope, keyring: &Keyring) -> Result<Verified> {
    let role = role_for(&env.payload_type).ok_or_else(|| anyhow!("unknown payload type {}", env.payload_type))?;
    let payload = B64.decode(&env.payload).context("payload is not base64")?;
    let msg = pae(&env.payload_type, &payload);
    for s in &env.signatures {
        let Some(entry) = keyring.keys.get(&s.keyid) else { continue };
        if !entry.roles.iter().any(|r| r == role) {
            continue;
        }
        let pk = parse_public_key(&entry.public)?;
        let sig_bytes: [u8; 64] = B64
            .decode(&s.sig)?
            .try_into()
            .map_err(|_| anyhow!("signature must be 64 bytes"))?;
        pk.verify(&msg, &Signature::from_bytes(&sig_bytes))
            .map_err(|_| anyhow!("bad signature from key {}", &s.keyid[..12]))?;
        return Ok(Verified { payload, keyid: s.keyid.clone() });
    }
    bail!("no signature from a trusted key with role '{role}'")
}

/// The fields every sequenced, expiring message carries (work manifest, signed head).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Freshness {
    pub sequence: u64,
    pub issued_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

/// Rollback and freeze protection: reject an expired message, or one older than the highest
/// sequence already seen for `stream` (kept in `state_file`, a small JSON map). On success the
/// new sequence is recorded.
pub fn check_freshness(f: &Freshness, stream: &str, state_file: &Path, now: DateTime<Utc>) -> Result<()> {
    if now >= f.expires_at {
        bail!("{stream}: expired at {}", f.expires_at);
    }
    if f.issued_at > now + chrono::Duration::minutes(5) {
        bail!("{stream}: issued in the future ({})", f.issued_at);
    }
    let mut seen: BTreeMap<String, u64> = match fs::read(state_file) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or_default(),
        Err(_) => BTreeMap::new(),
    };
    if let Some(&last) = seen.get(stream) {
        if f.sequence < last {
            bail!("{stream}: sequence {} is older than {} already seen (rollback)", f.sequence, last);
        }
    }
    seen.insert(stream.to_string(), f.sequence);
    if let Some(dir) = state_file.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(state_file, serde_json::to_vec_pretty(&seen)?)?;
    Ok(())
}

/// `govbot sign ...`: make keys, sign a payload, verify an envelope, trust a key.
#[derive(clap::Subcommand, Debug)]
pub enum SignCommand {
    /// Make an ed25519 key pair: <dir>/<name>.key (secret, owner-only) and <dir>/<name>.pub
    Keygen {
        #[arg(long)]
        dir: std::path::PathBuf,
        #[arg(long, default_value = "govbot")]
        name: String,
    },
    /// Sign a JSON payload file; prints the envelope to stdout
    Sign {
        /// Secret key file (from keygen)
        #[arg(long)]
        key: std::path::PathBuf,
        /// What is being signed: work, result or head
        #[arg(long = "type", value_parser = ["work", "result", "head"])]
        kind: String,
        /// The payload file (signed byte for byte)
        payload: std::path::PathBuf,
    },
    /// Verify an envelope against a keyring; prints the payload to stdout, the signer to stderr.
    /// Exit 1 if it does not verify.
    Verify {
        #[arg(long)]
        keyring: std::path::PathBuf,
        envelope: std::path::PathBuf,
    },
    /// Add (or replace) a public key in a keyring file, with the roles it may sign for
    Trust {
        #[arg(long)]
        keyring: std::path::PathBuf,
        /// Public key file (from keygen)
        #[arg(long)]
        public: std::path::PathBuf,
        /// Roles: work (publisher job list), result (volunteer scrape), head (dataset head)
        #[arg(long = "role", required = true, value_parser = ["work", "result", "head"])]
        roles: Vec<String>,
        /// Who the key belongs to, for people reading the keyring
        #[arg(long)]
        note: Option<String>,
    },
}

pub fn payload_type_for(kind: &str) -> &'static str {
    match kind {
        "work" => TYPE_WORK,
        "result" => TYPE_RESULT,
        _ => TYPE_HEAD,
    }
}

pub fn run_cli(cmd: SignCommand) -> Result<()> {
    match cmd {
        SignCommand::Keygen { dir, name } => {
            let key = generate_key()?;
            write_keypair(&dir, &name, &key)?;
            println!("{}", serde_json::json!({
                "key_id": key_id(&key.verifying_key()),
                "public": public_key_string(&key.verifying_key()),
                "secret_file": dir.join(format!("{name}.key")),
            }));
        }
        SignCommand::Sign { key, kind, payload } => {
            let key = read_signing_key(&key)?;
            let bytes = fs::read(&payload).with_context(|| format!("reading {}", payload.display()))?;
            serde_json::from_slice::<serde_json::Value>(&bytes).context("payload must be JSON")?;
            println!("{}", serde_json::to_string_pretty(&sign(payload_type_for(&kind), &bytes, &key))?);
        }
        SignCommand::Verify { keyring, envelope } => {
            let ring = Keyring::load(&keyring)?;
            let env: Envelope = serde_json::from_slice(&fs::read(&envelope)?).context("not an envelope")?;
            let v = verify(&env, &ring)?;
            let note = ring.keys.get(&v.keyid).and_then(|e| e.note.clone()).unwrap_or_default();
            eprintln!("verified: {} signed by {} {}", env.payload_type, v.keyid, note);
            use std::io::Write;
            std::io::stdout().write_all(&v.payload)?;
        }
        SignCommand::Trust { keyring, public, roles, note } => {
            let mut ring = if keyring.exists() { Keyring::load(&keyring)? } else { Keyring::default() };
            let pk = parse_public_key(fs::read_to_string(&public)?.trim())?;
            let roles: Vec<&str> = roles.iter().map(|r| r.as_str()).collect();
            let id = ring.add(&pk, &roles, note);
            fs::write(&keyring, serde_json::to_string_pretty(&ring)? + "\n")?;
            println!("{id}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring_with(key: &SigningKey, roles: &[&str]) -> Keyring {
        let mut k = Keyring::default();
        k.add(&key.verifying_key(), roles, None);
        k
    }

    #[test]
    fn sign_then_verify_round_trips() {
        let key = generate_key().unwrap();
        let env = sign(TYPE_WORK, br#"{"a":1}"#, &key);
        let v = verify(&env, &ring_with(&key, &["work"])).unwrap();
        assert_eq!(v.payload, br#"{"a":1}"#);
        assert_eq!(v.keyid, key_id(&key.verifying_key()));
    }

    #[test]
    fn tampered_payload_fails() {
        let key = generate_key().unwrap();
        let mut env = sign(TYPE_WORK, br#"{"a":1}"#, &key);
        env.payload = B64.encode(br#"{"a":2}"#);
        assert!(verify(&env, &ring_with(&key, &["work"])).unwrap_err().to_string().contains("bad signature"));
    }

    #[test]
    fn changing_payload_type_fails() {
        // A worker's result signature must not pass as a publisher's work manifest.
        let key = generate_key().unwrap();
        let mut env = sign(TYPE_RESULT, b"{}", &key);
        env.payload_type = TYPE_WORK.into();
        assert!(verify(&env, &ring_with(&key, &["work", "result"])).is_err());
    }

    #[test]
    fn unknown_key_and_wrong_role_fail() {
        let key = generate_key().unwrap();
        let other = generate_key().unwrap();
        let env = sign(TYPE_WORK, b"{}", &key);
        assert!(verify(&env, &ring_with(&other, &["work"])).is_err());
        // A volunteer key (role result) cannot sign work.
        assert!(verify(&env, &ring_with(&key, &["result"])).is_err());
    }

    #[test]
    fn keyring_rejects_mismatched_id() {
        let key = generate_key().unwrap();
        let mut k = ring_with(&key, &["work"]);
        let entry = k.keys.values().next().unwrap().clone();
        k.keys.clear();
        k.keys.insert("00".repeat(32), entry);
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("k.json");
        fs::write(&p, serde_json::to_vec(&k).unwrap()).unwrap();
        assert!(Keyring::load(&p).is_err());
    }

    #[test]
    fn keypair_files_round_trip_and_never_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let key = generate_key().unwrap();
        write_keypair(dir.path(), "worker", &key).unwrap();
        let back = read_signing_key(&dir.path().join("worker.key")).unwrap();
        assert_eq!(back.to_bytes(), key.to_bytes());
        let pubtext = fs::read_to_string(dir.path().join("worker.pub")).unwrap();
        assert_eq!(parse_public_key(pubtext.trim()).unwrap(), key.verifying_key());
        assert!(write_keypair(dir.path(), "worker", &generate_key().unwrap()).is_err());
    }

    #[test]
    fn freshness_blocks_rollback_and_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("seen.json");
        let now = Utc::now();
        let f = |seq| Freshness { sequence: seq, issued_at: now, expires_at: now + chrono::Duration::hours(1) };
        check_freshness(&f(5), "work", &state, now).unwrap();
        check_freshness(&f(5), "work", &state, now).unwrap(); // same manifest again is fine
        assert!(check_freshness(&f(4), "work", &state, now).unwrap_err().to_string().contains("rollback"));
        check_freshness(&f(1), "other-stream", &state, now).unwrap();
        let expired = Freshness { sequence: 9, issued_at: now, expires_at: now };
        assert!(check_freshness(&expired, "work", &state, now).unwrap_err().to_string().contains("expired"));
    }
}
