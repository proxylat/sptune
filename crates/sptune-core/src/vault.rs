use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use chacha20poly1305::{
  aead::{Aead, AeadCore, KeyInit, OsRng, Payload},
  XChaCha20Poly1305, XNonce,
};
use rspotify::Token;
use std::{
  fs,
  io::Write,
  path::Path,
  sync::{Mutex, OnceLock},
};
use zeroize::Zeroizing;

#[cfg(all(unix, not(miri)))]
use std::os::unix::fs::PermissionsExt;

pub const VAULT_HEADER: &str = "SPTUNE-VAULT-V1\n";
const KEYRING_SERVICE: &str = "sptune";
const KEYRING_USER: &str = "vault-key-v1";
const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 24;

static CACHED_KEY: OnceLock<Mutex<Option<Zeroizing<[u8; KEY_LEN]>>>> = OnceLock::new();

/// Install the process-wide `rustls` crypto provider using `aws-lc-rs`:
/// - Hybrid Post-Quantum key exchange (`X25519MLKEM768`, FIPS 203) first.
/// - 256-bit AEAD suites (`TLS13_CHACHA20_POLY1305_SHA256`, `TLS13_AES_256_GCM_SHA384`) prioritized.
pub fn init_tls_provider() {
  let provider = build_tls_provider();
  let _ = provider.install_default();
}

pub fn build_tls_provider() -> rustls::crypto::CryptoProvider {
  use rustls::crypto::aws_lc_rs::{self, cipher_suite};

  let mut provider = aws_lc_rs::default_provider();
  provider.cipher_suites = vec![
    cipher_suite::TLS13_CHACHA20_POLY1305_SHA256,
    cipher_suite::TLS13_AES_256_GCM_SHA384,
    cipher_suite::TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256,
    cipher_suite::TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256,
    cipher_suite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384,
    cipher_suite::TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384,
  ];
  provider
}

pub fn is_encrypted(content: &str) -> bool {
  content.starts_with(VAULT_HEADER)
}

pub fn file_is_encrypted(path: &Path) -> bool {
  fs::read_to_string(path)
    .map(|s| is_encrypted(&s))
    .unwrap_or(false)
}

pub fn encrypt_with_key(key: &[u8; KEY_LEN], aad: &[u8], plaintext: &[u8]) -> Result<String> {
  let cipher = XChaCha20Poly1305::new(key.into());
  let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);

  let ciphertext = cipher
    .encrypt(
      &nonce,
      Payload {
        msg: plaintext,
        aad,
      },
    )
    .map_err(|_| anyhow!("vault encryption failed"))?;

  let mut blob = Vec::with_capacity(NONCE_LEN + ciphertext.len());
  blob.extend_from_slice(&nonce);
  blob.extend_from_slice(&ciphertext);

  Ok(format!("{VAULT_HEADER}{}\n", B64.encode(&blob)))
}

pub fn decrypt_with_key(key: &[u8; KEY_LEN], aad: &[u8], data: &str) -> Result<Vec<u8>> {
  let encoded = data
    .strip_prefix(VAULT_HEADER)
    .ok_or_else(|| anyhow!("missing vault header"))?
    .trim();

  let blob = B64
    .decode(encoded)
    .context("invalid base64 in encrypted vault file")?;
  if blob.len() <= NONCE_LEN {
    return Err(anyhow!("encrypted vault file is truncated"));
  }

  let (nonce_bytes, ciphertext) = blob.split_at(NONCE_LEN);
  let cipher = XChaCha20Poly1305::new(key.into());
  let nonce = XNonce::from_slice(nonce_bytes);

  cipher
    .decrypt(
      nonce,
      Payload {
        msg: ciphertext,
        aad,
      },
    )
    .map_err(|_| anyhow!("vault decryption failed (wrong key or tampered file)"))
}

fn keyring_entry() -> Result<keyring_core::Entry> {
  if keyring_core::get_default_store().is_none() {
    #[cfg(target_os = "linux")]
    let store = dbus_secret_service_keyring_store::Store::new()
      .context("failed to connect to Linux Secret Service")?;
    #[cfg(windows)]
    let store = windows_native_keyring_store::Store::new()
      .context("failed to open Windows Credential Manager")?;
    #[cfg(target_os = "macos")]
    let store = apple_native_keyring_store::keychain::Store::new()
      .context("failed to open macOS Keychain")?;
    #[cfg(any(target_os = "linux", windows, target_os = "macos"))]
    keyring_core::set_default_store(store);
  }
  keyring_core::Entry::new(KEYRING_SERVICE, KEYRING_USER)
    .context("failed to initialize OS keyring entry")
}

/// Load the 256-bit vault key from the OS keyring, or generate and store one if `create` is true.
fn get_or_create_key(create: bool) -> Result<Zeroizing<[u8; KEY_LEN]>> {
  let slot = CACHED_KEY.get_or_init(|| Mutex::new(None));
  let mut guard = slot
    .lock()
    .map_err(|_| anyhow!("vault key mutex poisoned"))?;
  if let Some(ref key) = *guard {
    return Ok(Zeroizing::new(**key));
  }

  let entry = keyring_entry()?;
  match entry.get_password() {
    Ok(secret_b64) => {
      let raw = Zeroizing::new(
        B64
          .decode(secret_b64.trim())
          .context("OS keyring contains invalid base64 for sptune vault key")?,
      );
      if raw.len() != KEY_LEN {
        return Err(anyhow!(
          "OS keyring vault key has unexpected length ({} bytes, expected {KEY_LEN})",
          raw.len()
        ));
      }
      let mut key = Zeroizing::new([0u8; KEY_LEN]);
      key.copy_from_slice(&raw);
      *guard = Some(Zeroizing::new(*key));
      Ok(key)
    }
    Err(keyring_core::Error::NoEntry) if create => {
      let generated: [u8; KEY_LEN] = XChaCha20Poly1305::generate_key(&mut OsRng).into();
      let key = Zeroizing::new(generated);
      let encoded = Zeroizing::new(B64.encode(*key));
      entry
        .set_password(&encoded)
        .context("failed to store sptune vault key in OS keyring")?;
      *guard = Some(Zeroizing::new(*key));
      Ok(key)
    }
    Err(e) => Err(anyhow!(
      "failed to read sptune vault key from OS keyring: {e}"
    )),
  }
}

/// Verify the OS keyring is reachable and create/load the vault key upfront during setup.
pub fn ensure_keyring_ready() -> Result<()> {
  let _ = get_or_create_key(true)?;
  Ok(())
}

#[cfg(all(unix, not(miri)))]
pub fn lock_secret_file(path: &Path) {
  let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(windows)]
pub fn lock_secret_file(path: &Path) {
  if let Ok(user) = std::env::var("USERNAME") {
    let _ = std::process::Command::new("icacls")
      .arg(path)
      .arg("/inheritance:r")
      .arg("/grant:r")
      .arg(format!("{user}:(F)"))
      .output();
  }
}

#[cfg(not(any(all(unix, not(miri)), windows)))]
pub fn lock_secret_file(_path: &Path) {}

pub fn read_secret_file(path: &Path, aad: &str) -> Result<String> {
  let raw = fs::read_to_string(path)?;
  if !is_encrypted(&raw) {
    return Ok(raw);
  }
  let key = get_or_create_key(false)?;
  let plaintext = decrypt_with_key(&key, aad.as_bytes(), &raw)?;
  String::from_utf8(plaintext).context("decrypted vault file is not valid UTF-8")
}

fn write_atomic_secret(path: &Path, body: &str) -> Result<()> {
  let tmp = path.with_extension("tmp");
  {
    let mut f = fs::File::create(&tmp)?;
    lock_secret_file(&tmp);
    f.write_all(body.as_bytes())?;
    f.sync_all()?;
  }
  fs::rename(&tmp, path)?;
  lock_secret_file(path);
  Ok(())
}

fn plan_migration(
  raw: &str,
  aad: &[u8],
  key: &[u8; KEY_LEN],
  encrypt: bool,
) -> Result<Option<Zeroizing<String>>> {
  if is_encrypted(raw) == encrypt {
    return Ok(None);
  }
  if encrypt {
    return Ok(Some(Zeroizing::new(encrypt_with_key(
      key,
      aad,
      raw.as_bytes(),
    )?)));
  }
  let plaintext = decrypt_with_key(key, aad, raw)?;
  let text = String::from_utf8(plaintext).map_err(|e| {
    let _ = Zeroizing::new(e.into_bytes());
    anyhow!("decrypted vault file is not valid UTF-8")
  })?;
  Ok(Some(Zeroizing::new(text)))
}

/// Migrate existing secret files between plaintext and `SPTUNE-VAULT-V1`.
/// Validates every file in memory before writing so partial corruption leaves disk untouched.
pub fn migrate_secret_files(files: &[(&Path, &str)], encrypt: bool) -> Result<usize> {
  let mut existing = Vec::new();
  for &(path, aad) in files {
    if path.exists() {
      let raw = Zeroizing::new(fs::read_to_string(path)?);
      existing.push((path, aad, raw));
    }
  }
  if existing.is_empty() {
    return Err(anyhow!("no local credential files found to migrate"));
  }
  let needs_work = existing
    .iter()
    .any(|(_, _, raw)| is_encrypted(raw) != encrypt);
  if !needs_work {
    return Ok(0);
  }
  let key = get_or_create_key(encrypt)?;
  let mut planned = Vec::new();
  for (path, aad, raw) in &existing {
    if let Some(body) = plan_migration(raw, aad.as_bytes(), &key, encrypt)? {
      planned.push((*path, body));
    }
  }
  let count = planned.len();
  for (path, body) in planned {
    write_atomic_secret(path, &body)?;
  }
  Ok(count)
}

pub fn write_secret_file(path: &Path, aad: &str, plaintext: &str, encrypt: bool) -> Result<()> {
  let body = if encrypt {
    let key = get_or_create_key(true)?;
    Zeroizing::new(encrypt_with_key(
      &key,
      aad.as_bytes(),
      plaintext.as_bytes(),
    )?)
  } else {
    Zeroizing::new(plaintext.to_string())
  };
  write_atomic_secret(path, &body)
}

pub fn read_token_file(path: &Path) -> Result<Option<Token>> {
  if !path.exists() {
    return Ok(None);
  }
  let json = read_secret_file(path, ".spotify_token_cache.json")?;
  let token: Token = serde_json::from_str(&json)?;
  Ok(Some(token))
}

pub fn write_token_file(path: &Path, token: &Token, encrypt: bool) -> Result<()> {
  let json = serde_json::to_string(token)?;
  write_secret_file(path, ".spotify_token_cache.json", &json, encrypt)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn fresh_key() -> [u8; KEY_LEN] {
    XChaCha20Poly1305::generate_key(&mut OsRng).into()
  }

  fn other_key(k: &[u8; KEY_LEN]) -> [u8; KEY_LEN] {
    let mut o = fresh_key();
    if o == *k {
      o[0] ^= 0xff;
    }
    o
  }

  #[test]
  fn xchacha20_roundtrip_tamper_and_migration() {
    let key = fresh_key();
    let wrong = other_key(&key);
    let (aad, msg) = (b"client.yml", "client_id: 0123456789abcdef\n");
    let ct1 = encrypt_with_key(&key, aad, msg.as_bytes()).unwrap();
    let ct2 = encrypt_with_key(&key, aad, msg.as_bytes()).unwrap();
    assert!(is_encrypted(&ct1) && ct1 != ct2);
    assert_eq!(decrypt_with_key(&key, aad, &ct1).unwrap(), msg.as_bytes());
    assert!(decrypt_with_key(&wrong, aad, &ct1).is_err());
    assert!(decrypt_with_key(&key, b".spotify_token_cache.json", &ct1).is_err());
    let mut raw = B64
      .decode(ct1.strip_prefix(VAULT_HEADER).unwrap().trim())
      .unwrap();
    let last = raw.len() - 1;
    raw[last] ^= 0x01;
    let bad = format!("{VAULT_HEADER}{}\n", B64.encode(&raw));
    assert!(decrypt_with_key(&key, aad, &bad).is_err());
    assert!(plan_migration(msg, aad, &key, false).unwrap().is_none());
    let enc = plan_migration(msg, aad, &key, true).unwrap().unwrap();
    assert!(is_encrypted(&enc));
    assert!(plan_migration(&enc, aad, &key, true).unwrap().is_none());
    assert!(plan_migration(&enc, aad, &wrong, false).is_err());
    assert!(plan_migration(&enc, b"other", &key, false).is_err());
    assert_eq!(
      &*plan_migration(&enc, aad, &key, false).unwrap().unwrap(),
      msg
    );
  }

  #[test]
  fn tls_provider_prefers_pqc_and_256bit_aead() {
    let p = build_tls_provider();
    assert_eq!(p.kx_groups[0].name(), rustls::NamedGroup::X25519MLKEM768);
    let s: Vec<_> = p.cipher_suites.iter().map(|c| c.suite()).collect();
    assert_eq!(s.len(), 6);
    assert_eq!(s[0], rustls::CipherSuite::TLS13_CHACHA20_POLY1305_SHA256);
    assert_eq!(s[1], rustls::CipherSuite::TLS13_AES_256_GCM_SHA384);
    assert!(!s.contains(&rustls::CipherSuite::TLS13_AES_128_GCM_SHA256));
    assert!(!s.contains(&rustls::CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256));
    assert!(!s.contains(&rustls::CipherSuite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256));
  }
}
