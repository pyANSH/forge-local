//! Values are sealed with ChaCha20-Poly1305. The key lives in the operating system's keychain; where there is none
//! (WSL, a server), it lives in an owner-only file and `forge doctor` says so.

use anyhow::{Context, Result, anyhow, bail};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use std::path::Path;

pub fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|e| anyhow!("no random source: {e}"))?;
    Ok(bytes)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok()).collect()
}

pub struct Vault {
    cipher: ChaCha20Poly1305,
    pub key_place: &'static str,
}

impl Vault {
    /// `has_values`: sealed values already exist, so a missing key is an error and never replaced by a new one.
    pub fn open(dir: &Path, has_values: bool) -> Result<Self> {
        let (stored, key_place) = keystore::read(dir)?;
        let key = match stored {
            Some(text) => unhex(text.trim()).filter(|k| k.len() == 32).context("the vault key is damaged")?,
            None if has_values => bail!("the vault key is missing from the {key_place}, so saved values can't be opened. Restore it; Forge made no new key."),
            None => {
                let key = random::<32>()?;
                keystore::write(dir, &hex(&key))?;
                key.to_vec()
            }
        };
        Ok(Self { cipher: ChaCha20Poly1305::new(Key::from_slice(&key)), key_place })
    }

    pub fn with_key(text: &str) -> Result<Self> {
        let key = unhex(text).filter(|k| k.len() == 32).context("the vault key is damaged")?;
        Ok(Self { cipher: ChaCha20Poly1305::new(Key::from_slice(&key)), key_place: "" })
    }

    /// `place` ties a sealed value to its environment, app and name: copied anywhere else, it won't open.
    pub fn seal(&self, plain: &str, place: &str) -> Result<String> {
        let nonce = random::<12>()?;
        let sealed = self
            .cipher
            .encrypt(Nonce::from_slice(&nonce), Payload { msg: plain.as_bytes(), aad: place.as_bytes() })
            .map_err(|_| anyhow!("could not seal a value"))?;
        Ok(format!("{}{}", hex(&nonce), hex(&sealed)))
    }

    pub fn unseal(&self, sealed: &str, place: &str) -> Result<String> {
        let bytes = unhex(sealed).filter(|b| b.len() > 12).context("a saved value is damaged")?;
        let plain = self
            .cipher
            .decrypt(Nonce::from_slice(&bytes[..12]), Payload { msg: &bytes[12..], aad: place.as_bytes() })
            .map_err(|_| anyhow!("a saved value can't be opened with this vault key"))?;
        Ok(String::from_utf8(plain)?)
    }
}

#[cfg(any(target_os = "macos", windows))]
mod keystore {
    use super::*;
    const PLACE: &str = "system keychain";

    fn entry() -> Result<keyring::Entry> {
        // Tests and portable setups point FORGE_HOME elsewhere; each folder gets its own key.
        Ok(keyring::Entry::new("forge", &format!("vault:{}", crate::model::data_dir()?.display()))?)
    }
    pub fn read(_: &Path) -> Result<(Option<String>, &'static str)> {
        match entry()?.get_password() {
            Ok(key) => Ok((Some(key), PLACE)),
            Err(keyring::Error::NoEntry) => Ok((None, PLACE)),
            Err(e) => bail!("the {PLACE} refused: {e}"),
        }
    }
    pub fn write(_: &Path, key: &str) -> Result<()> {
        Ok(entry()?.set_password(key)?)
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod keystore {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    const KEYCHAIN: &str = "system keychain";
    const FILE: &str = "owner-only key file";

    fn attributes(dir: &Path) -> [String; 4] {
        ["service".into(), "forge".into(), "home".into(), dir.display().to_string()]
    }
    /// The file wins when it exists, so a keychain that appears later never hides values sealed before it.
    pub fn read(dir: &Path) -> Result<(Option<String>, &'static str)> {
        match std::fs::read_to_string(dir.join("vault.key")) {
            Ok(key) => return Ok((Some(key), FILE)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => bail!("vault.key can't be read: {e}"),
        }
        match Command::new("secret-tool").arg("lookup").args(attributes(dir)).output() {
            Ok(out) if out.status.success() && !out.stdout.is_empty() => Ok((Some(String::from_utf8(out.stdout)?), KEYCHAIN)),
            _ => Ok((None, FILE)),
        }
    }
    pub fn write(dir: &Path, key: &str) -> Result<()> {
        if let Ok(mut child) = Command::new("secret-tool")
            .args(["store", "--label=Forge vault key"])
            .args(attributes(dir))
            .stdin(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            child.stdin.take().context("secret-tool")?.write_all(key.as_bytes())?;
            if child.wait()?.success() {
                return Ok(());
            }
        }
        crate::model::write_private(&dir.join("vault.key"), key.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_opens_only_in_its_own_place() {
        let vault = Vault { cipher: ChaCha20Poly1305::new(Key::from_slice(&[7; 32])), key_place: "test" };
        let sealed = vault.seal("s3cret\nline two", "env1/api/KEY").unwrap();
        assert!(!sealed.contains("s3cret"));
        assert_eq!(vault.unseal(&sealed, "env1/api/KEY").unwrap(), "s3cret\nline two");
        assert!(vault.unseal(&sealed, "env2/api/KEY").is_err());
        assert!(vault.unseal("zz", "env1/api/KEY").is_err());
    }
}
