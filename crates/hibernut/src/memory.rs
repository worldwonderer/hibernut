//! Verbatim bilingual semantic + lexical memory across Claude Code, Codex, and Antigravity.
//!
//! Design principles:
//! 1. Verbatim deterministic chunking over `Engine::transcript` (works identically
//!    for `Local`, `Archived`, `Moved`, `Gone`, and `Remote` sessions) — zero LLM
//!    summarization loss, balanced code fences, exact 1-based `turn_start..=turn_end`.
//! 2. Double secret redaction: `redact::sanitize_memory` (`strip_blobs` + `mask`)
//!    runs before chunking, FTS tokenization, embedding, SQLite storage, and encrypted
//!    pack creation, and `redact::mask` runs again before returning any recall hit.
//! 3. On-demand local neural embedding via pure-Rust `candle` (`XLMRobertaModel` and
//!    `BertModel`) with `int8` L2-normalized vector quantization, graceful BM25-only
//!    degradation before model download, and deterministic `HIBERNUT_MEMORY_TEST_EMBEDDER=1`
//!    for fast offline unit/E2E testing.
//! 4. Hybrid retrieval: `int8` vector cosine search + CJK-bigram & code-identifier
//!    FTS5 BM25 → Reciprocal Rank Fusion (RRF) → exact-phrase/identifier/proximity
//!    reranking + recency decay → `chunk_idx ± neighbors` context attachment.
//! 5. Encrypted cross-device sync: `age`-encrypted, zstd-compressed `memory/<device>/<pack>`
//!    objects travel alongside backups so another computer gets instant recall.

use crate::agents::AgentKind;
use crate::config::Paths;
use crate::engine::{Engine, Progress};
use crate::index::{Index, SessionRow, State};
use crate::transcript::{parse_ts, Role, Turn};
use crate::util::now_ms;
use anyhow::{Context, Result};
use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::{bert, xlm_roberta};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// Default compact bilingual (Chinese + English + code) embedding model.
/// 6-layer XLM-RoBERTa (384d, BF16 safetensors ~223 MB total), CLS pooling.
pub const DEFAULT_MODEL_ID: &str = "ibm-granite/granite-embedding-107m-multilingual";
pub const TEST_MODEL_ID: &str = "hibernut-test-v1";
const MEMORY_PACK_FORMAT: u32 = 1;
const CHUNK_VERSION: &str = "v1";

const TARGET_CHUNK_CHARS: usize = 1350;
const MAX_CHUNK_CHARS: usize = 2100;
const MAX_SEQ_TOKENS: usize = 384;
const EMBED_BATCH_SIZE: usize = 8;
const CANDIDATE_LIMIT: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RecallMode {
    #[default]
    Hybrid,
    Bm25,
}

impl RecallMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            RecallMode::Hybrid => "hybrid",
            RecallMode::Bm25 => "bm25",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            RecallMode::Hybrid => crate::i18n::s("语义 + 全文", "Semantic + Full-text"),
            RecallMode::Bm25 => crate::i18n::s("全文检索", "Full-text"),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MemoryStatus {
    pub model_id: String,
    pub model_name: String,
    pub dims: usize,
    pub model_bytes: u64,
    pub model_dir: String,
    pub model_downloaded: bool,
    pub model_ready: bool,
    pub test_embedder: bool,
    pub mode: RecallMode,
    pub indexed_sessions: u64,
    #[serde(default)]
    pub embedded_sessions: u64,
    pub total_sessions: u64,
    pub pending_sessions: u64,
    pub total_chunks: u64,
    pub embedded_chunks: u64,
    pub index_bytes: u64,
    pub synced_packs: u64,
    pub paused: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RecallQuery {
    pub query: String,
    pub agent: Option<AgentKind>,
    pub project: Option<String>,
    pub since_ms: Option<i64>,
    pub limit: usize,
    pub neighbors: usize,
}

impl Default for RecallQuery {
    fn default() -> Self {
        Self {
            query: String::new(),
            agent: None,
            project: None,
            since_ms: None,
            limit: 8,
            neighbors: 1,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NeighborChunk {
    pub chunk_idx: u32,
    pub turn_start: u32,
    pub turn_end: u32,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallHit {
    pub key: String,
    pub agent: AgentKind,
    pub session_id: String,
    pub title: String,
    pub project: String,
    pub state: State,
    #[serde(default)]
    pub is_put_away: bool,
    #[serde(default)]
    pub resume: Option<String>,
    pub device: String,
    pub ts: i64,
    pub chunk_idx: u32,
    pub turn_start: u32,
    pub turn_end: u32,
    pub score: f32,
    pub semantic_score: Option<f32>,
    pub lexical_score: Option<f32>,
    pub text: String,
    pub before: Vec<NeighborChunk>,
    pub after: Vec<NeighborChunk>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RecallResult {
    pub query: String,
    pub mode: RecallMode,
    pub model_id: String,
    pub model_ready: bool,
    pub indexed_sessions: u64,
    #[serde(default)]
    pub embedded_sessions: u64,
    pub total_sessions: u64,
    pub elapsed_ms: u64,
    pub hits: Vec<RecallHit>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BackfillReport {
    pub indexed_sessions: usize,
    pub skipped_unchanged: usize,
    pub removed_sessions: usize,
    pub chunks_written: usize,
    pub chunks_embedded: usize,
    pub remaining_sessions: usize,
    pub packs_written: usize,
    pub mode: RecallMode,
    pub paused: bool,
    pub failed: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModelDownloadReport {
    pub model_id: String,
    pub model_dir: String,
    pub bytes_downloaded: u64,
    pub total_bytes: u64,
    pub cached: bool,
}

// ------------------------------------------------------------------ Model catalog

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pooling {
    Cls,
    Mean,
}

#[derive(Debug, Clone)]
pub struct ModelSpec {
    pub id: String,
    pub name: String,
    pub dims: usize,
    pub expected_bytes: u64,
    pooling: Pooling,
    query_prefix: &'static str,
    passage_prefix: &'static str,
}

fn test_model_spec() -> ModelSpec {
    ModelSpec {
        id: TEST_MODEL_ID.into(),
        name: "Hibernut Deterministic Test Embedder (384d)".into(),
        dims: 384,
        expected_bytes: 0,
        pooling: Pooling::Mean,
        query_prefix: "",
        passage_prefix: "",
    }
}

pub fn active_model_spec() -> ModelSpec {
    if is_test_embedder_enabled() {
        return test_model_spec();
    }
    let raw = std::env::var("HIBERNUT_MEMORY_MODEL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_MODEL_ID.to_string());
    spec_for_id(&raw)
}

pub fn active_model_spec_for(paths: &Paths) -> ModelSpec {
    if is_test_embedder_enabled_for(paths) {
        return test_model_spec();
    }
    active_model_spec()
}

pub fn spec_for_id(id: &str) -> ModelSpec {
    match id {
        "ibm-granite/granite-embedding-107m-multilingual" | "granite-107m" => ModelSpec {
            id: "ibm-granite/granite-embedding-107m-multilingual".into(),
            name: "Granite Embedding 107M Multilingual (384d)".into(),
            dims: 384,
            expected_bytes: 223_082_508,
            pooling: Pooling::Cls,
            query_prefix: "",
            passage_prefix: "",
        },
        "BAAI/bge-small-zh-v1.5" | "bge-small-zh" => ModelSpec {
            id: "BAAI/bge-small-zh-v1.5".into(),
            name: "BGE Small ZH v1.5 (512d)".into(),
            dims: 512,
            expected_bytes: 96_267_916,
            pooling: Pooling::Cls,
            query_prefix: "",
            passage_prefix: "",
        },
        "intfloat/multilingual-e5-small" | "multilingual-e5-small" => ModelSpec {
            id: "intfloat/multilingual-e5-small".into(),
            name: "Multilingual E5 Small (384d)".into(),
            dims: 384,
            expected_bytes: 487_725_428,
            pooling: Pooling::Mean,
            query_prefix: "query: ",
            passage_prefix: "passage: ",
        },
        other => ModelSpec {
            id: other.to_string(),
            name: format!("{other} (custom)"),
            dims: 384,
            expected_bytes: 220_000_000,
            pooling: Pooling::Mean,
            query_prefix: "",
            passage_prefix: "",
        },
    }
}

static SCOPED_TEST_OVERRIDES: OnceLock<std::sync::RwLock<Vec<(PathBuf, bool, PathBuf)>>> = OnceLock::new();

fn test_overrides() -> &'static std::sync::RwLock<Vec<(PathBuf, bool, PathBuf)>> {
    SCOPED_TEST_OVERRIDES.get_or_init(|| std::sync::RwLock::new(Vec::new()))
}

/// Per-directory test embedder and model directory override for parallel in-process tests,
/// avoiding process-global `std::env::set_var` races across concurrent test threads.
pub struct ScopedTestMemory {
    prefix: PathBuf,
}

impl ScopedTestMemory {
    pub fn new(prefix: impl Into<PathBuf>, test_embedder: bool, model_dir: impl Into<PathBuf>) -> Self {
        let prefix = prefix.into();
        let model_dir = model_dir.into();
        Self::set_for(&prefix, test_embedder, &model_dir);
        Self { prefix }
    }

    pub fn set_test_embedder(&self, test_embedder: bool, model_dir: impl Into<PathBuf>) {
        Self::set_for(&self.prefix, test_embedder, &model_dir.into());
    }

    fn set_for(prefix: &Path, test_embedder: bool, model_dir: &Path) {
        let mut guard = test_overrides().write().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.iter_mut().find(|(p, _, _)| p == prefix) {
            entry.1 = test_embedder;
            entry.2 = model_dir.to_path_buf();
        } else {
            guard.push((prefix.to_path_buf(), test_embedder, model_dir.to_path_buf()));
        }
    }
}

impl Drop for ScopedTestMemory {
    fn drop(&mut self) {
        let mut guard = test_overrides().write().unwrap_or_else(|e| e.into_inner());
        guard.retain(|(p, _, _)| p != &self.prefix);
    }
}

pub fn scoped_model_dir_for(data_dir: &Path) -> Option<PathBuf> {
    let guard = test_overrides().read().unwrap_or_else(|e| e.into_inner());
    guard
        .iter()
        .rev()
        .find(|(prefix, _, _)| data_dir.starts_with(prefix))
        .map(|(_, _, dir)| dir.clone())
}

pub fn is_test_embedder_enabled() -> bool {
    std::env::var("HIBERNUT_MEMORY_TEST_EMBEDDER")
        .map(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes" | "on"))
        .unwrap_or(false)
}

pub fn is_test_embedder_enabled_for(paths: &Paths) -> bool {
    {
        let guard = test_overrides().read().unwrap_or_else(|e| e.into_inner());
        if let Some((_, enabled, _)) = guard.iter().rev().find(|(prefix, _, _)| paths.data_dir.starts_with(prefix)) {
            return *enabled;
        }
    }
    is_test_embedder_enabled()
}

fn model_slug(model_id: &str) -> String {
    model_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' })
        .collect()
}

pub fn model_dir_for(paths: &Paths, model_id: &str) -> PathBuf {
    let base = paths.models_dir();
    if base.join("model.safetensors").is_file() && base.join("tokenizer.json").is_file() {
        return base;
    }
    base.join(model_slug(model_id))
}

const REQUIRED_MODEL_FILES: [&str; 3] = ["config.json", "tokenizer.json", "model.safetensors"];

pub fn is_model_downloaded(dir: &Path) -> bool {
    REQUIRED_MODEL_FILES.iter().all(|f| {
        dir.join(f)
            .metadata()
            .map(|m| m.is_file() && m.len() > 64)
            .unwrap_or(false)
    })
}

pub fn model_disk_bytes(dir: &Path) -> u64 {
    REQUIRED_MODEL_FILES
        .iter()
        .chain(["1_Pooling/config.json"].iter())
        .filter_map(|f| dir.join(f).metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

/// Short deterministic tag for encrypted memory pack filenames.
pub fn model_pack_tag(model_id: &str) -> String {
    if model_id.is_empty() {
        return "bm25".into();
    }
    let h = blake3::hash(format!("{CHUNK_VERSION}:{model_id}").as_bytes());
    h.to_hex()[..10].to_string()
}

/// Extract snapshot ID from `memory/<device>/<snap_id>-<tag>` or `memory/<device>/<snap_id>`.
pub fn pack_snapshot_id(key: &str) -> &str {
    let file = key.rsplit('/').next().unwrap_or(key);
    file.split('-').next().unwrap_or(file)
}

// ------------------------------------------------------------------ Model download

pub fn download_model(paths: &Paths, progress: Progress) -> Result<ModelDownloadReport> {
    let spec = active_model_spec_for(paths);
    if is_test_embedder_enabled_for(paths) {
        progress("download", 0, 0, &spec.id);
        return Ok(ModelDownloadReport {
            model_id: spec.id,
            model_dir: paths.models_dir().display().to_string(),
            bytes_downloaded: 0,
            total_bytes: 0,
            cached: true,
        });
    }
    let dir = model_dir_for(paths, &spec.id);
    if is_model_downloaded(&dir) {
        let total = model_disk_bytes(&dir);
        let total_u = total.min(usize::MAX as u64) as usize;
        progress("download", total_u, total_u, &spec.id);
        return Ok(ModelDownloadReport {
            model_id: spec.id,
            model_dir: dir.display().to_string(),
            bytes_downloaded: 0,
            total_bytes: total,
            cached: true,
        });
    }
    #[cfg(not(feature = "remote"))]
    {
        let _ = progress;
        return Err(anyhow::anyhow!(
            "{}",
            crate::t!(
                "当前构建未启用网络下载功能，请将模型文件放到 {}",
                "Network downloads are disabled in this build. Place model files in {}",
                dir.display()
            )
        ));
    }
    #[cfg(feature = "remote")]
    {
        use std::io::{Read, Write};
        crate::util::private_dir(&dir.join("1_Pooling"))?;
        let explicit_endpoint = std::env::var("HF_ENDPOINT")
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty());
        let endpoints: Vec<String> = match explicit_endpoint {
            Some(ep) => vec![ep],
            None => vec!["https://huggingface.co".to_string(), "https://hf-mirror.com".to_string()],
        };
        let client = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(600))
            .connect_timeout(std::time::Duration::from_secs(15))
            .user_agent(format!("hibernut/{}", env!("CARGO_PKG_VERSION")))
            .build()?;

        let files = [
            ("config.json", true),
            ("1_Pooling/config.json", false),
            ("tokenizer.json", true),
            ("model.safetensors", true),
        ];
        let mut downloaded = 0u64;
        let est_total = spec.expected_bytes.max(1);
        progress("download", 0, est_total.min(usize::MAX as u64) as usize, &spec.id);

        for (rel, required) in files {
            let dest = dir.join(rel);
            if dest.metadata().map(|m| m.is_file() && m.len() > 64).unwrap_or(false) {
                downloaded += dest.metadata().map(|m| m.len()).unwrap_or(0);
                let total_u = est_total.max(downloaded).min(usize::MAX as u64) as usize;
                progress("download", downloaded.min(usize::MAX as u64) as usize, total_u.max(1), rel);
                continue;
            }
            let mut last_err = None;
            let mut resp_ok = None;
            for ep in &endpoints {
                let url = format!("{ep}/{}/resolve/main/{rel}", spec.id);
                match client.get(&url).send() {
                    Ok(r) if r.status().is_success() => {
                        resp_ok = Some(r);
                        break;
                    }
                    Ok(r) => {
                        last_err = Some(anyhow::anyhow!(
                            "{}",
                            crate::t!(
                                "下载模型文件 {} 返回 HTTP {}",
                                "Downloading model file {} returned HTTP {}",
                                rel,
                                r.status()
                            )
                        ));
                    }
                    Err(e) => {
                        last_err = Some(anyhow::Error::new(e).context(crate::t!(
                            "下载语义模型失败（{}）。可设置 HF_ENDPOINT 镜像后重试",
                            "Failed to download embedding model ({}). Set HF_ENDPOINT if needed and retry",
                            url
                        )));
                    }
                }
            }
            let Some(resp) = resp_ok else {
                if !required {
                    continue;
                }
                return Err(last_err.unwrap_or_else(|| anyhow::anyhow!("download failed: {rel}")));
            };
            let file_len = resp.content_length().unwrap_or(0);
            let total_goal = est_total.max(downloaded + file_len).max(1);
            if let Some(parent) = dest.parent() {
                crate::util::private_dir(parent)?;
            }
            let tmp = dest.with_extension(format!("part-{}", std::process::id()));
            let mut out = crate::util::private_file().write(true).create(true).truncate(true).open(&tmp)?;
            let mut reader = resp;
            let mut buf = vec![0u8; 256 * 1024];
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
                downloaded += n as u64;
                let total_u = total_goal.min(usize::MAX as u64) as usize;
                let done_u = downloaded.min(total_goal).min(usize::MAX as u64) as usize;
                progress("download", done_u, total_u.max(1), rel);
            }
            out.sync_all()?;
            drop(out);
            std::fs::rename(&tmp, &dest)?;
        }
        let total_bytes = model_disk_bytes(&dir);
        let final_u = total_bytes.max(1).min(usize::MAX as u64) as usize;
        progress("download", final_u, final_u, &spec.id);
        Ok(ModelDownloadReport {
            model_id: spec.id,
            model_dir: dir.display().to_string(),
            bytes_downloaded: downloaded,
            total_bytes,
            cached: false,
        })
    }
}

// ------------------------------------------------------------------ Embedders (Neural + Test)

enum Arch {
    Bert(bert::BertModel),
    XlmRoberta(xlm_roberta::XLMRobertaModel, u32),
}

pub struct NeuralEmbedder {
    pub spec: ModelSpec,
    tokenizer: tokenizers::Tokenizer,
    arch: Arch,
    pooling: Pooling,
    dims: usize,
}

static MODEL_CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<NeuralEmbedder>>>> = OnceLock::new();

impl NeuralEmbedder {
    pub fn load_cached(dir: &Path, spec: &ModelSpec) -> Result<Arc<NeuralEmbedder>> {
        let canon = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        let cache = MODEL_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Some(m) = cache.lock().unwrap().get(&canon).cloned() {
            return Ok(m);
        }
        let loaded = Arc::new(Self::load(&canon, spec)?);
        cache.lock().unwrap().insert(canon, loaded.clone());
        Ok(loaded)
    }

    pub fn load(dir: &Path, spec: &ModelSpec) -> Result<Self> {
        let cfg_bytes = std::fs::read(dir.join("config.json"))
            .with_context(|| format!("missing config.json in {}", dir.display()))?;
        let raw_cfg: serde_json::Value = serde_json::from_slice(&cfg_bytes)?;
        let model_type = raw_cfg["model_type"].as_str().unwrap_or("bert");
        let dims = raw_cfg["hidden_size"].as_u64().unwrap_or(spec.dims as u64) as usize;

        let pooling = if let Ok(pbytes) = std::fs::read(dir.join("1_Pooling/config.json")) {
            let pcfg: serde_json::Value = serde_json::from_slice(&pbytes).unwrap_or_default();
            if pcfg["pooling_mode_cls_token"].as_bool() == Some(true) {
                Pooling::Cls
            } else if pcfg["pooling_mode_mean_tokens"].as_bool() == Some(true) {
                Pooling::Mean
            } else {
                spec.pooling
            }
        } else {
            spec.pooling
        };

        let mut tokenizer = tokenizers::Tokenizer::from_file(dir.join("tokenizer.json"))
            .map_err(|e| anyhow::anyhow!("failed to load tokenizer.json: {e}"))?;
        let _ = tokenizer.with_truncation(Some(tokenizers::TruncationParams {
            max_length: MAX_SEQ_TOKENS,
            ..Default::default()
        }));
        tokenizer.with_padding(None);

        let weights = dir.join("model.safetensors");
        // SAFETY: model.safetensors is an immutable local weights file verified after atomic rename.
        let vb = unsafe { VarBuilder::from_mmaped_safetensors(&[weights], DType::F32, &Device::Cpu)? };

        let arch = match model_type {
            "xlm-roberta" | "roberta" => {
                let cfg: xlm_roberta::Config = serde_json::from_slice(&cfg_bytes)?;
                let pad_id = cfg.pad_token_id;
                let vb_root = if vb.contains_tensor("roberta.embeddings.word_embeddings.weight") {
                    vb.pp("roberta")
                } else {
                    vb
                };
                let model = xlm_roberta::XLMRobertaModel::new(&cfg, vb_root)?;
                Arch::XlmRoberta(model, pad_id)
            }
            _ => {
                let cfg: bert::Config = serde_json::from_slice(&cfg_bytes)?;
                let model = bert::BertModel::load(vb, &cfg)?;
                Arch::Bert(model)
            }
        };

        let mut actual_spec = spec.clone();
        actual_spec.dims = dims;
        actual_spec.pooling = pooling;
        Ok(Self { spec: actual_spec, tokenizer, arch, pooling, dims })
    }

    pub fn dims(&self) -> usize {
        self.dims
    }

    pub fn embed_query(&self, text: &str) -> Result<Vec<f32>> {
        let input = if self.spec.query_prefix.is_empty() {
            text.to_string()
        } else {
            format!("{}{text}", self.spec.query_prefix)
        };
        let mut out = self.embed_batch(&[input])?;
        Ok(out.pop().unwrap_or_else(|| vec![0.0; self.dims]))
    }

    pub fn embed_passages(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        let mut all = Vec::with_capacity(texts.len());
        for batch in texts.chunks(EMBED_BATCH_SIZE) {
            let prepared: Vec<String> = if self.spec.passage_prefix.is_empty() {
                batch.to_vec()
            } else {
                batch.iter().map(|t| format!("{}{t}", self.spec.passage_prefix)).collect()
            };
            all.extend(self.embed_batch(&prepared)?);
        }
        Ok(all)
    }

    fn embed_batch(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(vec![]);
        }
        let encodings = self
            .tokenizer
            .encode_batch(texts.to_vec(), true)
            .map_err(|e| anyhow::anyhow!("tokenize error: {e}"))?;
        let bsz = encodings.len();
        let max_len = encodings.iter().map(|e| e.get_ids().len()).max().unwrap_or(1).clamp(1, MAX_SEQ_TOKENS);
        let pad_id = match &self.arch {
            Arch::Bert(_) => 0u32,
            Arch::XlmRoberta(_, p) => *p,
        };

        let mut ids_flat = Vec::with_capacity(bsz * max_len);
        let mut mask_flat = Vec::with_capacity(bsz * max_len);
        let mut mask_f32 = Vec::with_capacity(bsz * max_len);

        for enc in &encodings {
            let ids = enc.get_ids();
            let take = ids.len().min(max_len);
            ids_flat.extend_from_slice(&ids[..take]);
            mask_flat.extend(std::iter::repeat_n(1u32, take));
            mask_f32.extend(std::iter::repeat_n(1.0f32, take));
            if take < max_len {
                ids_flat.extend(std::iter::repeat_n(pad_id, max_len - take));
                mask_flat.extend(std::iter::repeat_n(0u32, max_len - take));
                mask_f32.extend(std::iter::repeat_n(0.0f32, max_len - take));
            }
        }

        let dev = Device::Cpu;
        let input_ids = Tensor::from_vec(ids_flat, (bsz, max_len), &dev)?;
        let token_type_ids = input_ids.zeros_like()?;
        let hidden = match &self.arch {
            Arch::Bert(m) => {
                let attn = Tensor::from_vec(mask_flat, (bsz, max_len), &dev)?;
                m.forward(&input_ids, &token_type_ids, Some(&attn))?
            }
            Arch::XlmRoberta(m, _) => {
                let attn = Tensor::from_vec(mask_f32.clone(), (bsz, max_len), &dev)?;
                m.forward(&input_ids, &attn, &token_type_ids, None, None, None)?
            }
        };

        let pooled = match self.pooling {
            Pooling::Cls => hidden. narrow(1, 0, 1)?.squeeze(1)?,
            Pooling::Mean => {
                let mask_t = Tensor::from_vec(mask_f32, (bsz, max_len, 1), &dev)?;
                let masked = hidden.broadcast_mul(&mask_t)?;
                let summed = masked.sum(1)?;
                let counts = mask_t.sum(1)?.clamp(1e-9, f64::MAX)?;
                summed.broadcast_div(&counts)?
            }
        };

        let rows = pooled.to_vec2::<f32>()?;
        Ok(rows
            .into_iter()
            .map(|mut v| {
                l2_normalize(&mut v);
                v
            })
            .collect())
    }
}

pub enum ActiveEmbedder {
    Neural(Arc<NeuralEmbedder>),
    Test,
}

impl ActiveEmbedder {
    pub fn try_load(paths: &Paths) -> Option<Self> {
        if is_test_embedder_enabled_for(paths) {
            return Some(ActiveEmbedder::Test);
        }
        let spec = active_model_spec_for(paths);
        let dir = model_dir_for(paths, &spec.id);
        if !is_model_downloaded(&dir) {
            return None;
        }
        NeuralEmbedder::load_cached(&dir, &spec).ok().map(ActiveEmbedder::Neural)
    }

    pub fn model_id(&self) -> &str {
        match self {
            ActiveEmbedder::Neural(m) => &m.spec.id,
            ActiveEmbedder::Test => TEST_MODEL_ID,
        }
    }

    pub fn dims(&self) -> usize {
        match self {
            ActiveEmbedder::Neural(m) => m.dims(),
            ActiveEmbedder::Test => 384,
        }
    }

    pub fn embed_query(&self, text: &str) -> Result<Vec<f32>> {
        match self {
            ActiveEmbedder::Neural(m) => m.embed_query(text),
            ActiveEmbedder::Test => Ok(test_embed(text)),
        }
    }

    pub fn embed_passages(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        match self {
            ActiveEmbedder::Neural(m) => m.embed_passages(texts),
            ActiveEmbedder::Test => Ok(texts.iter().map(|t| test_embed(t)).collect()),
        }
    }
}

fn l2_normalize(v: &mut [f32]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 1e-12 {
        for x in v.iter_mut() {
            *x /= norm;
        }
    }
}

/// Deterministic offline bilingual hashed feature embedder (384d) for unit/E2E tests.
pub fn test_embed(text: &str) -> Vec<f32> {
    const DIMS: usize = 384;
    let mut vec = vec![0.0f32; DIMS];
    let mut feats = tokenize_for_fts(text);

    // Lightweight bilingual concept bridges so cross-lingual semantic recall
    // is thoroughly exercised in offline unit/E2E tests too.
    let lower = text.to_lowercase();
    for (concept, triggers) in [
        ("concept:checkpoint_batch", &["检查点", "批次", "checkpoint", "batch"][..]),
        ("concept:migration", &["迁移", "migration", "migrate"][..]),
        ("concept:truncate_path", &["截断", "路径", "truncate", "path"][..]),
        ("concept:rollback", &["回滚", "rollback", "revert"][..]),
        ("concept:deadlock_race", &["死锁", "竞态", "并发", "deadlock", "race", "lock", "sqlite_busy"][..]),
        ("concept:encryption_key", &["加密", "密钥", "恢复密钥", "encrypt", "age", "x25519", "recovery"][..]),
        ("concept:hibernate_archive", &["归档", "收起", "休眠", "移走", "hibernate", "archive", "offload"][..]),
        ("concept:release_notes", &["发布说明", "发版", "release", "changelog"][..]),
        ("concept:memory_recall", &["记忆", "回忆", "语义", "向量", "memory", "recall", "embedding"][..]),
        ("concept:cache_token", &["缓存", "用量", "消耗", "cache", "token", "usage"][..]),
    ] {
        if triggers.iter().any(|t| lower.contains(t)) {
            feats.push(concept.to_string());
            feats.push(concept.to_string());
        }
    }

    for f in feats {
        let h = blake3::hash(f.as_bytes());
        let b = h.as_bytes();
        let w = if f.starts_with("concept:") { 2.2 } else { 1.0 };
        for slot in 0..4 {
            let idx = u16::from_le_bytes([b[slot * 3], b[slot * 3 + 1]]) as usize % DIMS;
            let sign = if b[slot * 3 + 2] & 1 == 0 { 1.0 } else { -1.0 };
            vec[idx] += sign * w;
        }
    }
    l2_normalize(&mut vec);
    vec
}

// ------------------------------------------------------------------ int8 Quantization

pub fn quantize_int8(v: &[f32]) -> (f32, Vec<u8>) {
    let max_abs = v.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let scale = if max_abs > 1e-12 { max_abs / 127.0 } else { 1.0 / 127.0 };
    let inv = 1.0 / scale;
    let bytes: Vec<u8> = v
        .iter()
        .map(|x| ((x * inv).round().clamp(-127.0, 127.0) as i8) as u8)
        .collect();
    (scale, bytes)
}

#[inline]
pub fn dot_int8(q_scale: f32, q_bytes: &[u8], d_scale: f32, d_bytes: &[u8]) -> f32 {
    if q_bytes.len() != d_bytes.len() || q_bytes.is_empty() {
        return 0.0;
    }
    let mut acc: i32 = 0;
    for (&qb, &db) in q_bytes.iter().zip(d_bytes.iter()) {
        acc += (qb as i8 as i32) * (db as i8 as i32);
    }
    (acc as f32) * q_scale * d_scale
}

// ------------------------------------------------------------------ Verbatim Chunking

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkRecord {
    pub chunk_idx: u32,
    pub turn_start: u32,
    pub turn_end: u32,
    pub ts: i64,
    pub body: String,
    pub tokens: String,
}

fn role_header(role: Role) -> &'static str {
    match role {
        Role::User => "**User**",
        Role::Assistant => "**Assistant**",
        Role::Tool => "`Tool`",
    }
}

/// Deterministic verbatim chunking over canonical `Engine::transcript` turns.
/// Preserves exact lines, balances Markdown code fences when splitting oversized
/// turns, and double-masks secrets via `redact::sanitize_memory`.
pub fn chunk_transcript(turns: &[Turn], fallback_ts: i64) -> Vec<ChunkRecord> {
    let mut units: Vec<(u32, i64, String)> = Vec::new();
    let mut running_ts = fallback_ts;

    for (idx, t) in turns.iter().enumerate() {
        let turn_no = (idx + 1) as u32;
        let ts = {
            let p = parse_ts(&t.ts);
            if p > 0 {
                running_ts = p;
                p
            } else {
                running_ts
            }
        };
        let clean = crate::redact::sanitize_memory(t.text.trim());
        if clean.is_empty() {
            continue;
        }
        let who = role_header(t.role);
        let parts = split_preserving_fences(&clean, MAX_CHUNK_CHARS.saturating_sub(32));
        let multi = parts.len() > 1;
        for (pi, part) in parts.into_iter().enumerate() {
            let block = if multi {
                format!("{who} · #{turn_no} ({}/{})\n{}", pi + 1, "…", part)
            } else {
                format!("{who} · #{turn_no}\n{part}")
            };
            units.push((turn_no, ts, block));
        }
    }

    if units.is_empty() {
        return vec![];
    }

    let mut out = Vec::new();
    let mut cur_text = String::new();
    let mut cur_chars = 0usize;
    let mut cur_start = units[0].0;
    let mut cur_end = units[0].0;
    let mut cur_ts = units[0].1;

    for (turn_no, ts, block) in units {
        let bchars = block.chars().count();
        let starts_new_exchange = block.starts_with("**User**") && cur_chars >= TARGET_CHUNK_CHARS / 2;
        let would_exceed = !cur_text.is_empty() && (cur_chars + 2 + bchars > MAX_CHUNK_CHARS || (cur_chars >= TARGET_CHUNK_CHARS && bchars > 220));

        if !cur_text.is_empty() && (starts_new_exchange || would_exceed) {
            let body = crate::redact::sanitize_memory(&cur_text);
            let tokens = tokenize_for_fts(&body).join(" ");
            out.push(ChunkRecord {
                chunk_idx: out.len() as u32,
                turn_start: cur_start,
                turn_end: cur_end,
                ts: cur_ts,
                body,
                tokens,
            });
            cur_text.clear();
            cur_chars = 0;
            cur_start = turn_no;
            cur_ts = ts;
        }
        if cur_text.is_empty() {
            cur_start = turn_no;
            cur_ts = ts;
        } else {
            cur_text.push_str("\n\n");
            cur_chars += 2;
        }
        cur_text.push_str(&block);
        cur_chars += bchars;
        cur_end = turn_no;
        if ts > 0 {
            cur_ts = ts;
        }
    }

    if !cur_text.is_empty() {
        let body = crate::redact::sanitize_memory(&cur_text);
        let tokens = tokenize_for_fts(&body).join(" ");
        out.push(ChunkRecord {
            chunk_idx: out.len() as u32,
            turn_start: cur_start,
            turn_end: cur_end,
            ts: cur_ts,
            body,
            tokens,
        });
    }

    out
}

/// Split a single oversized turn along line boundaries while keeping fenced
/// ` ``` ` code blocks intact (or closing/reopening the fence if a single code
/// block exceeds `max_chars`).
fn split_preserving_fences(text: &str, max_chars: usize) -> Vec<String> {
    if text.chars().count() <= max_chars {
        return vec![text.to_string()];
    }
    let mut parts = Vec::new();
    let mut buf = String::new();
    let mut buf_chars = 0usize;
    let mut active_fence: Option<String> = None;

    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let is_fence = trimmed.starts_with("```");
        let lchars = line.chars().count();

        if buf_chars > 0 && buf_chars + lchars > max_chars {
            if let Some(f) = &active_fence {
                if !buf.ends_with('\n') {
                    buf.push('\n');
                }
                buf.push_str("```");
                parts.push(buf.trim_end().to_string());
                buf = format!("{f}\n");
                buf_chars = buf.chars().count();
            } else {
                parts.push(buf.trim_end().to_string());
                buf.clear();
                buf_chars = 0;
            }
        }

        if lchars > max_chars && active_fence.is_none() {
            // Single giant unwrapped line: slice cleanly on char boundaries.
            if !buf.trim().is_empty() {
                parts.push(buf.trim_end().to_string());
                buf.clear();
                buf_chars = 0;
            }
            let mut chunk = String::new();
            let mut ccount = 0;
            for ch in line.chars() {
                chunk.push(ch);
                ccount += 1;
                if ccount >= max_chars {
                    parts.push(chunk.trim_end().to_string());
                    chunk.clear();
                    ccount = 0;
                }
            }
            if !chunk.trim().is_empty() {
                buf = chunk;
                buf_chars = ccount;
            }
            continue;
        }

        if is_fence {
            if active_fence.is_some() {
                active_fence = None;
            } else {
                let tag: String = trimmed.chars().take_while(|c| !c.is_whitespace()).collect();
                active_fence = Some(tag);
            }
        }
        buf.push_str(line);
        buf_chars += lchars;
    }

    if !buf.trim().is_empty() {
        if active_fence.is_some() {
            if !buf.ends_with('\n') {
                buf.push('\n');
            }
            buf.push_str("```");
        }
        parts.push(buf.trim_end().to_string());
    }
    if parts.is_empty() {
        parts.push(text.to_string());
    }
    parts
}

// ------------------------------------------------------------------ CJK + Code Tokenization

pub fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x3040..=0x30FF
            | 0xAC00..=0xD7AF
            | 0x20000..=0x2CEAF
    )
}

fn is_code_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | ':' | '.')
}

/// Tokenize mixed Chinese + English + code/error strings into FTS5 tokens:
/// - CJK runs → overlapping bigrams (plus unigram if run length == 1)
/// - Code/ASCII identifiers → normalized compound (`engine::sync_one`, `sqlite_busy`, `v0.1.6`)
///   PLUS snake_case / kebab-case / path / camelCase sub-words (`engine`, `sync`, `one`).
pub fn tokenize_for_fts(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let c = chars[i];
        if is_cjk(c) {
            let start = i;
            while i < chars.len() && is_cjk(chars[i]) {
                i += 1;
            }
            let run = &chars[start..i];
            if run.len() == 1 {
                out.push(run[0].to_string());
            } else {
                for w in run.windows(2) {
                    let mut s = String::with_capacity(6);
                    s.push(w[0]);
                    s.push(w[1]);
                    out.push(s);
                }
            }
        } else if is_code_char(c) {
            let start = i;
            while i < chars.len() && is_code_char(chars[i]) {
                i += 1;
            }
            let raw: String = chars[start..i]
                .iter()
                .collect::<String>()
                .trim_matches(['.', ':', '-', '_'])
                .to_string();
            if raw.is_empty() {
                continue;
            }
            let lower = raw.to_lowercase();
            if lower.len() >= 2 || lower.chars().all(|ch| ch.is_ascii_digit()) {
                out.push(lower.clone());
            }
            // Split first by namespace/member separators (`::`, `.`) so `Engine::sync_one`
            // also emits `sync_one`, then split snake_case / kebab-case / camelCase.
            for member in raw.split([':', '.']) {
                if member.is_empty() {
                    continue;
                }
                let mem_low = member.to_lowercase();
                if mem_low != lower && mem_low.len() >= 2 {
                    out.push(mem_low.clone());
                }
                for seg in member.split(['_', '-']) {
                    if seg.is_empty() {
                        continue;
                    }
                    let seg_low = seg.to_lowercase();
                    if seg_low != lower && seg_low != mem_low && seg_low.len() >= 2 {
                        out.push(seg_low.clone());
                    }
                    for sub in split_camel(seg) {
                        let sub_low = sub.to_lowercase();
                        if sub_low.len() >= 2 && sub_low != seg_low && sub_low != mem_low && sub_low != lower {
                            out.push(sub_low);
                        }
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    out
}

fn split_camel(s: &str) -> Vec<&str> {
    let bytes = s.as_bytes();
    if !bytes.is_ascii() {
        return vec![];
    }
    let mut parts = Vec::new();
    let mut start = 0;
    for i in 1..bytes.len() {
        let prev = bytes[i - 1];
        let cur = bytes[i];
        let boundary = (prev.is_ascii_lowercase() && cur.is_ascii_uppercase())
            || (prev.is_ascii_alphabetic() && cur.is_ascii_digit())
            || (prev.is_ascii_digit() && cur.is_ascii_alphabetic());
        if boundary {
            parts.push(&s[start..i]);
            start = i;
        }
    }
    if start > 0 && start < bytes.len() {
        parts.push(&s[start..]);
    }
    parts
}

fn is_stopword(t: &str) -> bool {
    matches!(
        t,
        "the" | "a" | "an" | "is" | "are" | "was" | "were" | "to" | "of" | "in" | "on" | "for"
            | "and" | "or" | "with" | "how" | "why" | "what" | "when" | "where" | "did" | "do"
            | "does" | "we" | "it" | "this" | "that" | "from" | "by"
    )
}

fn is_code_like_query_token(raw_query: &str, tok: &str) -> bool {
    if tok.contains(['_', ':', '.', '-']) || tok.chars().any(|c| c.is_ascii_digit()) {
        return true;
    }
    // CamelCase or ALL_CAPS identifier in the original query.
    raw_query.split_whitespace().any(|w| {
        let clean = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
        clean.eq_ignore_ascii_case(tok)
            && clean.chars().filter(|c| c.is_ascii_uppercase()).count() >= 1
            && clean.len() >= 3
            && (clean.chars().skip(1).any(|c| c.is_ascii_uppercase()) || clean.contains('_'))
    })
}

fn build_fts_query(raw_query: &str) -> (Option<String>, Vec<String>, Vec<String>) {
    let all_tokens = tokenize_for_fts(raw_query);
    let mut seen = HashSet::new();
    let mut unique: Vec<String> = Vec::new();
    for t in all_tokens {
        if seen.insert(t.clone()) {
            unique.push(t);
        }
    }
    let filtered: Vec<String> = unique.iter().filter(|t| !is_stopword(t)).cloned().collect();
    let active = if filtered.is_empty() { unique } else { filtered };
    if active.is_empty() {
        return (None, vec![], vec![]);
    }
    let code_tokens: Vec<String> = active
        .iter()
        .filter(|t| is_code_like_query_token(raw_query, t))
        .cloned()
        .collect();
    let expr = active
        .iter()
        .take(32)
        .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" OR ");
    (Some(expr), active, code_tokens)
}

// ------------------------------------------------------------------ Encrypted Sync Pack

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryPackChunk {
    pub chunk_idx: u32,
    pub turn_start: u32,
    pub turn_end: u32,
    pub ts: i64,
    pub body: String,
    #[serde(default)]
    pub scale: f32,
    #[serde(default)]
    pub vec: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryPack {
    pub format: u32,
    pub key: String,
    pub root: String,
    pub agent: String,
    pub session_id: String,
    pub device: String,
    pub snapshot: String,
    pub fingerprint: String,
    pub title: String,
    pub project: String,
    pub model_id: String,
    pub dims: usize,
    pub created: i64,
    pub chunks: Vec<MemoryPackChunk>,
}

// ------------------------------------------------------------------ SQLite Storage & Indexing

pub fn upsert_session_memory(
    index: &Index,
    row: &SessionRow,
    chunks: &[ChunkRecord],
    model_id: &str,
    dims: usize,
    vectors: Option<&[(f32, Vec<u8>)]>,
) -> Result<()> {
    let clean_title = crate::redact::sanitize_memory(&row.meta.title);
    let clean_project = crate::redact::sanitize_memory(&row.meta.project);
    let title_tokens = tokenize_for_fts(&clean_title).join(" ");

    index.conn.execute_batch("SAVEPOINT mem_upsert")?;
    let res = (|| -> Result<()> {
        delete_session_memory_inner(index, &row.key)?;
        for (i, ch) in chunks.iter().enumerate() {
            let safe_body = crate::redact::sanitize_memory(&ch.body);
            index.conn.prepare_cached(
                "INSERT INTO memory_chunks(key, chunk_idx, agent, session_id, device, title, project, ts, turn_start, turn_end, body, tokens)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            )?.execute(params![
                row.key,
                ch.chunk_idx as i64,
                row.agent.slug(),
                row.session_id,
                row.device,
                clean_title,
                clean_project,
                ch.ts,
                ch.turn_start as i64,
                ch.turn_end as i64,
                safe_body,
                ch.tokens,
            ])?;
            let rowid = index.conn.last_insert_rowid();
            index
                .conn
                .prepare_cached("INSERT INTO memory_fts(rowid, title, tokens) VALUES(?1,?2,?3)")?
                .execute(params![rowid, title_tokens, ch.tokens])?;
            if let Some(vecs) = vectors {
                if let Some((scale, bytes)) = vecs.get(i) {
                    if !model_id.is_empty() && !bytes.is_empty() {
                        index
                            .conn
                            .prepare_cached(
                                "INSERT INTO memory_vectors(chunk_id, model_id, dims, scale, vec) VALUES(?1,?2,?3,?4,?5)",
                            )?
                            .execute(params![rowid, model_id, dims as i64, *scale as f64, bytes])?;
                    }
                }
            }
        }
        let stored_model = if vectors.is_some() { model_id } else { "" };
        index
            .conn
            .prepare_cached(
                "INSERT OR REPLACE INTO memory_sources(key, agent, session_id, device, fingerprint, snapshot, model_id, chunk_count, updated)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            )?
            .execute(params![
                row.key,
                row.agent.slug(),
                row.session_id,
                row.device,
                row.fingerprint,
                row.snapshot,
                stored_model,
                chunks.len() as i64,
                now_ms(),
            ])?;
        Ok(())
    })();

    match res {
        Ok(()) => {
            index.conn.execute_batch("RELEASE mem_upsert")?;
            Ok(())
        }
        Err(e) => {
            let _ = index.conn.execute_batch("ROLLBACK TO mem_upsert; RELEASE mem_upsert");
            Err(e)
        }
    }
}

pub fn delete_session_memory_inner(index: &Index, key: &str) -> Result<()> {
    let ids: Vec<i64> = {
        let mut st = index.conn.prepare_cached("SELECT id FROM memory_chunks WHERE key=?")?;
        let rows = st.query_map([key], |r| r.get(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    for id in ids {
        index.conn.prepare_cached("DELETE FROM memory_fts WHERE rowid=?")?.execute([id])?;
        index.conn.prepare_cached("DELETE FROM memory_vectors WHERE chunk_id=?")?.execute([id])?;
    }
    index.conn.prepare_cached("DELETE FROM memory_chunks WHERE key=?")?.execute([key])?;
    index.conn.prepare_cached("DELETE FROM memory_sources WHERE key=?")?.execute([key])?;
    Ok(())
}

fn source_state(index: &Index, key: &str) -> Result<Option<(String, String, String)>> {
    Ok(index
        .conn
        .prepare_cached("SELECT fingerprint, snapshot, model_id FROM memory_sources WHERE key=?")?
        .query_row([key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?)
}

fn session_needs_indexing(index: &Index, row: &SessionRow, target_model_id: &str) -> Result<bool> {
    let Some((fp, snap, mid)) = source_state(index, &row.key)? else {
        return Ok(true);
    };
    let same_revision = (!row.fingerprint.is_empty() && fp == row.fingerprint)
        || (row.fingerprint.is_empty() && !row.snapshot.is_empty() && snap == row.snapshot);
    if !same_revision {
        return Ok(true);
    }
    if !target_model_id.is_empty() && mid != target_model_id {
        return Ok(true);
    }
    Ok(false)
}

/// Index a single session (reading its transcript from disk or backup) and,
/// when backed up on this device, emit an `age`-encrypted memory sync pack.
pub fn index_one_session(
    engine: &Engine,
    row: &SessionRow,
    embedder: Option<&ActiveEmbedder>,
) -> Result<(usize, usize, bool)> {
    let sanitized_row = SessionRow {
        meta: crate::agents::Meta {
            title: crate::redact::sanitize_memory(&row.meta.title),
            project: crate::redact::sanitize_memory(&row.meta.project),
            ..row.meta.clone()
        },
        ..row.clone()
    };
    let (_, turns) = engine.transcript(&row.key, None)?;
    let fallback_ts = if row.mtime > 0 { row.mtime } else { row.meta.started };
    let chunks = chunk_transcript(&turns, fallback_ts);

    let (model_id, dims, vectors) = if let Some(emb) = embedder {
        if chunks.is_empty() {
            (emb.model_id().to_string(), emb.dims(), Some(vec![]))
        } else {
            let texts: Vec<String> = chunks
                .iter()
                .map(|c| {
                    if sanitized_row.meta.title.is_empty() {
                        c.body.clone()
                    } else {
                        format!("{}\n{}", sanitized_row.meta.title, c.body)
                    }
                })
                .collect();
            let floats = emb.embed_passages(&texts)?;
            let quant: Vec<(f32, Vec<u8>)> = floats.iter().map(|v| quantize_int8(v)).collect();
            (emb.model_id().to_string(), emb.dims(), Some(quant))
        }
    } else {
        (String::new(), 0, None)
    };

    let embedded_cnt = vectors.as_ref().map(|v| v.len()).unwrap_or(0);
    upsert_session_memory(&engine.index, &sanitized_row, &chunks, &model_id, dims, vectors.as_deref())?;

    let mut wrote_pack = false;
    if row.device == engine.cfg.device_id && !row.snapshot.is_empty() {
        let tag = model_pack_tag(&model_id);
        let pack_id = format!("{}-{tag}", row.snapshot);
        let mem_key = format!("memory/{}/{pack_id}", engine.cfg.device_id);
        if !engine.store.local.exists(&mem_key).unwrap_or(false) {
            let pack_chunks: Vec<MemoryPackChunk> = chunks
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let (scale, vec) = vectors
                        .as_ref()
                        .and_then(|vs| vs.get(i))
                        .cloned()
                        .unwrap_or((0.0, vec![]));
                    MemoryPackChunk {
                        chunk_idx: c.chunk_idx,
                        turn_start: c.turn_start,
                        turn_end: c.turn_end,
                        ts: c.ts,
                        body: crate::redact::sanitize_memory(&c.body),
                        scale,
                        vec,
                    }
                })
                .collect();
            let pack = MemoryPack {
                format: MEMORY_PACK_FORMAT,
                key: row.key.clone(),
                root: row.root.clone(),
                agent: row.agent.slug().to_string(),
                session_id: row.session_id.clone(),
                device: row.device.clone(),
                snapshot: row.snapshot.clone(),
                fingerprint: row.fingerprint.clone(),
                title: sanitized_row.meta.title.clone(),
                project: sanitized_row.meta.project.clone(),
                model_id: model_id.clone(),
                dims,
                created: now_ms(),
                chunks: pack_chunks,
            };
            // Remove older model-tag pack for the same snapshot if we upgraded BM25 → neural.
            let _ = engine.store.delete_other_memory_packs(&engine.cfg.device_id, &row.snapshot, &pack_id);
            let raw = serde_json::to_vec(&pack)?;
            engine.store.write_memory_pack(&engine.cfg.device_id, &pack_id, &raw)?;
            wrote_pack = true;
        }
    }

    Ok((chunks.len(), embedded_cnt, wrote_pack))
}

/// Import an `age`-encrypted memory pack fetched during `Engine::sync` or `reindex`.
pub fn import_encrypted_pack(engine: &Engine, object_key: &str, sealed: &[u8]) -> Result<bool> {
    let plain = engine.store.open_memory_pack(sealed)?;
    let pack: MemoryPack = serde_json::from_slice(&plain)?;
    if pack.format != MEMORY_PACK_FORMAT {
        return Ok(false);
    }
    if engine.index.is_deleted(&pack.snapshot)? {
        return Ok(false);
    }
    let Some(mut row) = engine.index.session(&pack.key)? else {
        return Ok(false);
    };
    // Only apply to the session's active snapshot (or if the session has no memory yet).
    if let Some((fp, snap, existing_model)) = source_state(&engine.index, &pack.key)? {
        let same = (!row.snapshot.is_empty() && snap == row.snapshot) || (!row.fingerprint.is_empty() && fp == row.fingerprint);
        if same && (!existing_model.is_empty() || pack.model_id.is_empty()) {
            engine.index.kv_set(&format!("mem-imported:{object_key}"), "1")?;
            return Ok(false);
        }
        if !row.snapshot.is_empty() && !pack.snapshot.is_empty() && row.snapshot != pack.snapshot {
            return Ok(false);
        }
    }
    if row.meta.title.is_empty() {
        row.meta.title = pack.title.clone();
    }
    if row.meta.project.is_empty() {
        row.meta.project = pack.project.clone();
    }
    let mut chunks = Vec::with_capacity(pack.chunks.len());
    let mut vecs = Vec::with_capacity(pack.chunks.len());
    let mut has_vecs = !pack.model_id.is_empty() && pack.dims > 0;
    for pc in &pack.chunks {
        let safe_body = crate::redact::sanitize_memory(&pc.body);
        let tokens = tokenize_for_fts(&safe_body).join(" ");
        chunks.push(ChunkRecord {
            chunk_idx: pc.chunk_idx,
            turn_start: pc.turn_start,
            turn_end: pc.turn_end,
            ts: pc.ts,
            body: safe_body,
            tokens,
        });
        if has_vecs && pc.vec.len() == pack.dims {
            vecs.push((pc.scale, pc.vec.clone()));
        } else {
            has_vecs = false;
        }
    }
    upsert_session_memory(
        &engine.index,
        &row,
        &chunks,
        if has_vecs { &pack.model_id } else { "" },
        if has_vecs { pack.dims } else { 0 },
        has_vecs.then_some(vecs.as_slice()),
    )?;
    engine.index.kv_set(&format!("mem-imported:{object_key}"), "1")?;
    Ok(true)
}

// ------------------------------------------------------------------ Status, Backfill & Recall

pub fn status(engine: &Engine) -> Result<MemoryStatus> {
    let spec = active_model_spec_for(&engine.paths);
    let test_embedder = is_test_embedder_enabled_for(&engine.paths);
    let dir = model_dir_for(&engine.paths, &spec.id);
    let model_downloaded = !test_embedder && is_model_downloaded(&dir);
    let model_ready = test_embedder || model_downloaded;
    let model_bytes = if test_embedder {
        0
    } else if model_downloaded {
        model_disk_bytes(&dir)
    } else {
        spec.expected_bytes
    };

    let total_sessions: i64 = engine.index.conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
    let indexed_sessions: i64 = engine
        .index
        .conn
        .query_row("SELECT COUNT(*) FROM memory_sources s WHERE EXISTS(SELECT 1 FROM sessions x WHERE x.key=s.key)", [], |r| r.get(0))?;
    let embedded_sessions: i64 = if model_ready {
        engine.index.conn.query_row(
            "SELECT COUNT(*) FROM memory_sources s WHERE s.model_id = ?1 AND EXISTS(SELECT 1 FROM sessions x WHERE x.key=s.key)",
            [&spec.id],
            |r| r.get(0),
        )?
    } else {
        0
    };
    let total_chunks: i64 = engine.index.conn.query_row("SELECT COUNT(*) FROM memory_chunks", [], |r| r.get(0))?;
    let embedded_chunks: i64 = if model_ready {
        engine
            .index
            .conn
            .query_row("SELECT COUNT(*) FROM memory_vectors WHERE model_id=?", [&spec.id], |r| r.get(0))?
    } else {
        0
    };

    let pending_sessions: i64 = if model_ready {
        engine.index.conn.query_row(
            "SELECT COUNT(*) FROM sessions s LEFT JOIN memory_sources m ON m.key=s.key
             WHERE m.key IS NULL OR (s.fingerprint<>'' AND m.fingerprint<>s.fingerprint) OR m.model_id<>?1",
            [&spec.id],
            |r| r.get(0),
        )?
    } else {
        engine.index.conn.query_row(
            "SELECT COUNT(*) FROM sessions s LEFT JOIN memory_sources m ON m.key=s.key
             WHERE m.key IS NULL OR (s.fingerprint<>'' AND m.fingerprint<>s.fingerprint)",
            [],
            |r| r.get(0),
        )?
    };

    let text_bytes: i64 = engine
        .index
        .conn
        .query_row("SELECT COALESCE(SUM(length(body) + length(tokens) + length(title) + 64), 0) FROM memory_chunks", [], |r| r.get(0))?;
    let vec_bytes: i64 = engine
        .index
        .conn
        .query_row("SELECT COALESCE(SUM(length(vec) + 24), 0) FROM memory_vectors", [], |r| r.get(0))?;
    let synced_packs = engine.store.local.list("memory").map(|v| v.len() as u64).unwrap_or(0);

    let mode = if model_ready { RecallMode::Hybrid } else { RecallMode::Bm25 };

    Ok(MemoryStatus {
        model_id: spec.id,
        model_name: spec.name,
        dims: spec.dims,
        model_bytes,
        model_dir: dir.display().to_string(),
        model_downloaded,
        model_ready,
        test_embedder,
        mode,
        indexed_sessions: indexed_sessions.max(0) as u64,
        embedded_sessions: embedded_sessions.max(0) as u64,
        total_sessions: total_sessions.max(0) as u64,
        pending_sessions: pending_sessions.max(0) as u64,
        total_chunks: total_chunks.max(0) as u64,
        embedded_chunks: embedded_chunks.max(0) as u64,
        index_bytes: (text_bytes + vec_bytes).max(0) as u64,
        synced_packs,
        paused: engine.cfg.paused,
    })
}

pub fn backfill(
    engine: &mut Engine,
    max_sessions: Option<usize>,
    respect_pause: bool,
    progress: Progress,
) -> Result<BackfillReport> {
    crate::util::background_thread();
    let _ = engine.reload();
    if respect_pause && engine.cfg.paused {
        return Ok(BackfillReport {
            paused: true,
            mode: status(engine)?.mode,
            ..Default::default()
        });
    }

    // Remove orphan memory sources whose session no longer exists.
    let orphans: Vec<String> = {
        let mut st = engine
            .index
            .conn
            .prepare("SELECT m.key FROM memory_sources m WHERE NOT EXISTS(SELECT 1 FROM sessions s WHERE s.key=m.key)")?;
        let rows = st.query_map([], |r| r.get(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    for k in &orphans {
        delete_session_memory_inner(&engine.index, k)?;
    }

    let embedder = ActiveEmbedder::try_load(&engine.paths);
    let model_ready = embedder.is_some();
    let stage = if model_ready { "embed" } else { "index" };
    let target_model = embedder.as_ref().map(|e| e.model_id().to_string()).unwrap_or_default();
    let mode = if model_ready { RecallMode::Hybrid } else { RecallMode::Bm25 };

    let (all_rows, _) = engine.index.list_sessions(&crate::index::Filter::default())?;
    let mut rep = BackfillReport {
        removed_sessions: orphans.len(),
        mode,
        ..Default::default()
    };

    let mut todo = Vec::new();
    for row in all_rows {
        if session_needs_indexing(&engine.index, &row, &target_model)? {
            todo.push(row);
        } else {
            rep.skipped_unchanged += 1;
        }
    }

    let cap = max_sessions.unwrap_or(todo.len()).min(todo.len());
    rep.remaining_sessions = todo.len().saturating_sub(cap);
    progress(stage, 0, cap, "");

    for (i, row) in todo.into_iter().take(cap).enumerate() {
        if respect_pause && i > 0 && i % 4 == 0 {
            if let Ok(cfg) = crate::config::Config::load_or_init(&engine.paths) {
                if cfg.paused {
                    rep.paused = true;
                    rep.remaining_sessions += cap - i;
                    break;
                }
            }
        }
        progress(stage, i, cap, &row.key);
        match index_one_session(engine, &row, embedder.as_ref()) {
            Ok((c, e, packed)) => {
                rep.indexed_sessions += 1;
                rep.chunks_written += c;
                rep.chunks_embedded += e;
                if packed {
                    rep.packs_written += 1;
                }
            }
            Err(err) => {
                // A remote moved-out session without raw packs here cannot be re-parsed
                // locally unless its memory pack was synced; record without failing the batch.
                rep.failed.push((row.key.clone(), format!("{err:#}")));
            }
        }
        progress(stage, i + 1, cap, &row.key);
    }
    if !rep.paused {
        progress(stage, cap, cap, "");
    }
    Ok(rep)
}

pub fn rebuild(engine: &mut Engine, progress: Progress) -> Result<BackfillReport> {
    engine.index.conn.execute_batch(
        "BEGIN IMMEDIATE;
         DELETE FROM memory_vectors;
         DELETE FROM memory_fts;
         DELETE FROM memory_chunks;
         DELETE FROM memory_sources;
         DELETE FROM kv WHERE substr(k, 1, 13)='mem-imported:';
         COMMIT;",
    )?;
    // Re-import any synced remote memory packs first so remote moved-out sessions stay searchable.
    if let Ok(keys) = engine.store.local.list("memory") {
        for k in keys {
            if let Ok(sealed) = engine.store.local.get(&k) {
                let _ = import_encrypted_pack(engine, &k, &sealed);
            }
        }
    }
    backfill(engine, None, false, progress)
}

/// Index specific session keys incrementally (called by `Engine::backup` and `Engine::archive`),
/// and ensure backed-up sessions have an `age`-encrypted memory pack ready for `sync`.
pub fn index_keys_incremental(engine: &Engine, keys: &[String]) -> Result<()> {
    if keys.is_empty() {
        return Ok(());
    }
    let embedder = ActiveEmbedder::try_load(&engine.paths);

    // Keep synchronous neural embedding bounded during huge initial backups (>32 sessions)
    // so backup stays snappy while BM25 + small batches embed immediately.
    let mut neural_budget = 32usize;

    for key in keys {
        let Some(row) = engine.index.session(key)? else { continue };
        let avail_emb = if embedder.is_some() && neural_budget > 0 {
            embedder.as_ref()
        } else {
            None
        };
        let target_model = avail_emb.map(|e| e.model_id()).unwrap_or("");
        let need_db = session_needs_indexing(&engine.index, &row, target_model)?;
        let existing_model = if !need_db {
            source_state(&engine.index, &row.key)?
                .map(|(_, _, mid)| mid)
                .unwrap_or_default()
        } else {
            String::new()
        };
        let effective_pack_model = if !target_model.is_empty() {
            target_model
        } else {
            existing_model.as_str()
        };
        let expected_tag = model_pack_tag(effective_pack_model);
        let need_pack = row.device == engine.cfg.device_id
            && !row.snapshot.is_empty()
            && !engine
                .store
                .local
                .exists(&format!("memory/{}/{}-{expected_tag}", engine.cfg.device_id, row.snapshot))
                .unwrap_or(false)
            // Never overwrite existing neural vectors with a BM25-only pass just to emit a pack.
            && (avail_emb.is_some() || existing_model.is_empty());
        if !need_db && !need_pack {
            continue;
        }
        if avail_emb.is_some() {
            neural_budget -= 1;
        }
        let _ = index_one_session(engine, &row, avail_emb);
    }
    Ok(())
}

// ------------------------------------------------------------------ Hybrid Recall

#[derive(PartialEq)]
struct ScoredId(f32, i64);
impl Eq for ScoredId {}
impl PartialOrd for ScoredId {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for ScoredId {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // Reverse order so BinaryHeap acts as a min-heap of top-K highest scores.
        other.0.total_cmp(&self.0).then_with(|| other.1.cmp(&self.1))
    }
}

struct RawCandidate {
    id: i64,
    key: String,
    chunk_idx: u32,
    agent: AgentKind,
    session_id: String,
    device: String,
    title: String,
    project: String,
    ts: i64,
    turn_start: u32,
    turn_end: u32,
    body: String,
}

pub fn recall(engine: &Engine, q: &RecallQuery) -> Result<RecallResult> {
    let t0 = std::time::Instant::now();
    let st = status(engine)?;
    let clean_query = crate::redact::sanitize_memory(q.query.trim());
    let limit = q.limit.clamp(1, 50);
    let neighbors = q.neighbors.min(3);

    if clean_query.is_empty() {
        return Ok(RecallResult {
            query: String::new(),
            mode: st.mode,
            model_id: st.model_id,
            model_ready: st.model_ready,
            indexed_sessions: st.indexed_sessions,
            embedded_sessions: st.embedded_sessions,
            total_sessions: st.total_sessions,
            elapsed_ms: 0,
            hits: vec![],
        });
    }

    // If `memory_chunks` is completely empty on a cold first CLI/MCP call before
    // backup or backfill ran, opportunistically index up to 24 recent local sessions
    // for instant out-of-the-box recall.
    if st.total_chunks == 0 && st.total_sessions > 0 {
        let (rows, _) = engine.index.list_sessions(&crate::index::Filter {
            limit: Some(24),
            ..Default::default()
        })?;
        let keys: Vec<String> = rows.into_iter().map(|r| r.key).collect();
        let _ = index_keys_incremental(engine, &keys);
    }

    let project_filter = q.project.as_ref().map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty());
    let agent_slug = q.agent.map(|a| a.slug().to_string());
    let since_ms = q.since_ms.unwrap_or(i64::MIN);

    // 1. Lexical channel (FTS5 BM25 over CJK bigrams + code identifiers).
    let (fts_expr, query_tokens, code_tokens) = build_fts_query(&clean_query);
    let mut lex_ranks: HashMap<i64, (usize, f32)> = HashMap::new();
    if let Some(expr) = &fts_expr {
        let mut st_fts = engine.index.conn.prepare_cached(
            "SELECT c.id, -bm25(memory_fts, 3.0, 1.0) AS bscore, c.agent, c.project, c.ts
             FROM memory_fts
             JOIN memory_chunks c ON c.id = memory_fts.rowid
             WHERE memory_fts MATCH ?1
             ORDER BY bm25(memory_fts, 3.0, 1.0) ASC
             LIMIT ?2",
        )?;
        let rows = st_fts.query_map(params![expr, (CANDIDATE_LIMIT * 4) as i64], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, f64>(1)? as f32,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?;
        let mut rank = 0usize;
        for item in rows {
            let (id, bscore, ag, proj, ts) = item?;
            if let Some(want_ag) = &agent_slug {
                if &ag != want_ag {
                    continue;
                }
            }
            if ts < since_ms {
                continue;
            }
            if let Some(pf) = &project_filter {
                if !proj.to_lowercase().contains(pf) {
                    continue;
                }
            }
            rank += 1;
            lex_ranks.insert(id, (rank, bscore.max(0.0)));
            if rank >= CANDIDATE_LIMIT {
                break;
            }
        }
    }

    // 2. Semantic channel (int8 quantized L2-normalized cosine similarity).
    let embedder = ActiveEmbedder::try_load(&engine.paths);
    let mut sem_ranks: HashMap<i64, (usize, f32)> = HashMap::new();
    let mut used_semantic = false;

    if let Some(emb) = &embedder {
        let active_mid = emb.model_id();
        let has_vecs: bool = engine
            .index
            .conn
            .query_row("SELECT 1 FROM memory_vectors WHERE model_id=? LIMIT 1", [active_mid], |_| Ok(true))
            .optional()?
            .unwrap_or(false);
        if has_vecs {
            if let Ok(qvec) = emb.embed_query(&clean_query) {
                used_semantic = true;
                let (q_scale, q_bytes) = quantize_int8(&qvec);
                let mut heap: BinaryHeap<ScoredId> = BinaryHeap::with_capacity(CANDIDATE_LIMIT + 1);

                let mut st_vec = engine.index.conn.prepare_cached(
                    "SELECT v.chunk_id, v.scale, v.vec, c.agent, c.project, c.ts
                     FROM memory_vectors v
                     JOIN memory_chunks c ON c.id = v.chunk_id
                     WHERE v.model_id = ?1",
                )?;
                let mut rows = st_vec.query([active_mid])?;
                while let Some(r) = rows.next()? {
                    let ag_ref = r.get_ref(3)?.as_str().unwrap_or("");
                    if let Some(want_ag) = &agent_slug {
                        if ag_ref != want_ag {
                            continue;
                        }
                    }
                    let ts: i64 = r.get(5)?;
                    if ts < since_ms {
                        continue;
                    }
                    if let Some(pf) = &project_filter {
                        let proj_ref = r.get_ref(4)?.as_str().unwrap_or("");
                        if !proj_ref.to_lowercase().contains(pf) {
                            continue;
                        }
                    }
                    let id: i64 = r.get(0)?;
                    let d_scale = r.get::<_, f64>(1)? as f32;
                    let d_bytes = r.get_ref(2)?.as_bytes().unwrap_or(&[]);
                    let cos = dot_int8(q_scale, &q_bytes, d_scale, d_bytes);
                    if heap.len() < CANDIDATE_LIMIT {
                        heap.push(ScoredId(cos, id));
                    } else if let Some(top) = heap.peek() {
                        if cos > top.0 {
                            heap.pop();
                            heap.push(ScoredId(cos, id));
                        }
                    }
                }

                let mut top_sem: Vec<(i64, f32)> = heap.into_iter().map(|ScoredId(s, id)| (id, s)).collect();
                top_sem.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                for (idx, (id, cos)) in top_sem.into_iter().enumerate() {
                    sem_ranks.insert(id, (idx + 1, cos));
                }
            }
        }
    }

    let mut candidate_ids: Vec<i64> = lex_ranks.keys().chain(sem_ranks.keys()).copied().collect();
    candidate_ids.sort_unstable();
    candidate_ids.dedup();

    let actual_mode = if used_semantic { RecallMode::Hybrid } else { RecallMode::Bm25 };
    let refreshed = status(engine)?;
    if candidate_ids.is_empty() {
        return Ok(RecallResult {
            query: clean_query,
            mode: actual_mode,
            model_id: refreshed.model_id,
            model_ready: refreshed.model_ready,
            indexed_sessions: refreshed.indexed_sessions,
            embedded_sessions: refreshed.embedded_sessions,
            total_sessions: refreshed.total_sessions,
            elapsed_ms: t0.elapsed().as_millis() as u64,
            hits: vec![],
        });
    }

    // 3. Load candidate rows, apply RRF + rerank + recency boost.
    let now = now_ms();
    let q_lower = clean_query.to_lowercase();
    let check_phrase = q_lower.chars().count() >= 3;
    let max_lex_bscore = lex_ranks
        .values()
        .map(|(_, b)| *b)
        .fold(0.0f32, f32::max)
        .max(1e-6);

    let mut scored: Vec<(f32, Option<f32>, Option<f32>, RawCandidate)> = Vec::with_capacity(candidate_ids.len());
    let mut st_chunk = engine.index.conn.prepare_cached(
        "SELECT id, key, chunk_idx, agent, session_id, device, title, project, ts, turn_start, turn_end, body
         FROM memory_chunks WHERE id = ?1",
    )?;

    for id in candidate_ids {
        let Some(cand) = st_chunk
            .query_row([id], |r| {
                let ag: String = r.get(3)?;
                Ok(RawCandidate {
                    id: r.get(0)?,
                    key: r.get(1)?,
                    chunk_idx: r.get::<_, i64>(2)? as u32,
                    agent: AgentKind::parse(&ag).unwrap_or(AgentKind::Claude),
                    session_id: r.get(4)?,
                    device: r.get(5)?,
                    title: r.get(6)?,
                    project: r.get(7)?,
                    ts: r.get(8)?,
                    turn_start: r.get::<_, i64>(9)? as u32,
                    turn_end: r.get::<_, i64>(10)? as u32,
                    body: r.get(11)?,
                })
            })
            .optional()?
        else {
            continue;
        };

        let hay = format!("{}\n{}", cand.title, cand.body).to_lowercase();
        let exact_phrase = if check_phrase && hay.contains(&q_lower) { 1.0f32 } else { 0.0f32 };
        let token_cov = if query_tokens.is_empty() {
            0.0
        } else {
            let matched = query_tokens.iter().filter(|t| hay.contains(t.as_str())).count();
            matched as f32 / query_tokens.len() as f32
        };
        let code_cov = if code_tokens.is_empty() {
            0.0
        } else {
            let matched = code_tokens.iter().filter(|t| hay.contains(t.as_str())).count();
            matched as f32 / code_tokens.len() as f32
        };
        let proximity = compute_proximity(&hay, &query_tokens);

        let lex = lex_ranks.get(&id).copied();
        let sem = sem_ranks.get(&id).copied();
        let mut rrf = 0.0f32;
        if let Some((r, bscore)) = lex {
            let lex_weight = if !used_semantic {
                1.0
            } else if !code_tokens.is_empty() && code_cov > 0.0 {
                1.25
            } else {
                // Prevent weak partial bigram matches in same-language distractors from
                // drowning out high-confidence cross-lingual semantic hits (CN <-> EN).
                let rel_bm25 = (bscore / max_lex_bscore).clamp(0.0, 1.0).sqrt();
                (token_cov * 1.5).clamp(0.0, 1.0) * rel_bm25
            };
            rrf += lex_weight / (25.0 + r as f32);
        }
        if let Some((r, cos)) = sem {
            rrf += (1.0 / (20.0 + r as f32)) + 0.065 * cos.max(0.0);
        }

        let age_days = ((now.saturating_sub(cand.ts)).max(0) as f32) / 86_400_000.0;
        let recency = 2.0f32.powf(-age_days / 45.0).clamp(0.0, 1.0);

        let final_score = rrf
            * (1.0 + 0.30 * exact_phrase + 0.35 * code_cov + 0.15 * token_cov + 0.10 * proximity)
            * (1.0 + 0.06 * recency);

        scored.push((final_score, sem.map(|x| x.1), lex.map(|x| x.1), cand));
    }

    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.3.ts.cmp(&a.3.ts)).then_with(|| a.3.id.cmp(&b.3.id)));

    // 4. Select top hits (suppress immediate overlapping chunks when plenty of sessions match)
    // and attach double-masked `±neighbors` chunks.
    let distinct_session_count = scored.iter().map(|s| s.3.key.as_str()).collect::<HashSet<_>>().len();
    let per_session_cap = if distinct_session_count > 2 { 3usize } else { limit };
    let mut per_session: HashMap<String, usize> = HashMap::new();
    let mut chosen_chunks: HashSet<(String, u32)> = HashSet::new();
    let mut hits = Vec::with_capacity(limit);

    for (score, sem_score, lex_score, cand) in scored {
        if hits.len() >= limit {
            break;
        }
        let count = per_session.entry(cand.key.clone()).or_insert(0);
        if *count >= per_session_cap {
            continue;
        }
        // Avoid returning chunk N and chunk N+1 both as primary cards when neighbors>=1 already shows N+1,
        // unless we don't have enough other candidates.
        if neighbors >= 1 && distinct_session_count > 1 {
            let adj_prev = cand.chunk_idx > 0 && chosen_chunks.contains(&(cand.key.clone(), cand.chunk_idx - 1));
            let adj_next = chosen_chunks.contains(&(cand.key.clone(), cand.chunk_idx + 1));
            if adj_prev || adj_next {
                continue;
            }
        }
        *count += 1;
        chosen_chunks.insert((cand.key.clone(), cand.chunk_idx));

        let session_row = engine.index.session(&cand.key)?;
        let state = session_row.as_ref().map(|r| r.state).unwrap_or(State::Remote);
        let title = session_row
            .as_ref()
            .map(|r| r.meta.title.as_str())
            .filter(|t| !t.is_empty())
            .unwrap_or(&cand.title);
        let project = session_row
            .as_ref()
            .map(|r| r.meta.project.as_str())
            .filter(|p| !p.is_empty())
            .unwrap_or(&cand.project);

        let (before, after) = if neighbors > 0 {
            fetch_neighbors(&engine.index, &cand.key, cand.chunk_idx, neighbors as u32)?
        } else {
            (vec![], vec![])
        };

        // Second pass of double secret redaction on all output strings!
        let masked_project = crate::redact::mask(project);
        let resume = crate::agents::resume_command(cand.agent, &cand.session_id, &masked_project);
        hits.push(RecallHit {
            key: cand.key,
            agent: cand.agent,
            session_id: cand.session_id,
            title: crate::redact::mask(title),
            project: masked_project,
            state,
            is_put_away: state.is_put_away(),
            resume,
            device: cand.device,
            ts: cand.ts,
            chunk_idx: cand.chunk_idx,
            turn_start: cand.turn_start,
            turn_end: cand.turn_end,
            score,
            semantic_score: sem_score,
            lexical_score: lex_score,
            text: crate::redact::mask(&crate::redact::strip_blobs(&cand.body)),
            before,
            after,
        });
    }

    Ok(RecallResult {
        query: clean_query,
        mode: actual_mode,
        model_id: refreshed.model_id,
        model_ready: refreshed.model_ready,
        indexed_sessions: refreshed.indexed_sessions,
        embedded_sessions: refreshed.embedded_sessions,
        total_sessions: refreshed.total_sessions,
        elapsed_ms: t0.elapsed().as_millis() as u64,
        hits,
    })
}

fn fetch_neighbors(
    index: &Index,
    key: &str,
    center: u32,
    radius: u32,
) -> Result<(Vec<NeighborChunk>, Vec<NeighborChunk>)> {
    let low = center.saturating_sub(radius);
    let high = center.saturating_add(radius);
    let mut st = index.conn.prepare_cached(
        "SELECT chunk_idx, turn_start, turn_end, body
         FROM memory_chunks
         WHERE key = ?1 AND chunk_idx >= ?2 AND chunk_idx <= ?3 AND chunk_idx <> ?4
         ORDER BY chunk_idx ASC",
    )?;
    let rows = st.query_map(params![key, low as i64, high as i64, center as i64], |r| {
        let body: String = r.get(3)?;
        Ok(NeighborChunk {
            chunk_idx: r.get::<_, i64>(0)? as u32,
            turn_start: r.get::<_, i64>(1)? as u32,
            turn_end: r.get::<_, i64>(2)? as u32,
            text: crate::redact::mask(&crate::redact::strip_blobs(&body)),
        })
    })?;
    let mut before = Vec::new();
    let mut after = Vec::new();
    for item in rows {
        let n = item?;
        if n.chunk_idx < center {
            before.push(n);
        } else {
            after.push(n);
        }
    }
    Ok((before, after))
}

fn compute_proximity(hay: &str, query_tokens: &[String]) -> f32 {
    if query_tokens.len() < 2 {
        return 0.0;
    }
    let mut positions: Vec<usize> = query_tokens.iter().take(12).filter_map(|t| hay.find(t.as_str())).collect();
    if positions.len() < 2 {
        return 0.0;
    }
    positions.sort_unstable();
    let mut min_span = usize::MAX;
    for w in positions.windows(2) {
        min_span = min_span.min(w[1].saturating_sub(w[0]));
    }
    if min_span <= 64 {
        1.0
    } else if min_span <= 180 {
        0.5
    } else {
        0.0
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn cjk_and_code_tokenizer() {
        let toks = tokenize_for_fts("修复 Engine::sync_one 里的 SQLITE_BUSY 报错 readPackIndex");
        assert!(toks.contains(&"修复".to_string()));
        assert!(toks.contains(&"报错".to_string()));
        assert!(toks.contains(&"engine::sync_one".to_string()));
        assert!(toks.contains(&"sync_one".to_string()));
        assert!(toks.contains(&"sqlite_busy".to_string()));
        assert!(toks.contains(&"sqlite".to_string()));
        assert!(toks.contains(&"readpackindex".to_string()));
        assert!(toks.contains(&"pack".to_string()));
    }

    #[test]
    fn chunker_balances_fences_and_redacts_secrets() {
        let secret = "sk-ant-api03-SECRETKEY1234567890ABCDEF";
        let code = (0..120).map(|i| format!("let row_{i} = fetch_row({i});")).collect::<Vec<_>>().join("\n");
        let turns = vec![
            Turn {
                role: Role::User,
                text: format!("帮我排查 token={secret} 的问题"),
                ts: "2026-12-01T10:00:00Z".into(),
            },
            Turn {
                role: Role::Assistant,
                text: format!("看这段代码：\n```rust\n{code}\n```\n已经处理好了。"),
                ts: "2026-12-01T10:00:05Z".into(),
            },
        ];
        let chunks = chunk_transcript(&turns, 1000);
        assert!(chunks.len() >= 2);
        for c in &chunks {
            assert!(!c.body.contains("SECRETKEY1234567890"));
            assert!(!c.tokens.contains("secretkey1234567890"));
            let fences = c.body.matches("```").count();
            assert_eq!(fences % 2, 0, "unbalanced fences in chunk:\n{}", c.body);
            assert!(c.turn_start >= 1 && c.turn_end >= c.turn_start && c.turn_end <= 2);
        }
    }

    #[test]
    fn int8_quantization_preserves_cosine() {
        let a = test_embed("用批次加检查点做数据迁移");
        let b = test_embed("batch checkpoint data migration");
        let c = test_embed("unrelated css button border radius");
        let (sa, qa) = quantize_int8(&a);
        let (sb, qb) = quantize_int8(&b);
        let (sc, qc) = quantize_int8(&c);
        let sim_aa = dot_int8(sa, &qa, sa, &qa);
        let sim_ab = dot_int8(sa, &qa, sb, &qb);
        let sim_ac = dot_int8(sa, &qa, sc, &qc);
        assert!((sim_aa - 1.0).abs() < 0.03, "sim_aa={sim_aa}");
        assert!(sim_ab > sim_ac + 0.15, "sim_ab={sim_ab} vs sim_ac={sim_ac}");
    }

    #[test]
    fn lifecycle_redaction_archive_and_encrypted_sync() {
        use crate::config::{Config, Destination, DestinationKind, Paths};
        use crate::engine::{no_progress, ArchiveMode, Engine};
        use serde_json::json;

        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().to_path_buf();
        let nas = base.join("nas");
        std::fs::create_dir_all(&nas).unwrap();

        let mk_engine = |who: &str, with_nas: bool| -> Engine {
            let paths = Paths {
                config_file: base.join(format!("{who}-home/config.toml")),
                data_dir: base.join(format!("{who}-home/data")),
            };
            let mut cfg = Config::load_or_init(&paths).unwrap();
            cfg.agents.claude_dir = Some(base.join(format!("{who}/claude")));
            cfg.agents.codex_dir = Some(base.join(format!("{who}/codex")));
            cfg.agents.agy_cli_dir = Some(base.join(format!("{who}/agy-cli")));
            cfg.agents.agy_ide_dir = Some(base.join(format!("{who}/agy-ide")));
            cfg.in_use_minutes = 0;
            cfg.compression_level = 3;
            if with_nas {
                cfg.destinations = vec![Destination {
                    name: "nas".into(),
                    kind: DestinationKind::Folder { path: nas.clone() },
                }];
            }
            cfg.save(&paths).unwrap();
            let mut e = Engine::open_at(paths).unwrap();
            e.confirm_recovery_key().unwrap();
            e
        };

        // Seed synthetic Claude, Codex, and Antigravity sessions with embedded secrets.
        let s_ant = "sk-ant-api03-TOPSECRET9988776655443322";
        let s_ghp = "ghp_TOPSECRETGITHUBTOKEN1234567890";
        let s_bearer = "Bearer supersecrettokenvalue987654321";
        let s_age = "AGE-SECRET-KEY-1QQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQQ";

        let claude_id = "11111111-2222-4333-8444-555555555555";
        let claude_p = base.join("a/claude/-w-payments").join(format!("{claude_id}.jsonl"));
        std::fs::create_dir_all(claude_p.parent().unwrap()).unwrap();
        let long_pad = "详细架构推演与压测记录。".repeat(120);
        let claude_body = [
            json!({"type":"user","cwd":"/w/payments","timestamp":"2026-11-10T10:00:00Z","message":{"role":"user","content":format!("为什么订单迁移要用批次加检查点？顺便测下密钥 {s_ant} 和 {s_age}")}}),
            json!({"type":"assistant","cwd":"/w/payments","timestamp":"2026-11-10T10:01:00Z","message":{"model":"claude-opus-5-5","content":[{"type":"text","text":format!("因为单事务锁表会导致线上超时，采用 500 行一批配合幂等 checkpoint 可以随时断点续传。{long_pad}")}]}}),
            json!({"type":"user","cwd":"/w/payments","timestamp":"2026-11-10T10:02:00Z","message":{"role":"user","content":"那失败重试的退避策略怎么定？"}}),
            json!({"type":"assistant","cwd":"/w/payments","timestamp":"2026-11-10T10:03:00Z","message":{"model":"claude-opus-5-5","content":[{"type":"text","text":"使用指数退避（200ms 起步，上限 5s）并在死锁时只重试当前批次。"}]}}),
        ]
        .iter()
        .map(|v| v.to_string() + "\n")
        .collect::<String>();
        std::fs::write(&claude_p, claude_body).unwrap();

        let codex_id = "019a1111-2222-7333-8444-555555555555";
        let codex_p = base.join(format!("a/codex/sessions/2026/11/11/rollout-2026-11-11T09-00-00-{codex_id}.jsonl"));
        std::fs::create_dir_all(codex_p.parent().unwrap()).unwrap();
        let codex_body = [
            json!({"timestamp":"2026-11-11T09:00:00Z","type":"session_meta","payload":{"id":codex_id,"cwd":"/w/storage","model_provider":"openai"}}),
            json!({"timestamp":"2026-11-11T09:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":format!("排查并发写入报错，header 是 Authorization: {s_bearer}")}]}}),
            json!({"timestamp":"2026-11-11T09:00:02Z","type":"response_item","payload":{"type":"custom_tool_call_output","output":format!("error: database is locked (SQLITE_BUSY_SNAPSHOT code 517) with token {s_ghp}")}}),
            json!({"timestamp":"2026-11-11T09:00:03Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"根因是读事务升级写锁触发 SQLITE_BUSY_SNAPSHOT，改用 BEGIN IMMEDIATE 即可消除竞态。"}]}}),
        ]
        .iter()
        .map(|v| v.to_string() + "\n")
        .collect::<String>();
        std::fs::write(&codex_p, codex_body).unwrap();

        let agy_id = "99999999888877776666555544443333";
        let agy_p = base.join(format!("a/agy-ide/brain/{agy_id}/.system_generated/logs/transcript_full.jsonl"));
        std::fs::create_dir_all(agy_p.parent().unwrap()).unwrap();
        let agy_body = [
            json!({"type":"USER_INPUT","content":"Why did we choose pure-Rust candle over ONNX Runtime for universal macOS binaries?","created_at":"2026-11-12T08:00:00Z"}),
            json!({"type":"PLANNER_RESPONSE","model":"gemini-3","content":"Pure-Rust candle compiles cleanly into universal2 aarch64+x86_64 binaries and Windows MSVC without shipping 60MB C++ libonnxruntime dylibs.","created_at":"2026-11-12T08:00:10Z"}),
        ]
        .iter()
        .map(|v| v.to_string() + "\n")
        .collect::<String>();
        std::fs::write(&agy_p, agy_body).unwrap();

        // Enable deterministic test embedder scoped to this temp directory (no global env race).
        let empty_models = base.join("empty-models");
        std::fs::create_dir_all(&empty_models).unwrap();
        let scoped_mem = ScopedTestMemory::new(&base, true, &empty_models);

        let mut a = mk_engine("a", true);
        a.set_passphrase("correct horse battery").unwrap();
        a.backup(None, "manual", &no_progress).unwrap();

        let st = a.memory_status().unwrap();
        assert_eq!(st.mode, RecallMode::Hybrid);
        assert_eq!(st.indexed_sessions, 3);
        assert_eq!(st.embedded_sessions, 3);
        assert!(st.embedded_chunks >= 3);

        // 1. Bilingual + exact error recall across all 3 tools, with neighbor chunks.
        let r1 = a.recall(&RecallQuery { query: "batch checkpoint migration".into(), neighbors: 1, ..Default::default() }).unwrap();
        assert!(!r1.hits.is_empty());
        assert_eq!(r1.hits[0].agent, AgentKind::Claude);
        assert!(!r1.hits[0].after.is_empty() || !r1.hits[0].before.is_empty(), "expected neighbor chunk");

        let r2 = a.recall(&RecallQuery { query: "SQLITE_BUSY_SNAPSHOT".into(), ..Default::default() }).unwrap();
        assert_eq!(r2.hits[0].agent, AgentKind::Codex);
        assert!(r2.hits[0].text.contains("SQLITE_BUSY_SNAPSHOT"));

        let r3 = a.recall(&RecallQuery { query: "universal2 libonnxruntime dylibs".into(), ..Default::default() }).unwrap();
        assert_eq!(r3.hits[0].agent, AgentKind::Agy);

        // 2. Archive Claude (Keep) and Move out Codex + Agy (Move).
        let claude_key = format!("claude:{claude_id}");
        let codex_key = format!("codex:{codex_id}");
        let agy_key = format!("agy-ide:{agy_id}");
        a.archive(std::slice::from_ref(&claude_key), ArchiveMode::Keep, false, &no_progress).unwrap();
        a.archive(&[codex_key.clone(), agy_key.clone()], ArchiveMode::Move, false, &no_progress).unwrap();
        a.sync(&no_progress).unwrap();

        // Moved-out and hibernated sessions still recall verbatim on Device A!
        let r_moved = a.recall(&RecallQuery { query: "BEGIN IMMEDIATE".into(), ..Default::default() }).unwrap();
        assert_eq!(r_moved.hits[0].key, codex_key);
        assert_eq!(r_moved.hits[0].state, State::Moved);

        // 3. Assert ZERO plaintext secrets anywhere in SQLite or NAS memory packs!
        let secrets = ["TOPSECRET998877", "TOPSECRETGITHUB", "supersecrettokenvalue", "1QQQQQQQQQQQQQQQQ"];
        let db_bytes = std::fs::read(a.paths.index_db()).unwrap();
        let db_lossy = String::from_utf8_lossy(&db_bytes);
        for sec in secrets {
            assert!(!db_lossy.contains(sec), "secret {sec} leaked into SQLite index.db!");
        }
        let nas_mem_dir = nas.join("hibernut-store/memory");
        let mut pack_count = 0;
        for entry in walkdir::WalkDir::new(&nas_mem_dir).into_iter().flatten() {
            if entry.file_type().is_file() {
                pack_count += 1;
                let raw_cipher = std::fs::read(entry.path()).unwrap();
                assert!(
                    raw_cipher.starts_with(b"age-encryption.org/v1"),
                    "memory pack must be age-encrypted!"
                );
                let plain = a.store.open_memory_pack(&raw_cipher).unwrap();
                let plain_str = String::from_utf8_lossy(&plain);
                for sec in secrets {
                    assert!(!plain_str.contains(sec), "secret {sec} leaked inside decrypted memory pack!");
                }
            }
        }
        assert!(pack_count >= 3, "expected encrypted memory packs on NAS");

        // 4. Device B adopts key, syncs, and IMMEDIATELY recalls moved-out sessions without waking/restoring!
        let mut b = mk_engine("b", false);
        let dest = Destination { name: "nas".into(), kind: DestinationKind::Folder { path: nas.clone() } };
        assert!(b.add_destination(dest, Some("correct horse battery")).unwrap());
        let mut b = mk_engine("b", true);
        let srep = b.sync(&no_progress).unwrap();
        assert!(srep[0].error.is_none());

        let rb = b.recall(&RecallQuery { query: "SQLITE_BUSY_SNAPSHOT".into(), ..Default::default() }).unwrap();
        assert!(!rb.hits.is_empty());
        assert_eq!(rb.hits[0].session_id, codex_id);
        assert_eq!(rb.hits[0].state, State::Remote);
        for sec in secrets {
            assert!(!rb.hits[0].text.contains(sec));
        }

        let rb_cn = b.recall(&RecallQuery { query: "指数退避 死锁".into(), ..Default::default() }).unwrap();
        assert_eq!(rb_cn.hits[0].session_id, claude_id);

        // 5. Even if the embedder becomes unavailable later, subsequent backup -> sync must preserve
        // existing neural vectors and memory packs without downgrading or re-uploading `-bm25` packs.
        scoped_mem.set_test_embedder(false, &empty_models);
        a.backup(None, "auto", &no_progress).unwrap();
        let settle = a.sync(&no_progress).unwrap();
        assert_eq!(settle[0].uploaded, 0, "must not regenerate or re-upload memory packs: {:?}", settle[0]);
        scoped_mem.set_test_embedder(true, &empty_models);
        assert_eq!(a.memory_status().unwrap().embedded_sessions, 3);
    }

    #[test]
    fn separates_fulltext_indexed_sessions_from_embedded_sessions_and_stages() {
        use crate::config::{Config, Paths};
        use crate::engine::{no_progress, Engine};
        use serde_json::json;

        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().to_path_buf();
        let empty_models = base.join("empty-models");
        std::fs::create_dir_all(&empty_models).unwrap();

        let scoped_mem = ScopedTestMemory::new(&base, false, &empty_models);

        let paths = Paths {
            config_file: base.join("home/config.toml"),
            data_dir: base.join("home/data"),
        };
        let mut cfg = Config::load_or_init(&paths).unwrap();
        cfg.agents.claude_dir = Some(base.join("claude"));
        cfg.agents.codex_dir = Some(base.join("codex"));
        cfg.agents.agy_cli_dir = Some(base.join("agy-cli"));
        cfg.agents.agy_ide_dir = Some(base.join("agy-ide"));
        cfg.save(&paths).unwrap();

        for i in 0..3 {
            let sid = format!("11111111-2222-4333-8444-55555555550{i}");
            let p = base.join("claude/-w-proj").join(format!("{sid}.jsonl"));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            let body = format!(
                "{}\n{}\n",
                json!({"type":"user","cwd":"/w/proj","timestamp":"2026-12-01T10:00:00Z","message":{"role":"user","content":format!("Session {i} fulltext question")}}),
                json!({"type":"assistant","cwd":"/w/proj","timestamp":"2026-12-01T10:00:05Z","message":{"model":"claude-sonnet-4-5","content":[{"type":"text","text":format!("Session {i} verbatim answer")}]}})
            );
            std::fs::write(&p, body).unwrap();
        }

        let mut e = Engine::open_at(paths).unwrap();
        e.scan(&no_progress).unwrap();

        // 1. Before semantic model is enabled: backfill runs with stage "index" (BM25 full-text only).
        let stages = Mutex::new(Vec::<(String, usize, usize)>::new());
        let rep_bm25 = e
            .memory_backfill(None, &|st, done, total, _| {
                stages.lock().unwrap().push((st.to_string(), done, total));
            })
            .unwrap();
        assert_eq!(rep_bm25.indexed_sessions, 3);
        assert_eq!(rep_bm25.chunks_embedded, 0);
        let recorded = stages.lock().unwrap().clone();
        assert!(!recorded.is_empty());
        assert!(recorded.iter().all(|(s, _, _)| s == "index"), "expected stage 'index', got {recorded:?}");
        assert_eq!(recorded.last().cloned(), Some(("index".into(), 3, 3)));

        let st0 = e.memory_status().unwrap();
        assert!(!st0.model_ready);
        assert_eq!(st0.mode, RecallMode::Bm25);
        assert_eq!(st0.total_sessions, 3);
        assert_eq!(st0.indexed_sessions, 3);
        assert_eq!(st0.embedded_sessions, 0);
        assert_eq!(st0.embedded_chunks, 0);
        assert_eq!(st0.pending_sessions, 0);

        // 2. Semantic model becomes ready, BEFORE vector backfill runs:
        // indexed_sessions is 3 (full-text ready), while embedded_sessions MUST be 0 and pending_sessions 3!
        scoped_mem.set_test_embedder(true, &empty_models);
        let st1 = e.memory_status().unwrap();
        assert!(st1.model_ready);
        assert_eq!(st1.indexed_sessions, 3);
        assert_eq!(st1.embedded_sessions, 0);
        assert_eq!(st1.embedded_chunks, 0);
        assert_eq!(st1.pending_sessions, 3);

        // 3. Partial vector backfill (1 session) reports stage "embed" and increments embedded_sessions to 1.
        stages.lock().unwrap().clear();
        let rep_part = e
            .memory_backfill(Some(1), &|st, done, total, _| {
                stages.lock().unwrap().push((st.to_string(), done, total));
            })
            .unwrap();
        assert_eq!(rep_part.indexed_sessions, 1);
        assert!(rep_part.chunks_embedded >= 1);
        let recorded_embed = stages.lock().unwrap().clone();
        assert!(recorded_embed.iter().all(|(s, _, _)| s == "embed"), "expected stage 'embed', got {recorded_embed:?}");

        let st2 = e.memory_status().unwrap();
        assert_eq!(st2.indexed_sessions, 3);
        assert_eq!(st2.embedded_sessions, 1);
        assert_eq!(st2.pending_sessions, 2);

        // 4. Model download reports stage "download" and unbounded backfill embeds all remaining sessions.
        let dl_stages = Mutex::new(Vec::<String>::new());
        e.memory_download_model(&|st, _, _, _| dl_stages.lock().unwrap().push(st.to_string())).unwrap();
        assert!(dl_stages.lock().unwrap().iter().all(|s| s == "download"));

        let rep_rest = e.memory_backfill(None, &no_progress).unwrap();
        assert_eq!(rep_rest.indexed_sessions, 2);
        let st3 = e.memory_status().unwrap();
        assert_eq!(st3.indexed_sessions, 3);
        assert_eq!(st3.embedded_sessions, 3);
        assert_eq!(st3.pending_sessions, 0);
        assert_eq!(st3.embedded_chunks, st3.total_chunks);
    }
}
