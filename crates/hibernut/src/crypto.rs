//! Encryption. Every object hibernut writes (packs, indexes, snapshot lists)
//! is encrypted with age (X25519). The key itself never leaves this computer.
//! So that a new computer can open the backups, each backup location has a copy
//! of it that is encrypted with the backup passphrase (`hibernut-key.age`).

use age::secrecy::{ExposeSecret, SecretString};
use age::DecryptError;
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Shortest backup passphrase. Whoever can read a backup location can try
/// passphrases on their own computer, as many as they like.
pub const PASSPHRASE_MIN: usize = 8;

/// scrypt work for one try: 2^18 takes about a second and 256 MB. Debug builds
/// are only for tests.
const WORK: u8 = if cfg!(debug_assertions) { 2 } else { 18 };

/// The most work a file from a backup location may ask for, which takes 1 GB.
const WORK_MAX: u8 = 20;

/// Why a key can't be used yet. Front ends tell them apart by `code`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyError {
    /// New backups: a passphrase has to be chosen first.
    PassphraseNew,
    /// There are backups already, under another key: theirs is needed.
    PassphraseExisting,
    PassphraseWrong,
    PassphraseShort,
    /// There are backups under another key, and no wrapped copy of it.
    NoWrappedKey,
    /// Nobody has confirmed yet that the recovery key is saved.
    RecoveryKeyUnconfirmed,
}

impl KeyError {
    pub fn code(self) -> &'static str {
        match self {
            KeyError::PassphraseNew => "passphrase_new",
            KeyError::PassphraseExisting => "passphrase_existing",
            KeyError::PassphraseWrong => "passphrase_wrong",
            KeyError::PassphraseShort => "passphrase_short",
            KeyError::NoWrappedKey => "no_wrapped_key",
            KeyError::RecoveryKeyUnconfirmed => "recovery_key_unconfirmed",
        }
    }
    pub fn of(e: &anyhow::Error) -> Option<KeyError> {
        e.downcast_ref().copied()
    }
}

impl std::fmt::Display for KeyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&match self {
            KeyError::PassphraseNew => crate::t!(
                "请先设置备份密码（至少 {PASSPHRASE_MIN} 个字符）。以后在其他电脑上打开这些备份，需要它或恢复密钥",
                "Set a backup passphrase first (at least {PASSPHRASE_MIN} characters). Opening these backups on another computer takes it or the recovery key"
            ),
            KeyError::PassphraseExisting => crate::t!("这里已经有备份了，请输入它的备份密码", "There are backups here already. Enter their backup passphrase"),
            KeyError::PassphraseWrong => crate::t!("备份密码不对，没有做任何改动", "Wrong backup passphrase. Nothing was changed"),
            KeyError::PassphraseShort => crate::t!("备份密码太短，至少要 {PASSPHRASE_MIN} 个字符", "The backup passphrase is too short. Use at least {PASSPHRASE_MIN} characters"),
            KeyError::NoWrappedKey => crate::t!(
                "这里的备份没有可用的密钥文件，用备份密码打不开。请在原来的电脑上运行 `hibernut key passphrase`，或在这台电脑上运行 `hibernut key recover` 输入恢复密钥，然后重新添加",
                "The backups here have no usable key file, so a passphrase can't open them. Run `hibernut key passphrase` on the first computer, or `hibernut key recover` on this one to enter the recovery key, then add this location again"
            ),
            KeyError::RecoveryKeyUnconfirmed => crate::t!(
                "归档会移除原文件，所以要先由用户本人保存恢复密钥：在 hibernut 窗口里，或在自己的终端里运行 `hibernut key export <文件>`",
                "Archiving removes the original files, so the user has to save the recovery key first: in the hibernut window, or with `hibernut key export <file>` in their own terminal"
            ),
        })
    }
}

impl std::error::Error for KeyError {}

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

    /// Read this computer's key file.
    pub fn parse(text: &str) -> Result<Keys> {
        let line = text.lines().find(|l| l.starts_with("AGE-SECRET-KEY-")).with_context(|| crate::t!("密钥文件格式有误", "The key file is malformed"))?;
        Keys::from_recovery_key(line)
    }

    pub fn file_text(&self) -> String {
        format!(
            "# hibernut recovery key: anyone with this file and your backups can read them. Keep it private.\n# public: {}\n{}\n",
            self.public_key(),
            self.recovery_key()
        )
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        crate::util::write_atomic(path, self.file_text().as_bytes())?;
        Ok(())
    }
}

/// The key, encrypted with the backup passphrase. All of a user's computers
/// and backup locations end up with the newest one (see `Engine::share_key`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrappedKey {
    v: u32,
    pub public_key: String,
    /// When the passphrase was set (ms), later than any before.
    pub updated: i64,
    /// Armored age file: scrypt, then the recovery key.
    key: String,
    /// Made with the key itself. Without it, anyone who can write to a backup
    /// location could replace the copies everywhere by a "newer" useless one.
    mac: String,
}

/// What was typed or piped, without the line end. Nothing else is changed: the
/// same text has to be entered elsewhere. An accented letter typed as two
/// code points is another text than the single one; keyboards give the latter.
fn typed(passphrase: &str) -> &str {
    passphrase.trim_end_matches(['\r', '\n'])
}

/// Only for a new passphrase.
pub fn check_length(passphrase: &str) -> Result<()> {
    ensure!(typed(passphrase).chars().count() >= PASSPHRASE_MIN, KeyError::PassphraseShort);
    Ok(())
}

impl WrappedKey {
    pub fn new(keys: &Keys, passphrase: &str, updated: i64) -> Result<WrappedKey> {
        check_length(passphrase)?;
        let mut to = age::scrypt::Recipient::new(SecretString::from(typed(passphrase).to_string()));
        to.set_work_factor(WORK);
        let key = age::encrypt_and_armor(&to, keys.recovery_key().as_bytes()).with_context(|| crate::t!("加密失败", "Encryption failed"))?;
        let mut w = WrappedKey { v: 1, public_key: keys.public_key(), updated, key, mac: String::new() };
        w.mac = w.mac_by(keys).to_hex().to_string();
        Ok(w)
    }

    /// None if it's damaged, or something else.
    pub fn parse(b: &[u8]) -> Option<WrappedKey> {
        if b.len() > 64 * 1024 {
            return None;
        }
        serde_json::from_slice(b).ok().filter(|w: &WrappedKey| w.v == 1)
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(self)?)
    }

    fn mac_by(&self, keys: &Keys) -> blake3::Hash {
        let k = blake3::derive_key("hibernut 2026-12-30 wrapped key", keys.recovery_key().as_bytes());
        blake3::keyed_hash(&k, format!("{}\n{}\n{}\n{}", self.v, self.public_key, self.updated, self.key).as_bytes())
    }

    /// It holds this key, unchanged since a computer with this key made it.
    pub fn is_of(&self, keys: &Keys) -> bool {
        self.public_key == keys.public_key() && blake3::Hash::from_hex(&self.mac).is_ok_and(|m| m == self.mac_by(keys))
    }

    /// Of two made at the same time, every computer has to choose the same one.
    pub fn newer_than(&self, other: &WrappedKey) -> bool {
        (self.updated, &self.key) > (other.updated, &other.key)
    }

    pub fn open(&self, passphrase: &str) -> Result<Keys> {
        let mut by = age::scrypt::Identity::new(SecretString::from(typed(passphrase).to_string()));
        by.set_max_work_factor(WORK_MAX);
        let text = match age::decrypt(&by, self.key.as_bytes()) {
            Ok(t) => t,
            Err(DecryptError::DecryptionFailed | DecryptError::KeyDecryptionFailed) => bail!(KeyError::PassphraseWrong),
            Err(_) => bail!(KeyError::NoWrappedKey),
        };
        Keys::from_recovery_key(&String::from_utf8_lossy(&text)).ok().filter(|k| self.is_of(k)).context(KeyError::NoWrappedKey)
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

    #[test]
    fn wrapped_key() {
        let k = Keys::generate();
        let w = WrappedKey::new(&k, "correct horse\n", 5).unwrap();
        let bytes = w.to_bytes().unwrap();
        assert!(!String::from_utf8_lossy(&bytes).to_uppercase().contains("AGE-SECRET-KEY"));
        assert!(String::from_utf8_lossy(&bytes).contains("BEGIN AGE ENCRYPTED FILE"));
        let w = WrappedKey::parse(&bytes).unwrap();
        assert!(w.is_of(&k) && !w.is_of(&Keys::generate()));
        for same in ["correct horse", "correct horse\r\n"] {
            assert_eq!(w.open(same).unwrap().public_key(), k.public_key());
        }
        for wrong in ["correct horsf", "correct horse ", " correct horse", ""] {
            assert_eq!(KeyError::of(&w.open(wrong).err().unwrap()), Some(KeyError::PassphraseWrong), "{wrong:?}");
        }
        // Characters, not bytes.
        assert_eq!(KeyError::of(&WrappedKey::new(&k, "一二三四五六七\n", 5).unwrap_err()), Some(KeyError::PassphraseShort));
        assert!(WrappedKey::new(&k, "一二三四五六七八", 5).is_ok());
    }

    #[test]
    fn a_tampered_wrapped_key_is_no_good() {
        let k = Keys::generate();
        let w = WrappedKey::new(&k, "correct horse", 5).unwrap();
        for bad in [WrappedKey { updated: i64::MAX, ..w.clone() }, WrappedKey { key: "junk".into(), ..w.clone() }, WrappedKey { mac: String::new(), ..w.clone() }] {
            assert!(!bad.is_of(&k));
            assert_eq!(KeyError::of(&bad.open("correct horse").err().unwrap()), Some(KeyError::NoWrappedKey));
        }
        for junk in [&b""[..], b"{}", b"AGE-SECRET-KEY-1", &[b' '; 70_000]] {
            assert!(WrappedKey::parse(junk).is_none());
        }
        // One that asks for hours of work is turned down before any is done.
        let mut to = age::scrypt::Recipient::new(SecretString::from("correct horse".to_string()));
        to.set_work_factor(3);
        let costly = age::encrypt_and_armor(&to, b"x").unwrap();
        use age::armor::ArmoredReader;
        use std::io::Read;
        let mut raw = vec![];
        ArmoredReader::new(costly.as_bytes()).read_to_end(&mut raw).unwrap();
        let at = raw.windows(3).position(|b| b == b" 3\n").unwrap();
        raw.splice(at..at + 2, *b" 40");
        let costly = WrappedKey { key: String::from_utf8_lossy(&raw).into_owned(), ..w };
        let bad = age::decrypt(&{ let mut i = age::scrypt::Identity::new(SecretString::from("correct horse".to_string())); i.set_max_work_factor(WORK_MAX); i }, &raw).unwrap_err();
        assert!(matches!(bad, DecryptError::ExcessiveWork { required: 40, .. }), "{bad}");
        assert_eq!(KeyError::of(&costly.open("correct horse").err().unwrap()), Some(KeyError::NoWrappedKey));
    }
}
