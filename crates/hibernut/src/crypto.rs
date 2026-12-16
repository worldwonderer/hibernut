//! Encryption. Every object hibernut writes (packs, indexes, snapshot lists)
//! is encrypted with age (X25519). The key itself is kept on this computer
//! and, so a new computer can open the backups with nothing to type, next to
//! the backups in each backup location (`hibernut-key`).

use age::secrecy::ExposeSecret;
use anyhow::{Context, Result};
use std::path::Path;

#[derive(Clone)]
pub struct Keys {
    identity: age::x25519::Identity,
    recipient: age::x25519::Recipient,
}

impl Keys {
    pub fn generate() -> Keys {
        let identity = age::x25519::Identity::generate();
        let recipient = identity.to_public();
        Keys { identity, recipient }
    }

    /// Accepts the recovery key as shown to the user (spaces / line breaks allowed).
    pub fn from_recovery_key(s: &str) -> Result<Keys> {
        let cleaned: String = s.split_whitespace().collect::<String>().to_ascii_uppercase();
        let identity: age::x25519::Identity =
            cleaned.parse().map_err(|e: &str| anyhow::anyhow!("{}", crate::t!("恢复密钥无效，请检查是否完整复制：{e}", "Invalid recovery key — make sure it was copied in full: {e}")))?;
        let recipient = identity.to_public();
        Ok(Keys { identity, recipient })
    }

    pub fn recovery_key(&self) -> String {
        self.identity.to_string().expose_secret().to_string()
    }

    pub fn public_key(&self) -> String {
        self.recipient.to_string()
    }

    pub fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
        age::encrypt(&self.recipient, plaintext).with_context(|| crate::t!("加密失败", "Encryption failed"))
    }

    pub fn decrypt(&self, ciphertext: &[u8]) -> Result<Vec<u8>> {
        age::decrypt(&self.identity, ciphertext).with_context(|| crate::t!("解密失败：恢复密钥不匹配，或备份文件已损坏。请核对恢复密钥。", "Decryption failed. Check your recovery key — it doesn't match this backup, or the file is corrupted."))
    }

    pub fn load(path: &Path) -> Result<Option<Keys>> {
        if !path.exists() {
            return Ok(None);
        }
        Ok(Some(Keys::parse(&std::fs::read_to_string(path)?)?))
    }

    /// Read a key file (this computer's, or the copy in a backup location).
    pub fn parse(text: &str) -> Result<Keys> {
        let line = text.lines().find(|l| l.starts_with("AGE-SECRET-KEY-")).with_context(|| crate::t!("密钥文件格式有误", "The key file is malformed"))?;
        Keys::from_recovery_key(line)
    }

    pub fn file_text(&self) -> String {
        format!(
            "# hibernut key: it opens the backups stored next to it. Anyone with this file and the backups can read them.\n# public: {}\n{}\n",
            self.public_key(),
            self.recovery_key()
        )
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        crate::util::write_atomic(path, self.file_text().as_bytes())?;
        crate::config::restrict_permissions(path);
        Ok(())
    }
}

/// Group a recovery key for display: "AGE-SECRET-KEY-1QQQ… " in blocks of 8.
pub fn pretty_recovery_key(k: &str) -> String {
    let body = k.trim_start_matches("AGE-SECRET-KEY-");
    let blocks: Vec<String> = body.as_bytes().chunks(8).map(|c| String::from_utf8_lossy(c).to_string()).collect();
    format!("AGE-SECRET-KEY-{}", blocks.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_and_recover() {
        let k = Keys::generate();
        let c = k.encrypt(b"hello").unwrap();
        assert_eq!(k.decrypt(&c).unwrap(), b"hello");
        let pretty = pretty_recovery_key(&k.recovery_key());
        let k2 = Keys::from_recovery_key(&pretty.to_lowercase()).unwrap();
        assert_eq!(k2.decrypt(&c).unwrap(), b"hello");
        let other = Keys::generate();
        assert!(other.decrypt(&c).is_err());
    }
}
