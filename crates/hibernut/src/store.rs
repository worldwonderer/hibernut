//! The backup store: content-defined chunks, deduplicated, packed together
//! and compressed with a long zstd window (sessions repeat a lot of text
//! across files, which per-file gzip can't see), then encrypted.
//!
//! Layout (same in every destination):
//!
//! ```text
//! hibernut.json                  format + public key (not secret)
//! hibernut-key.age               the key, encrypted with the backup passphrase (only in destinations)
//! hibernut-place                 random, tells one destination from another
//! packs/<xx>/<pack-id>           age(zstd(chunk ‖ chunk ‖ …))
//! index/<pack-id>                age(json: chunk → offset, length)
//! snapshots/<device>/<snap-id>   age(json Manifest)
//! devices/<device>               age(json Device)
//! deleted/<device>-<time id>     age(json [snapshot and pack ids])
//! ```
//!
//! A sync never takes something for deleted because it isn't here: this
//! computer may have lost its data, run from an older copy of it, or share it
//! with another one. Only what a `deleted/` record lists is removed. Records
//! travel to every destination, and a listed pack goes only once no snapshot
//! needs it (see `Engine::sync_one`).

use crate::agents::{FileStat, Meta};
use crate::backend::Backend;
use crate::crypto::{Keys, WrappedKey};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const WRAPPED_KEY_FILE: &str = "hibernut-key.age";
const PLACE_FILE: &str = "hibernut-place";
pub const PACK_TARGET: usize = 32 * 1024 * 1024;
pub const CHUNK_MIN: u32 = 16 * 1024;
pub const CHUNK_AVG: u32 = 64 * 1024;
pub const CHUNK_MAX: u32 = 512 * 1024;
const WINDOW_LOG: u32 = 27;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoInfo {
    pub format: u32,
    pub public_key: String,
    pub created: i64,
    pub app: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    #[serde(flatten)]
    pub stat: FileStat,
    /// blake3 of the whole file.
    pub hash: String,
    pub chunks: Vec<String>,
    #[serde(default)]
    pub mode: u32,
}

/// One saved version of one session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub id: String,
    pub device: String,
    pub device_name: String,
    pub created: i64,
    pub agent: String,
    pub root: String,
    pub session_id: String,
    pub fingerprint: String,
    pub meta: Meta,
    pub files: Vec<FileEntry>,
    /// "auto", "manual", "archive", "external-change".
    pub reason: String,
    #[serde(default)]
    pub pinned: bool,
    /// What a Codex session goes on from that isn't in it (`codex::needs`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
}

impl Manifest {
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.stat.size).sum()
    }
    pub fn mtime(&self) -> i64 {
        self.files.iter().map(|f| f.stat.mtime).max().unwrap_or(self.created)
    }
    /// The names of its files, without links.
    pub fn rels(&self) -> Vec<String> {
        self.files.iter().filter(|f| f.stat.link.is_none()).map(|f| f.stat.rel.clone()).collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub os: String,
    pub updated: i64,
}

#[derive(Serialize, Deserialize)]
struct PackIndex {
    pack: String,
    raw: u64,
    chunks: Vec<(String, u64, u64)>,
}

pub struct Store {
    pub local: Box<dyn Backend>,
    pub remotes: Vec<Box<dyn Backend>>,
    keys: Keys,
    level: i32,
    cache: Mutex<Vec<(String, Arc<Vec<u8>>)>>,
    /// Upload each new pack to every destination as soon as it's written and
    /// drop the local copy, so backing up never fills this computer's disk.
    pub offload: AtomicBool,
}

/// The wrapped key in a destination; None if there is none, or it's damaged.
pub fn wrapped_key_in(remote: &dyn Backend) -> Result<Option<WrappedKey>> {
    if !remote.exists(WRAPPED_KEY_FILE)? {
        return Ok(None);
    }
    Ok(WrappedKey::parse(&remote.get(WRAPPED_KEY_FILE)?))
}

/// Tells one destination from another.
pub fn place_of(remote: &dyn Backend) -> Result<String> {
    Ok(String::from_utf8_lossy(&remote.get(PLACE_FILE)?).into_owned())
}

pub fn pack_key(id: &str) -> String {
    let rand_part = id.rsplit('-').next().unwrap_or(id);
    format!("packs/{}/{}", &rand_part[..2.min(rand_part.len())], id)
}

impl Store {
    pub fn new(local: Box<dyn Backend>, remotes: Vec<Box<dyn Backend>>, keys: Keys, level: i32) -> Result<Store> {
        let s = Store { local, remotes, keys, level, cache: Mutex::new(vec![]), offload: AtomicBool::new(false) };
        s.ensure_info()?;
        Ok(s)
    }

    fn ensure_info(&self) -> Result<()> {
        if self.local.exists("hibernut.json")? {
            let info: RepoInfo = serde_json::from_slice(&self.local.get("hibernut.json")?)?;
            anyhow::ensure!(
                info.public_key == self.keys.public_key(),
                "{}",
                crate::t!(
                    "本机备份库使用了另一把恢复密钥。请运行 `hibernut key recover` 输入原恢复密钥。",
                    "This local backup store uses a different recovery key. Run `hibernut key recover` and enter that recovery key."
                )
            );
            return Ok(());
        }
        let info = RepoInfo { format: 1, public_key: self.keys.public_key(), created: crate::util::now_ms(), app: "hibernut".into() };
        self.local.put("hibernut.json", &serde_json::to_vec_pretty(&info)?)?;
        Ok(())
    }

    pub fn keys(&self) -> &Keys {
        &self.keys
    }

    /// Encrypt and write an object to the local store.
    pub fn put_object(&self, key: &str, plaintext: &[u8]) -> Result<()> {
        let c = self.keys.encrypt(plaintext)?;
        self.local.put(key, &c)
    }

    /// Fetch raw bytes from this computer, else from a destination. Nothing
    /// fetched from a destination is kept here unless asked (`ensure_local`).
    pub fn fetch_raw(&self, key: &str) -> Result<Vec<u8>> {
        if let Ok(b) = self.local.get(key) {
            return Ok(b);
        }
        let mut last_err = None;
        for r in &self.remotes {
            match r.get(key) {
                Ok(b) => return Ok(b),
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| anyhow::anyhow!("{}", crate::t!("找不到备份文件：{key}，请检查备份位置", "Backup file not found: {key} — check your backup location"))))
    }

    /// Make sure a destination holds this store's key (or claim it for us).
    pub fn check_remote(&self, remote: &dyn Backend) -> Result<()> {
        if remote.exists("hibernut.json")? {
            let info: RepoInfo = serde_json::from_slice(&remote.get("hibernut.json")?)?;
            anyhow::ensure!(
                info.public_key == self.keys.public_key(),
                "{}",
                crate::t!(
                    "{} 里已有另一把恢复密钥的备份。请换一个文件夹，或移除这个备份位置再重新添加，并输入它的备份密码。",
                    "{} already has backups from a different recovery key. Pick another folder, or remove this backup location and add it again with its backup passphrase.",
                    remote.label()
                )
            );
        } else {
            remote.put("hibernut.json", &self.local.get("hibernut.json")?)?;
        }
        if !remote.exists(PLACE_FILE)? {
            remote.put(PLACE_FILE, uuid::Uuid::new_v4().to_string().as_bytes())?;
        }
        Ok(())
    }

    pub fn pack_is_local(&self, id: &str) -> bool {
        self.local.exists(&pack_key(id)).unwrap_or(false)
    }

    /// Keep a pack's list here too, if it can be had: without it, nobody can
    /// read this copy once the destination is gone.
    pub fn ensure_list(&self, id: &str) -> Result<()> {
        let k = format!("index/{id}");
        if !self.local.exists(&k)? {
            if let Ok(list) = self.fetch_raw(&k) {
                self.local.put(&k, &list)?;
            }
        }
        Ok(())
    }

    /// Bring a pack back onto this computer (for sessions kept here).
    pub fn ensure_local(&self, id: &str) -> Result<u64> {
        let k = pack_key(id);
        if self.local.exists(&k)? {
            return Ok(0);
        }
        let b = self.fetch_raw(&k).with_context(|| crate::t!("找不到备份包 {id}，请检查备份位置", "Backup pack {id} not found — check your backup location"))?;
        self.ensure_list(id)?;
        self.local.put(&k, &b)?;
        Ok(b.len() as u64)
    }

    /// Drop this computer's copy of a pack that the destinations hold.
    pub fn evict(&self, id: &str) -> Result<()> {
        self.local.delete(&pack_key(id))?;
        self.cache.lock().unwrap().retain(|(k, _)| k != id);
        Ok(())
    }

    pub fn get_object(&self, key: &str) -> Result<Vec<u8>> {
        let c = self.fetch_raw(key)?;
        self.keys.decrypt(&c)
    }

    /// Compress + encrypt a pack and its index; returns stored size.
    pub fn write_pack(&self, id: &str, raw: &[u8], entries: &[(String, u64, u64)]) -> Result<u64> {
        let mut enc = zstd::stream::Encoder::new(Vec::with_capacity(raw.len() / 4), self.level)?;
        enc.long_distance_matching(true)?;
        enc.window_log(WINDOW_LOG)?;
        enc.include_checksum(true)?;
        enc.write_all(raw)?;
        let compressed = enc.finish()?;
        let sealed = self.keys.encrypt(&compressed)?;
        let pk = pack_key(id);
        let ik = format!("index/{id}");
        // The list first: a pack without one would never be cleaned up.
        self.local.put(&ik, &self.seal_pack_index(id, raw.len() as u64, entries.to_vec())?)?;
        self.local.put(&pk, &sealed)?;
        if self.offload.load(Ordering::Relaxed) && !self.remotes.is_empty() {
            // Any failure just leaves the local copy; the next sync uploads it.
            let idx_sealed = self.local.get(&ik)?;
            let all = self.remotes.iter().all(|r| r.put(&pk, &sealed).and_then(|_| r.put(&ik, &idx_sealed)).is_ok());
            if all {
                self.local.delete(&pk)?;
            }
        }
        Ok(sealed.len() as u64)
    }

    fn open_pack(&self, sealed: &[u8]) -> Result<Vec<u8>> {
        let compressed = self.keys.decrypt(sealed)?;
        let mut dec = zstd::stream::Decoder::new(&compressed[..])?;
        dec.window_log_max(WINDOW_LOG + 1)?;
        let mut raw = Vec::new();
        dec.read_to_end(&mut raw).with_context(|| crate::t!("备份包解压失败", "Couldn't decompress the backup pack"))?;
        Ok(raw)
    }

    /// Replace a pack that is damaged here by a whole one, if a destination
    /// has that. An error if that can't be told now.
    pub fn mend_pack(&self, id: &str) -> Result<Option<Arc<Vec<u8>>>> {
        let k = pack_key(id);
        let mut unknown = None;
        for r in &self.remotes {
            let sealed = match r.exists(&k).and_then(|there| there.then(|| r.get(&k)).transpose()) {
                Ok(Some(sealed)) => sealed,
                Ok(None) => continue,
                Err(e) => {
                    unknown.get_or_insert(e);
                    continue;
                }
            };
            if let Ok(raw) = self.open_pack(&sealed) {
                self.local.put(&k, &sealed)?;
                return Ok(Some(Arc::new(raw)));
            }
        }
        unknown.map_or(Ok(None), Err)
    }

    /// Decrypted, decompressed pack contents (small LRU cache).
    pub fn read_pack(&self, id: &str) -> Result<Arc<Vec<u8>>> {
        {
            let mut c = self.cache.lock().unwrap();
            if let Some(pos) = c.iter().position(|(k, _)| k == id) {
                let item = c.remove(pos);
                let v = item.1.clone();
                c.push(item);
                return Ok(v);
            }
        }
        let sealed = self.fetch_raw(&pack_key(id)).with_context(|| crate::t!("找不到备份包 {id}，请检查备份位置", "Backup pack {id} not found — check your backup location"))?;
        let raw = Arc::new(self.open_pack(&sealed)?);
        let mut c = self.cache.lock().unwrap();
        c.push((id.to_string(), raw.clone()));
        if c.len() > 3 {
            c.remove(0);
        }
        Ok(raw)
    }

    pub fn read_pack_index(&self, id: &str) -> Result<(u64, Vec<(String, u64, u64)>)> {
        self.open_pack_index(&self.fetch_raw(&format!("index/{id}"))?)
    }

    /// The `index/…` object of a pack.
    pub fn seal_pack_index(&self, id: &str, raw: u64, chunks: Vec<(String, u64, u64)>) -> Result<Vec<u8>> {
        self.keys.encrypt(&serde_json::to_vec(&PackIndex { pack: id.to_string(), raw, chunks })?)
    }

    /// What a pack holds, from its `index/…` object: raw size, chunks.
    pub fn open_pack_index(&self, sealed: &[u8]) -> Result<(u64, Vec<(String, u64, u64)>)> {
        let idx: PackIndex = serde_json::from_slice(&self.keys.decrypt(sealed)?)?;
        Ok((idx.raw, idx.chunks))
    }

    pub fn write_manifest(&self, m: &Manifest) -> Result<()> {
        self.put_object(&format!("snapshots/{}/{}", m.device, m.id), &serde_json::to_vec(m)?)
    }

    pub fn delete_manifest(&self, device: &str, id: &str) -> Result<()> {
        self.local.delete(&format!("snapshots/{device}/{id}"))
    }

    /// The passages and vectors of one session, for the user's other computers.
    /// `memory/` is only the old name of the search index (see `SCHEMA` in index.rs).
    pub fn write_recall_pack(&self, device: &str, pack_id: &str, raw: &[u8]) -> Result<u64> {
        let compressed = zstd::bulk::compress(raw, self.level)?;
        let sealed = self.keys.encrypt(&compressed)?;
        self.local.put(&format!("memory/{device}/{pack_id}"), &sealed)?;
        Ok(sealed.len() as u64)
    }

    pub fn open_recall_pack(&self, sealed: &[u8]) -> Result<Vec<u8>> {
        let compressed = self.keys.decrypt(sealed)?;
        zstd::decode_all(&compressed[..]).with_context(|| crate::t!("搜索索引包解压失败", "Couldn't decompress the search index pack"))
    }

    pub fn has_recall_pack(&self, device: &str, snap_id: &str) -> bool {
        let prefix = format!("memory/{device}/{snap_id}");
        self.local
            .list(&format!("memory/{device}"))
            .map(|keys| keys.iter().any(|k| *k == prefix || k.starts_with(&format!("{prefix}-"))))
            .unwrap_or(false)
    }

    pub fn delete_recall_packs(&self, device: &str, snap_id: &str) -> Result<()> {
        let prefix = format!("memory/{device}/{snap_id}");
        for k in self.local.list(&format!("memory/{device}"))? {
            if k == prefix || k.starts_with(&format!("{prefix}-")) {
                let _ = self.local.delete(&k);
            }
        }
        Ok(())
    }

    pub fn delete_other_recall_packs(&self, device: &str, snap_id: &str, keep_pack_id: &str) -> Result<()> {
        let prefix = format!("memory/{device}/{snap_id}");
        let keep_key = format!("memory/{device}/{keep_pack_id}");
        for k in self.local.list(&format!("memory/{device}"))? {
            if (k == prefix || k.starts_with(&format!("{prefix}-"))) && k != keep_key {
                let _ = self.local.delete(&k);
            }
        }
        Ok(())
    }

    pub fn write_device(&self, d: &DeviceInfo) -> Result<()> {
        self.put_object(&format!("devices/{}", d.id), &serde_json::to_vec(d)?)
    }

    pub fn delete_pack(&self, id: &str) -> Result<()> {
        self.local.delete(&pack_key(id))?;
        self.local.delete(&format!("index/{id}"))?;
        self.cache.lock().unwrap().retain(|(k, _)| k != id);
        Ok(())
    }
}

/// Collects new chunks until a pack is full.
pub struct Packer {
    pub device: String,
    buf: Vec<u8>,
    entries: Vec<(String, u64, u64)>,
    pending: HashMap<String, ()>,
}

pub struct FlushedPack {
    pub id: String,
    pub stored: u64,
    pub raw: u64,
    pub entries: Vec<(String, u64, u64)>,
}

impl Packer {
    pub fn new(device: &str) -> Packer {
        Packer { device: device.to_string(), buf: Vec::new(), entries: vec![], pending: HashMap::new() }
    }
    pub fn has(&self, hash: &str) -> bool {
        self.pending.contains_key(hash)
    }
    pub fn add(&mut self, hash: String, data: &[u8]) {
        let off = self.buf.len() as u64;
        self.buf.extend_from_slice(data);
        self.entries.push((hash.clone(), off, data.len() as u64));
        self.pending.insert(hash, ());
    }
    pub fn is_full(&self) -> bool {
        self.buf.len() >= PACK_TARGET
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn flush(&mut self, store: &Store) -> Result<Option<FlushedPack>> {
        if self.entries.is_empty() {
            return Ok(None);
        }
        let id = format!("{}-{}", self.device, &uuid::Uuid::new_v4().simple().to_string()[..20]);
        let stored = store.write_pack(&id, &self.buf, &self.entries)?;
        let out = FlushedPack { id, stored, raw: self.buf.len() as u64, entries: std::mem::take(&mut self.entries) };
        self.buf.clear();
        self.pending.clear();
        Ok(Some(out))
    }
}

/// Split a reader into content-defined chunks: (blake3 hex, bytes).
pub fn chunk_reader<R: Read>(r: R, mut each: impl FnMut(String, Vec<u8>) -> Result<()>) -> Result<String> {
    let mut whole = blake3::Hasher::new();
    let cdc = fastcdc::v2020::StreamCDC::new(r, CHUNK_MIN, CHUNK_AVG, CHUNK_MAX);
    for chunk in cdc {
        let chunk = chunk.map_err(|e| anyhow::anyhow!("{}", crate::t!("读取文件失败，请检查路径和权限：{e}", "Couldn't read file — check path and permissions: {e}")))?;
        whole.update(&chunk.data);
        let h = blake3::hash(&chunk.data).to_hex().to_string();
        each(h, chunk.data)?;
    }
    Ok(whole.finalize().to_hex().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::LocalBackend;

    #[test]
    fn pack_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(Box::new(LocalBackend::new(dir.path().into(), "本机")), vec![], Keys::generate(), 3).unwrap();
        let mut p = Packer::new("dev1");
        let data: Vec<u8> = (0..300_000u32).flat_map(|i| (i % 251).to_le_bytes()).collect();
        let mut hashes = vec![];
        let whole = chunk_reader(&data[..], |h, d| {
            if !p.has(&h) {
                p.add(h.clone(), &d);
            }
            hashes.push(h);
            Ok(())
        })
        .unwrap();
        assert_eq!(whole, blake3::hash(&data).to_hex().to_string());
        let fp = p.flush(&store).unwrap().unwrap();
        assert!(fp.stored < fp.raw);
        let raw = store.read_pack(&fp.id).unwrap();
        let mut rebuilt = vec![];
        for h in &hashes {
            let (_, off, len) = fp.entries.iter().find(|e| &e.0 == h).unwrap();
            rebuilt.extend_from_slice(&raw[*off as usize..(*off + *len) as usize]);
        }
        assert_eq!(rebuilt, data);
        let (rawlen, entries) = store.read_pack_index(&fp.id).unwrap();
        assert_eq!(rawlen, fp.raw);
        assert_eq!(entries.len(), fp.entries.len());
    }

    #[test]
    fn wrong_key_rejected() {
        let dir = tempfile::tempdir().unwrap();
        Store::new(Box::new(LocalBackend::new(dir.path().into(), "本机")), vec![], Keys::generate(), 3).unwrap();
        assert!(Store::new(Box::new(LocalBackend::new(dir.path().into(), "本机")), vec![], Keys::generate(), 3).is_err());
    }
}
