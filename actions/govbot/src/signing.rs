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
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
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
    if !s.len().is_multiple_of(2) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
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
    let key = VerifyingKey::from_bytes(&bytes)?;
    if key.is_weak() {
        bail!("weak (small-order) ed25519 public key");
    }
    Ok(key)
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

/// Windows: the new file inherits its folder's ACL. Under the user profile that is owner-only
/// by default; elsewhere (e.g. `C:\\work`) other local users may read it, so a secret key is only
/// written inside the profile. `create_new` refuses an existing file or link.
#[cfg(not(unix))]
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::path::PathBuf;
    let profile = std::env::var_os("USERPROFILE").map(PathBuf::from).ok_or_else(|| anyhow!("USERPROFILE is not set"))?;
    let dir = fs::canonicalize(path.parent().unwrap_or(Path::new(".")))?;
    if !dir.starts_with(fs::canonicalize(&profile)?) {
        bail!("on Windows a secret key must live under your user folder ({}), not {}", profile.display(), dir.display());
    }
    let mut f = fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(bytes)?;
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
        let bytes = fs::read(path).with_context(|| format!("reading keyring {}", path.display()))?;
        Self::from_slice(&bytes).with_context(|| format!("keyring {}", path.display()))
    }

    /// Parse a keyring (e.g. one built into an app) and check every id matches its key.
    pub fn from_slice(bytes: &[u8]) -> Result<Self> {
        let k: Keyring = serde_json::from_slice(bytes).context("parsing keyring")?;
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

/// The first 12 characters of a key id, for messages (never panics on a short id).
pub fn short_id(keyid: &str) -> &str {
    keyid.get(..12).unwrap_or(keyid)
}

/// The payload bytes without checking any signature: only for routing (e.g. reading which job a
/// result claims, to find who may sign it). Never trust what this returns.
pub fn decode_payload(env: &Envelope) -> Result<Vec<u8>> {
    B64.decode(&env.payload).context("payload is not base64")
}

/// A verified envelope: the payload bytes and the key that vouched for them.
#[derive(Debug)]
pub struct Verified {
    pub payload: Vec<u8>,
    pub keyid: String,
}

/// Verify an envelope: at least one valid signature (ed25519 strict) from a keyring key that holds
/// the role for this payload type. Bad signatures are passed over while another may verify; if
/// none does, a bad one from a trusted key is named in the error.
///
/// Scope: a role is not yet limited to particular datasets, so any `head` key verifies a head for
/// any dataset. Until per-key delegation lands, callers must check the verified payload's subject
/// (`check_freshness` does) and trust only keys meant for every dataset they accept.
pub fn verify(env: &Envelope, keyring: &Keyring) -> Result<Verified> {
    let role = role_for(&env.payload_type).ok_or_else(|| anyhow!("unknown payload type {:?}", env.payload_type))?;
    let payload = B64.decode(&env.payload).context("payload is not base64")?;
    let msg = pae(&env.payload_type, &payload);
    // Try every signature: one bad signature (garbage a relay added, say) must not hide a good one.
    let mut bad = None;
    for s in &env.signatures {
        let Some(entry) = keyring.keys.get(&s.keyid) else { continue };
        if !entry.roles.iter().any(|r| r == role) {
            continue;
        }
        let pk = parse_public_key(&entry.public)?;
        let ok = B64
            .decode(&s.sig)
            .ok()
            .and_then(|b| <[u8; 64]>::try_from(b).ok())
            .map(|b| pk.verify_strict(&msg, &Signature::from_bytes(&b)).is_ok())
            .unwrap_or(false);
        if ok {
            return Ok(Verified { payload, keyid: s.keyid.clone() });
        }
        bad = Some(short_id(&s.keyid).to_string());
    }
    if let Some(k) = bad {
        bail!("bad signature from key {k}");
    }
    bail!("no signature from a trusted key with role '{role}'")
}

/// The fields every sequenced, expiring message carries (work list, signed head). `subject`
/// names what the message is about (a dataset id such as "us-wy-legislation", or "work"), and is
/// signed, so a valid head for one dataset can never be replayed as another's.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Freshness {
    pub subject: String,
    pub sequence: u64,
    pub issued_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

/// The longest a message of each type may be valid for.
pub fn max_validity(payload_type: &str) -> chrono::Duration {
    match payload_type {
        TYPE_WORK => chrono::Duration::days(7),
        _ => chrono::Duration::days(30),
    }
}

/// Expiry and time checks that need no stored state: not expired, not issued in the future,
/// issued before it expires, and valid for no longer than `max_validity`.
pub fn check_times(f: &Freshness, payload_type: &str, now: DateTime<Utc>) -> Result<()> {
    if f.issued_at > f.expires_at {
        bail!("{:?}: issued after it expires", f.subject);
    }
    if f.expires_at - f.issued_at > max_validity(payload_type) {
        bail!("{:?}: valid for longer than {} days", f.subject, max_validity(payload_type).num_days());
    }
    if now >= f.expires_at {
        bail!("{:?}: expired at {}", f.subject, f.expires_at);
    }
    if f.issued_at > now + chrono::Duration::minutes(5) {
        bail!("{:?}: issued in the future ({})", f.subject, f.issued_at);
    }
    Ok(())
}

/// What is stored per subject: the highest sequence seen and the hash of that message.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Seen {
    pub sequence: u64,
    pub sha256: String,
}

/// Rollback, freeze and equivocation protection for a verified message.
///
/// - `expected_subject` must equal the signed `subject`.
/// - The time checks above.
/// - Against `state_file` (JSON map subject -> Seen): an older sequence is a rollback; the same
///   sequence with a different payload is equivocation; both are refused.
///
/// Fails closed: only a missing state file counts as empty; one that can't be read or parsed is
/// an error, never a reset. The update happens under a lock file, re-reads the state, stores the
/// higher of old and new, and replaces the file atomically (temp file + rename).
pub fn check_freshness(
    f: &Freshness,
    expected_subject: &str,
    payload_type: &str,
    payload: &[u8],
    state_file: &Path,
    now: DateTime<Utc>,
) -> Result<()> {
    if f.subject != expected_subject {
        bail!("message is for {:?}, expected {:?}", f.subject, expected_subject);
    }
    check_times(f, payload_type, now)?;
    let sha = hex(&Sha256::digest(payload));
    let dir = state_file.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let lock_path = state_file.with_extension("lock");
    let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).open(&lock_path)
        .with_context(|| format!("opening {}", lock_path.display()))?;
    lock.lock().with_context(|| format!("locking {}", lock_path.display()))?;

    let mut seen: BTreeMap<String, Seen> = match fs::read(state_file) {
        Ok(b) => serde_json::from_slice(&b)
            .with_context(|| format!("{} is damaged; refusing to reset rollback protection", state_file.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
        Err(e) => return Err(e).with_context(|| format!("reading {}", state_file.display())),
    };
    if let Some(last) = seen.get(&f.subject) {
        if f.sequence < last.sequence {
            bail!("{:?}: sequence {} is older than {} already seen (rollback)", f.subject, f.sequence, last.sequence);
        }
        if f.sequence == last.sequence {
            if last.sha256 != sha {
                bail!("{:?}: a different message with the same sequence {} was seen (equivocation)", f.subject, f.sequence);
            }
            return Ok(()); // the same message again
        }
    }
    seen.insert(f.subject.clone(), Seen { sequence: f.sequence, sha256: sha });
    let tmp = dir.join(format!(".{}.tmp", state_file.file_name().and_then(|n| n.to_str()).unwrap_or("state")));
    {
        use std::io::Write;
        let mut t = fs::File::create(&tmp)?;
        t.write_all(&serde_json::to_vec_pretty(&seen)?)?;
        t.sync_all()?;
    }
    fs::rename(&tmp, state_file).with_context(|| format!("replacing {}", state_file.display()))?;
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
    /// A work list or head must also be in date. Exit 1 if it does not verify.
    Verify {
        #[arg(long)]
        keyring: std::path::PathBuf,
        envelope: std::path::PathBuf,
        /// Also refuse rollback and equivocation, using (and updating) this state file
        #[arg(long, requires = "subject")]
        state: Option<std::path::PathBuf>,
        /// The subject (dataset id, or "work") the message must be about; needed with --state
        #[arg(long)]
        subject: Option<String>,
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
        SignCommand::Verify { keyring, envelope, state, subject } => {
            let ring = Keyring::load(&keyring)?;
            let env: Envelope = serde_json::from_slice(&fs::read(&envelope)?).context("not an envelope")?;
            let v = verify(&env, &ring)?;
            if env.payload_type == TYPE_WORK || env.payload_type == TYPE_HEAD {
                let f: Freshness = serde_json::from_slice(&v.payload).context("payload has no subject/sequence/issued_at/expires_at")?;
                match (&state, &subject) {
                    (Some(st), Some(sub)) => check_freshness(&f, sub, &env.payload_type, &v.payload, st, Utc::now())?,
                    _ => {
                        if let Some(sub) = &subject {
                            if &f.subject != sub {
                                bail!("message is for {:?}, expected {:?}", f.subject, sub);
                            }
                        }
                        check_times(&f, &env.payload_type, Utc::now())?;
                    }
                }
            }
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

    fn err<T: std::fmt::Debug>(r: Result<T>) -> String {
        format!("{:#}", r.unwrap_err())
    }

    fn fresh(subject: &str, seq: u64, now: DateTime<Utc>) -> Freshness {
        Freshness { subject: subject.into(), sequence: seq, issued_at: now, expires_at: now + chrono::Duration::hours(1) }
    }

    #[test]
    fn freshness_blocks_rollback_expiry_and_equivocation() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("seen.json");
        let now = Utc::now();
        let check = |f: &Freshness, subject: &str, payload: &[u8]| check_freshness(f, subject, TYPE_HEAD, payload, &state, now);
        check(&fresh("us-wy", 5, now), "us-wy", b"head 5").unwrap();
        check(&fresh("us-wy", 5, now), "us-wy", b"head 5").unwrap(); // the same message again is fine
        assert!(err(check(&fresh("us-wy", 5, now), "us-wy", b"other 5")).contains("equivocation"));
        assert!(err(check(&fresh("us-wy", 4, now), "us-wy", b"head 4")).contains("rollback"));
        check(&fresh("us-wy", 6, now), "us-wy", b"head 6").unwrap();
        check(&fresh("us-il", 1, now), "us-il", b"il 1").unwrap();
        // A genuine head for another dataset can't be passed off as this one.
        assert!(err(check(&fresh("us-il", 99, now), "us-wy", b"il 99")).contains("expected \"us-wy\""));
        let expired = Freshness { expires_at: now, ..fresh("us-wy", 9, now) };
        assert!(err(check(&expired, "us-wy", b"x")).contains("expired"));
        let future = Freshness { issued_at: now + chrono::Duration::hours(1), expires_at: now + chrono::Duration::hours(2), ..fresh("us-wy", 9, now) };
        assert!(err(check(&future, "us-wy", b"x")).contains("future"));
        let backwards = Freshness { issued_at: now, expires_at: now - chrono::Duration::hours(1), ..fresh("us-wy", 9, now) };
        assert!(err(check(&backwards, "us-wy", b"x")).contains("issued after"));
        let too_long = Freshness { expires_at: now + chrono::Duration::days(8), ..fresh("work", 9, now) };
        assert!(err(check_freshness(&too_long, "work", TYPE_WORK, b"x", &state, now)).contains("longer than 7 days"));
        // Both streams kept, highest sequence stored.
        let seen: BTreeMap<String, Seen> = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
        assert_eq!((seen["us-wy"].sequence, seen["us-il"].sequence), (6, 1));
    }

    #[test]
    fn damaged_state_file_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("seen.json");
        let now = Utc::now();
        fs::write(&state, br#"{"us-wy": {"sequence": 4"#).unwrap(); // a torn write
        assert!(err(check_freshness(&fresh("us-wy", 1, now), "us-wy", TYPE_HEAD, b"x", &state, now)).contains("damaged"));
        assert_eq!(fs::read(&state).unwrap(), br#"{"us-wy": {"sequence": 4"#, "the damaged file is left for a person, not overwritten");
    }

    #[test]
    fn bad_signature_bytes_fail_with_a_clear_error() {
        let key = generate_key().unwrap();
        let ring = ring_with(&key, &["work"]);
        let good = sign(TYPE_WORK, b"{}", &key);
        let mut short = good.clone();
        short.signatures[0].sig = B64.encode([0u8; 10]);
        assert!(err(verify(&short, &ring)).contains("bad signature"));
        let mut flipped = good.clone();
        let mut b = B64.decode(&flipped.signatures[0].sig).unwrap();
        b[0] ^= 1;
        flipped.signatures[0].sig = B64.encode(b);
        assert!(err(verify(&flipped, &ring)).contains("bad signature"));
        // A short key id (from an outside keyring) never panics.
        let mut shortid = flipped.clone();
        let entry = ring.keys.values().next().unwrap().clone();
        let mut ring2 = Keyring::default();
        ring2.keys.insert("abc".into(), entry);
        shortid.signatures[0].keyid = "abc".into();
        assert!(err(verify(&shortid, &ring2)).contains("bad signature from key abc"));
    }

    #[test]
    fn a_bad_signature_before_a_good_one_does_not_hide_it() {
        let key = generate_key().unwrap();
        let mut env = sign(TYPE_WORK, b"{}", &key);
        let mut junk = env.signatures[0].clone();
        junk.sig = B64.encode([7u8; 64]);
        env.signatures.insert(0, junk);
        assert!(verify(&env, &ring_with(&key, &["work"])).is_ok());
    }

    #[test]
    fn keyring_from_slice_checks_ids_and_load_works() {
        let key = generate_key().unwrap();
        let ring = ring_with(&key, &["head"]);
        let bytes = serde_json::to_vec(&ring).unwrap();
        assert_eq!(Keyring::from_slice(&bytes).unwrap().keys.len(), 1);
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("k.json");
        fs::write(&p, &bytes).unwrap();
        assert!(Keyring::load(&p).unwrap().keys.contains_key(&key_id(&key.verifying_key())));
        let mut wrong = ring.clone();
        let e = wrong.keys.pop_first().unwrap().1;
        wrong.keys.insert("00".repeat(32), e);
        assert!(err(Keyring::from_slice(&serde_json::to_vec(&wrong).unwrap())).contains("does not match"));
    }

    #[test]
    fn weak_public_keys_are_refused() {
        // The identity point (all zero but the first byte) is small-order.
        let mut b = [0u8; 32];
        b[0] = 1;
        assert!(err(parse_public_key(&format!("ed25519:{}", B64.encode(b)))).contains("weak"));
    }

    #[test]
    fn unknown_payload_type_is_quoted() {
        let key = generate_key().unwrap();
        let mut env = sign(TYPE_WORK, b"{}", &key);
        env.payload_type = "x\u{1b}[31m".into();
        assert!(err(verify(&env, &ring_with(&key, &["work"]))).contains("\"x\\u{1b}[31m\""));
    }
}
