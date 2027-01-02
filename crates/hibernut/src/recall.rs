//! Verbatim bilingual semantic + lexical search across Claude Code, Codex, and Antigravity.
//!
//! Design principles:
//! 1. Verbatim deterministic chunking over `Engine::transcript` (works identically
//!    for `Local`, `Archived`, `Moved`, `Gone`, and `Remote` sessions) — zero LLM
//!    summarization loss, balanced code fences, and every passage knows which
//!    messages of the conversation it is made of.
//! 2. Double secret redaction: `redact::sanitize_indexed` (`strip_blobs` + `mask`)
//!    runs before chunking, FTS tokenization, embedding, SQLite storage, and encrypted
//!    pack creation, and `redact::mask` runs again before returning any recall hit.
//! 3. On-demand local neural embedding via pure-Rust `candle` (`XLMRobertaModel` and
//!    `BertModel`) with `int8` L2-normalized vector quantization, graceful BM25-only
//!    degradation before model download, and deterministic `HIBERNUT_SEMANTIC_TEST_EMBEDDER=1`
//!    for fast offline unit/E2E testing.
//! 4. Hybrid retrieval: candidates from FTS5 BM25 (CJK bigrams, code identifiers
//!    and their parts) and `int8` vector cosine search, then one score for each:
//!    which words of the query it shows, weighted by how rare they are here, by
//!    who said them (an answer over a tool's log), and as whole words or only
//!    as parts; with the passages around it, the phrase, and its meaning.
//! 5. Encrypted cross-device sync: `age`-encrypted, zstd-compressed `memory/<device>/<pack>`
//!    objects travel alongside backups so another computer gets instant recall.

use crate::agents::AgentKind;
use crate::config::Paths;
use crate::engine::{Engine, Progress};
use crate::han::{fold, fold_lower};
use crate::index::{Index, SessionRow, State};
use crate::transcript::{parse_ts, Role, Turn};
use crate::util::now_ms;
use anyhow::{Context, Result};
use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::{bert, xlm_roberta};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// Default compact bilingual (Chinese + English + code) embedding model.
/// 6-layer XLM-RoBERTa (384d, BF16 safetensors ~223 MB total), CLS pooling.
pub const DEFAULT_MODEL_ID: &str = "ibm-granite/granite-embedding-107m-multilingual";
pub const TEST_MODEL_ID: &str = "hibernut-test-v1";
/// Set while the user has paused indexing. An old name, like `memory_*` in
/// index.rs: under a new one the pause would be forgotten.
pub const PAUSED: &str = "memory_paused";
const RECALL_PACK_FORMAT: u32 = 3;
const CHUNK_VERSION: &str = "v3";

const TARGET_CHUNK_CHARS: usize = 1350;
const MAX_CHUNK_CHARS: usize = 2100;
const MAX_SEQ_TOKENS: usize = 384;
const EMBED_BATCH_SIZE: usize = 8;
/// Passages whose vectors are stored together: what is lost at most when
/// hibernut is closed, and how long a pause takes to have an effect.
const EMBED_SLICE: usize = 64;
const CANDIDATE_LIMIT: usize = 240;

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
            RecallMode::Bm25 => crate::i18n::s("全文搜索", "Full-text"),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SemanticStatus {
    pub model_id: String,
    pub model_name: String,
    pub dims: usize,
    pub model_bytes: u64,
    pub model_dir: String,
    pub model_downloaded: bool,
    pub model_ready: bool,
    pub test_embedder: bool,
    /// `hybrid` once any session has vectors.
    pub mode: RecallMode,
    pub coverage: Coverage,
    /// The same numbers as in `coverage`.
    pub indexed_sessions: u64,
    pub embedded_sessions: u64,
    pub total_sessions: u64,
    pub pending_sessions: u64,
    /// Without vectors yet (0 without a model).
    pub unembedded_sessions: u64,
    pub total_chunks: u64,
    pub embedded_chunks: u64,
    /// The whole of index.db, with its log.
    pub index_bytes: u64,
    pub synced_packs: u64,
    pub paused: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RecallQuery {
    pub query: String,
    pub agent: Option<AgentKind>,
    /// Part of the project's folder.
    pub project: Option<String>,
    /// Exactly this folder.
    pub project_exact: Option<String>,
    /// Only sessions of this computer (its id).
    pub device: Option<String>,
    /// Only sessions in one of these states (any if empty).
    pub states: Vec<State>,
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
            project_exact: None,
            device: None,
            states: vec![],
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
    pub message_start: u32,
    pub message_end: u32,
    pub text: String,
    pub segments: Vec<RecallSegment>,
}

/// One message's part of a passage.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallSegment {
    pub role: Role,
    pub tool: bool,
    /// In the person's place, but written by their tool.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub automatic: bool,
    pub message_index: u32,
    pub text: String,
}

/// The words of the query a passage has, as typed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RecallMatch {
    pub exact: Vec<String>,
    /// In another form, or only part of the word: `web` in `WebP`.
    pub partial: Vec<String>,
    /// How this passage writes them where that differs: `shrank` for `shrink`,
    /// 備份 for 备份.
    pub forms: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallHit {
    pub key: String,
    pub agent: AgentKind,
    pub session_id: String,
    pub title: String,
    pub project: String,
    pub state: State,
    pub is_put_away: bool,
    pub resume: Option<String>,
    pub device: String,
    pub ts: i64,
    pub chunk_idx: u32,
    pub turn_start: u32,
    pub turn_end: u32,
    /// The passage's messages, counted from 0 in the whole conversation.
    pub message_start: u32,
    pub message_end: u32,
    /// The one that matches best: where to open the conversation.
    pub message_index: u32,
    /// Whose message that is.
    pub kind: Role,
    #[serde(rename = "match")]
    pub matched: RecallMatch,
    pub score: f32,
    /// 0–1; none if this passage has no vector (yet).
    pub semantic_score: Option<f32>,
    /// 0–1.
    pub lexical_score: f32,
    pub text: String,
    pub segments: Vec<RecallSegment>,
    pub before: Vec<NeighborChunk>,
    pub after: Vec<NeighborChunk>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RecallResult {
    pub query: String,
    /// How this query was answered: `hybrid` only if vectors of the sessions
    /// searched took part.
    pub mode: RecallMode,
    pub model_id: String,
    pub model_ready: bool,
    /// Of the whole library.
    pub coverage: Coverage,
    /// How many sessions the filters leave, and how many of those have vectors.
    pub searched_sessions: u64,
    pub searched_embedded_sessions: u64,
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
    let raw = std::env::var("HIBERNUT_SEMANTIC_MODEL")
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
pub struct ScopedTestEmbedder {
    prefix: PathBuf,
}

impl ScopedTestEmbedder {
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

impl Drop for ScopedTestEmbedder {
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
    std::env::var("HIBERNUT_SEMANTIC_TEST_EMBEDDER")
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

/// Short deterministic tag for encrypted recall pack filenames.
pub fn model_pack_tag(model_id: &str) -> String {
    if model_id.is_empty() {
        return format!("bm25{CHUNK_VERSION}");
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
        let client = crate::net::blocking(&endpoints[0])?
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
                            "下载语义模型失败（{}）。请检查网络（{}），或设置 HF_ENDPOINT 镜像后重试",
                            "Failed to download embedding model ({}). Check your connection ({}), or set HF_ENDPOINT, and retry",
                            url,
                            crate::net::proxy_hint()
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
    // A model doesn't take two texts for alike because both ask "how did we".
    feats.retain(|f| !is_stopword(f));
    // Nor does a line repeated twelve times drown the rest of a passage.
    feats.sort_unstable();
    feats.dedup();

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

/// One message's part of a chunk: `body[start..end]`, without its header line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Seg(pub Role, /** message index */ pub u32, pub u32, pub u32);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkRecord {
    pub chunk_idx: u32,
    /// Counted from 1 (`transcript::turn_numbers`).
    pub turn_start: u32,
    pub turn_end: u32,
    /// Counted from 0, in the whole conversation including tool messages.
    pub msg_start: u32,
    pub msg_end: u32,
    pub ts: i64,
    pub body: String,
    pub segs: Vec<Seg>,
}

impl ChunkRecord {
    /// What full-text search sees: the messages, not their headers.
    fn tokens(&self) -> String {
        segments(&self.body, &self.segs).iter().flat_map(|(_, t)| tokenize_for_fts(t)).collect::<Vec<_>>().join(" ")
    }
}

/// The messages of a chunk. Should the text not be what the offsets were made
/// for, nothing of it is left out.
fn segments<'a>(body: &'a str, segs: &[Seg]) -> Vec<(Seg, &'a str)> {
    let mut at = 0;
    let ok = segs.iter().all(|s| {
        let fits = s.2 as usize >= at && s.3 >= s.2 && body.is_char_boundary(s.2 as usize) && body.is_char_boundary(s.3 as usize);
        at = s.3 as usize;
        fits
    });
    if !ok || segs.is_empty() {
        let first = segs.first().map(|s| (s.0, s.1)).unwrap_or((Role::Assistant, 0));
        return vec![(Seg(first.0, first.1, 0, body.len() as u32), body)];
    }
    let last = segs.len() - 1;
    segs.iter()
        .enumerate()
        .map(|(i, s)| {
            let end = if i == last { body.len() } else { s.3 as usize };
            (Seg(s.0, s.1, s.2, end as u32), &body[s.2 as usize..end])
        })
        .collect()
}

const AUTOMATIC: &str = "**Automatic**";

fn role_header(t: &Turn) -> &'static str {
    match t.role {
        Role::User if t.automatic() => AUTOMATIC,
        Role::User => "**User**",
        Role::Assistant => "**Assistant**",
        Role::Tool => "`Tool`",
    }
}

/// Deterministic verbatim chunking over canonical `Engine::transcript` messages.
/// Preserves exact lines, balances Markdown code fences when splitting oversized
/// messages, and masks secrets before anything is cut.
pub fn chunk_transcript(messages: &[Turn], fallback_ts: i64) -> Vec<ChunkRecord> {
    let turns = crate::transcript::turn_numbers(messages);
    let mut out: Vec<ChunkRecord> = Vec::new();
    let mut cur: Option<ChunkRecord> = None;
    let mut cur_chars = 0usize;
    let mut running_ts = fallback_ts;

    for (idx, t) in messages.iter().enumerate() {
        let p = parse_ts(&t.ts);
        if p > 0 {
            running_ts = p;
        }
        // Or each question ever asked here would outrank its answer.
        if t.echo {
            continue;
        }
        let clean = crate::redact::sanitize_indexed(t.text.trim());
        if clean.is_empty() {
            continue;
        }
        let who = role_header(t);
        let parts = split_preserving_fences(&clean, MAX_CHUNK_CHARS.saturating_sub(32));
        let multi = parts.len() > 1;
        for (pi, part) in parts.into_iter().enumerate() {
            // A part may look different without the text it was cut from.
            let part = crate::redact::mask(&part);
            let header = if multi { format!("{who} · #{} ({}/…)\n", idx + 1, pi + 1) } else { format!("{who} · #{}\n", idx + 1) };
            let chars = header.chars().count() + part.chars().count();
            let starts_new_exchange = t.role == Role::User && cur_chars >= TARGET_CHUNK_CHARS / 2;
            let would_exceed = cur_chars + 2 + chars > MAX_CHUNK_CHARS || (cur_chars >= TARGET_CHUNK_CHARS && chars > 220);
            if starts_new_exchange || would_exceed {
                out.extend(cur.take());
            }
            let c = cur.get_or_insert_with(|| {
                cur_chars = 0;
                ChunkRecord {
                    chunk_idx: out.len() as u32,
                    turn_start: turns[idx] as u32,
                    turn_end: 0,
                    msg_start: idx as u32,
                    msg_end: 0,
                    ts: 0,
                    body: String::new(),
                    segs: vec![],
                }
            });
            if !c.body.is_empty() {
                c.body.push_str("\n\n");
                cur_chars += 2;
            }
            c.body.push_str(&header);
            let start = c.body.len() as u32;
            c.body.push_str(&part);
            c.segs.push(Seg(t.role, idx as u32, start, c.body.len() as u32));
            c.turn_end = turns[idx] as u32;
            c.msg_end = idx as u32;
            c.ts = running_ts;
            cur_chars += chars;
        }
    }
    out.extend(cur);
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

/// `C++`, `C#`, `.NET`: a name that is a letter or another word without its
/// signs. `text[start..end]` is a whole run of code characters.
fn signed_name(text: &str, start: usize, end: usize) -> Option<&str> {
    let run = &text[start..end];
    let sign = ["++", "#"].into_iter().find(|s| text[end..].starts_with(s));
    if let Some(sign) = sign {
        let word = run.rsplit(['.', ':', '-', '_']).next().filter(|w| w.ends_with(|c: char| c.is_ascii_alphabetic()))?;
        let to = end + sign.len();
        // `C++17` is that too; `Class#method`, `issue#12` and `a++b` aren't.
        let ends = text[to..].chars().next().is_none_or(|c| is_cjk(c) || !(c.is_alphabetic() || matches!(c, '_' | '+' | '#') || (sign == "#" && c.is_numeric())));
        return ends.then(|| &text[end - word.len()..to]);
    }
    let word = run.strip_prefix('.')?.trim_end_matches(['.', ':', '-', '_']);
    // Not a method after a call: `load().map`.
    let called = text[..start].ends_with([')', ']', '}']);
    (!word.is_empty() && !called && word.bytes().all(|b| b.is_ascii_alphabetic())).then(|| &text[start..start + 1 + word.len()])
}

/// Go through mixed Chinese, English and code, handing out each token and
/// whether it is a whole word there or only part of an identifier:
/// - CJK runs → overlapping bigrams (or the one character);
/// - `engine::sync_one` → itself, and the words `engine` and `sync_one`, whose
///   parts `sync` and `one` aren't whole words. Nor is the `web` of `WebP`;
/// - `C++` and `.NET` → themselves, and what is left without the signs.
///
/// Traditional Chinese comes out as Simplified.
fn each_token(text: &str, mut f: impl FnMut(&str, bool)) {
    let text = &*fold(text);
    let mut it = text.char_indices().peekable();
    while let Some((start, c)) = it.next() {
        let mut end = start + c.len_utf8();
        if is_cjk(c) {
            let mut prev = start;
            while let Some(&(i, c)) = it.peek().filter(|(_, c)| is_cjk(*c)) {
                it.next();
                end = i + c.len_utf8();
                f(&text[prev..end], true);
                prev = i;
            }
            if prev == start {
                f(&text[start..end], true);
            }
        } else if is_code_char(c) {
            while let Some(&(i, c)) = it.peek().filter(|(_, c)| is_code_char(*c) && !is_cjk(*c)) {
                it.next();
                end = i + c.len_utf8();
            }
            if let Some(name) = signed_name(text, start, end) {
                f(&name.to_lowercase(), true);
            }
            let raw = text[start..end].trim_matches(['.', ':', '-', '_']);
            // Lowercasing may change lengths, so find the boundaries first.
            let mut one = |s: &str, whole: bool| {
                if s.len() >= 2 || s.bytes().all(|b| b.is_ascii_digit()) && !s.is_empty() {
                    if s.bytes().any(|b| b.is_ascii_uppercase() || !b.is_ascii()) {
                        f(&s.to_lowercase(), whole);
                    } else {
                        f(s, whole);
                    }
                }
            };
            one(raw, true);
            for member in raw.split([':', '.']) {
                if member.len() != raw.len() && member.contains('-') {
                    one(member, true);
                }
                for word in member.split('-') {
                    if word.len() != raw.len() && word.len() >= 2 {
                        one(word, true);
                    }
                    for seg in word.split('_') {
                        if seg.len() != word.len() && seg.len() >= 2 {
                            one(seg, false);
                        }
                        for sub in split_camel(seg) {
                            if sub.len() >= 2 {
                                one(sub, false);
                            }
                        }
                    }
                }
            }
        }
    }
}

pub fn tokenize_for_fts(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    each_token(text, |t, _| out.push(t.to_string()));
    out
}

/// `readPackIndex` → read, Pack, Index; `HTTPServer` → HTTP, Server; `sha256` → sha, 256.
fn split_camel(s: &str) -> Vec<&str> {
    let b = s.as_bytes();
    if !b.is_ascii() {
        return vec![];
    }
    let mut parts = Vec::new();
    let mut start = 0;
    for i in 1..b.len() {
        let (prev, cur) = (b[i - 1], b[i]);
        let boundary = (prev.is_ascii_lowercase() && cur.is_ascii_uppercase())
            || (prev.is_ascii_uppercase() && cur.is_ascii_uppercase() && b.get(i + 1).is_some_and(u8::is_ascii_lowercase))
            || (prev.is_ascii_alphabetic() && cur.is_ascii_digit())
            || (prev.is_ascii_digit() && cur.is_ascii_alphabetic());
        if boundary {
            parts.push(&s[start..i]);
            start = i;
        }
    }
    if start > 0 {
        parts.push(&s[start..]);
    }
    parts
}

/// Forms the endings below don't lead back to their word. Only those that rarely
/// mean something else: not `left`, `saw` or `felt`.
const IRREGULAR: &[(&str, &[&str])] = &[
    ("add", &["added", "adding"]), ("become", &["became"]), ("begin", &["began", "begun"]), ("bind", &["bound"]), ("break", &["broke", "broken"]), ("bring", &["brought"]), ("build", &["built"]),
    ("buy", &["bought"]), ("catch", &["caught"]), ("choose", &["chose", "chosen"]), ("come", &["came"]), ("draw", &["drew", "drawn"]), ("eat", &["ate", "eaten"]), ("fall", &["fell", "fallen"]),
    ("find", &["found"]), ("fix", &["fixed", "fixing"]), ("forget", &["forgot", "forgotten"]), ("freeze", &["froze", "frozen"]), ("give", &["gave", "given"]), ("go", &["went", "gone", "goes"]),
    ("grow", &["grew", "grown"]), ("hang", &["hung"]), ("hide", &["hid", "hidden"]), ("hold", &["held"]), ("index", &["indices"]), ("keep", &["kept"]), ("know", &["knew", "known"]),
    ("lose", &["lost"]), ("overwrite", &["overwrote", "overwritten"]), ("pay", &["paid"]), ("rebuild", &["rebuilt"]), ("rewrite", &["rewrote", "rewritten"]), ("rise", &["rose", "risen"]), ("run", &["ran"]),
    ("sell", &["sold"]), ("send", &["sent"]), ("shake", &["shook", "shaken"]), ("shrink", &["shrank", "shrunk"]), ("sleep", &["slept"]), ("speak", &["spoke", "spoken"]), ("speed", &["sped"]),
    ("spend", &["spent"]), ("steal", &["stole", "stolen"]), ("stick", &["stuck"]), ("take", &["took", "taken"]), ("teach", &["taught"]), ("tell", &["told"]), ("think", &["thought"]),
    ("throw", &["threw", "thrown"]), ("try", &["tried", "tries"]), ("use", &["used", "uses", "using"]), ("wake", &["woke", "woken"]), ("win", &["won"]), ("write", &["wrote", "written"]),
];

/// `image`, `images` and `imaging` come to the same, as do `shrink` and `shrank`.
fn stem(t: &str) -> Cow<'_, str> {
    static BASE: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    let base = BASE.get_or_init(|| IRREGULAR.iter().flat_map(|(b, forms)| forms.iter().map(|f| (*f, *b))).collect());
    let t = base.get(t).copied().unwrap_or(t);
    // The settings of an app aren't what is set.
    if t.len() < 4 || t.starts_with("setting") || !t.bytes().all(|b| b.is_ascii_lowercase()) {
        return Cow::Borrowed(if t == "settings" { "setting" } else { t });
    }
    let cut = |end: &str, min: usize| t.strip_suffix(end).filter(|r| r.len() >= min);
    let mut s = t;
    if !t.ends_with("ss") {
        if let Some(r) = cut("ing", 4).or_else(|| cut("ed", 4)) {
            // `dropped`, `running`; but `called`, `passed`.
            let b = r.as_bytes();
            let twice = b[b.len() - 1] == b[b.len() - 2] && !b"aeiouls".contains(&b[b.len() - 1]);
            s = &r[..r.len() - usize::from(twice)];
        } else if let Some(r) = cut("s", 3) {
            s = r;
        }
    }
    match s.strip_suffix('y') {
        // `query` and `queries`, `retry` and `retried`.
        Some(r) if r.len() >= 2 && !r.ends_with(['a', 'e', 'i', 'o', 'u']) => Cow::Owned(format!("{r}i")),
        _ => Cow::Borrowed(s.strip_suffix('e').filter(|r| r.len() >= 3).unwrap_or(s)),
    }
}

/// How the forms of a word may be written, for looking them up in the index.
fn forms(t: &str) -> Vec<String> {
    let s = stem(t);
    let mut out = vec![t.to_string()];
    if !s.bytes().all(|b| b.is_ascii_lowercase()) {
        return out;
    }
    out.extend(["", "s", "e", "es", "ed", "ing"].map(|end| format!("{s}{end}")));
    if let Some(r) = s.strip_suffix('i') {
        out.extend(["y", "ying"].map(|end| format!("{r}{end}")));
    }
    if let Some(last) = s.chars().last() {
        out.extend(["ed", "ing"].map(|end| format!("{s}{last}{end}")));
    }
    if let Some((base, more)) = IRREGULAR.iter().find(|(b, _)| stem(b) == s) {
        out.push(base.to_string());
        out.extend(more.iter().map(|f| f.to_string()));
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Words that say nothing about what is searched for, however rare they are here.
fn is_stopword(t: &str) -> bool {
    matches!(
        t,
        "the" | "a" | "an" | "is" | "are" | "was" | "were" | "be" | "been" | "being" | "am" | "to" | "of" | "in" | "on" | "at" | "for" | "as" | "and" | "or" | "but" | "if" | "so" | "than" | "then" | "with" | "without"
            | "how" | "why" | "what" | "when" | "where" | "which" | "who" | "whose" | "did" | "do" | "does" | "done" | "doing" | "have" | "has" | "had" | "can" | "could" | "should" | "would" | "will" | "shall" | "may"
            | "might" | "must" | "i" | "me" | "my" | "we" | "us" | "our" | "you" | "your" | "they" | "them" | "their" | "he" | "she" | "it" | "its" | "this" | "that" | "these" | "those" | "there" | "here" | "from" | "by"
            | "about" | "into" | "again" | "also" | "just" | "some" | "any" | "all" | "please" | "let" | "get" | "got" | "make" | "made" | "last" | "time"
            // What is left of `couldn't` and the like.
            | "aren" | "cannot" | "couldn" | "didn" | "doesn" | "don" | "hadn" | "hasn" | "haven" | "isn" | "ll" | "re" | "shouldn" | "ve" | "wasn" | "weren" | "won" | "wouldn"
    )
}

/// Characters most Chinese questions are made of, whatever they are about.
fn is_stop_char(c: char) -> bool {
    "的了是在我们你他她它这那哪个么什怎为吗呢吧啊把被就都也还和与或而但如何时候要会能可以有没不很上下里中到从对让给用做说看想问请个次些之前后来去过着得地".contains(c)
}

/// How a word of the query may turn up in a text.
#[derive(Debug)]
struct Term {
    /// As typed.
    show: String,
    text: String,
    /// The parts of an identifier.
    parts: Vec<String>,
    cjk: bool,
    /// Two CJK terms next to each other in the query.
    follows: bool,
    /// An identifier, error code or version: means one thing only.
    ident: bool,
    weight: f32,
    /// The term before it in the query, small words aside.
    after: Option<usize>,
}

fn parse_query(typed: &str) -> Vec<Term> {
    let mut out: Vec<Term> = vec![];
    let raw = &*fold(typed);
    let mut rest = raw;
    while let Some(c) = rest.chars().next() {
        let same = |x: char| if is_cjk(c) { is_cjk(x) } else { is_code_char(x) && !is_cjk(x) };
        if !same(c) {
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let start = raw.len() - rest.len();
        let run = &rest[..rest.find(|x| !same(x)).unwrap_or(rest.len())];
        rest = &rest[run.len()..];
        if is_cjk(c) {
            let mut follows = false;
            let many = run.chars().count() > 2;
            let mut show = typed[start..].chars();
            each_token(run, |t, _| {
                let stops = t.chars().filter(|c| is_stop_char(*c)).count();
                // Overlapping pairs say most things twice.
                let weight = [if many { 0.6 } else { 1.0 }, 0.12, 0.02][stops.min(2)];
                let as_typed = show.clone().take(t.chars().count()).collect();
                show.next();
                out.push(Term { show: as_typed, text: t.into(), parts: vec![], cjk: true, follows, ident: false, weight, after: None });
                follows = true;
            });
            continue;
        }
        let signed = signed_name(raw, start, start + run.len());
        let run = run.trim_matches(['.', ':', '-', '_']);
        // `docker-compose` is two words, `v0.1.6` is one.
        let pieces: Vec<&str> = run.split(['.', ':', '-']).filter(|p| !p.is_empty()).collect();
        let mut words = if pieces.iter().all(|p| p.chars().count() >= 2 && p.chars().any(char::is_alphabetic)) { pieces } else { vec![run] };
        // A file name or a path: as precise in a log as anywhere, unlike its words.
        let file = words.len() > 1 && run.contains(['.', ':']);
        let bare = |w: &str| w.trim_matches(['.', '+', '#']).to_string();
        if let Some(name) = signed {
            match words.iter().rposition(|w| *w == bare(name)) {
                Some(i) => words[i] = name,
                None => words.push(name),
            }
        }
        for w in words {
            let text = w.to_lowercase();
            let without = bare(&text);
            if text.is_empty() || (text.len() < 2 && !text.bytes().all(|b| b.is_ascii_digit())) {
                continue;
            }
            let mut parts: Vec<String> = vec![];
            if without != text && without.len() >= 2 {
                parts.push(without.clone());
            }
            each_token(w, |t, whole| {
                if !whole && !parts.iter().any(|p| p == t) {
                    parts.push(t.into());
                }
            });
            let upper = w.chars().filter(char::is_ascii_uppercase).count();
            let ident = without != text || w.contains(['_', '.', ':', '-']) || (w.chars().any(|c| c.is_ascii_digit()) && w.chars().any(char::is_alphabetic)) || (w.len() >= 3 && w.chars().skip(1).any(|c| c.is_ascii_uppercase()) && upper < 12);
            let weight = if is_stopword(&text) { 0.0 } else if ident { 1.5 } else { 1.0 };
            // `log in` is mostly written `login` where it is a thing, `backed up` `backup`.
            let joined = matches!(text.as_str(), "in" | "out" | "up" | "down" | "back" | "off" | "over").then(|| out.last()).flatten().filter(|p| !p.cjk && !p.ident && p.weight > 0.0 && !is_stopword(&p.text));
            let joined = joined.map(|p| format!("{}{text}", stem(&p.text)));
            out.push(Term { show: w.into(), text, parts, cjk: false, follows: false, ident: ident || file, weight, after: None });
            if let Some(text) = joined {
                out.push(Term { show: text.clone(), text, parts: vec![], cjk: false, follows: false, ident: false, weight: 1.0, after: None });
            }
        }
    }
    let mut seen = HashSet::new();
    out.retain(|t| seen.insert(t.text.clone()));
    if out.iter().all(|t| t.weight < 0.1) {
        // Nothing but small words (`how to`, 为什么): then they are what is searched for.
        out.iter_mut().for_each(|t| t.weight = 1.0);
    }
    out.truncate(48);
    let mut before = None;
    for (i, t) in out.iter_mut().enumerate().filter(|(_, t)| t.weight > 0.0) {
        t.after = before;
        before = Some(i);
    }
    out
}

/// The full-text query for candidates; `Found` then looks closer.
fn fts_expr(terms: &[Term]) -> String {
    let mut any: Vec<String> = vec![];
    let mut add = |t: &str| {
        let s = stem(t);
        // The other forms of a word mostly start the same.
        let start = (s.len() >= 4 && s.bytes().all(|b| b.is_ascii_lowercase())).then(|| format!("\"{s}\"*"));
        let rest = forms(t).into_iter().filter(|f| start.is_none() || !f.starts_with(s.as_ref())).map(|f| format!("\"{}\"", f.replace('"', "\"\"")));
        for q in start.iter().cloned().chain(rest) {
            if !any.contains(&q) {
                any.push(q);
            }
        }
    };
    for t in terms.iter().filter(|t| t.weight > 0.1) {
        add(&t.text);
        // `.rs` is mostly the end of a file's name.
        t.parts.iter().filter(|p| p.len() >= 3 || t.text.starts_with('.')).for_each(|p| add(p));
    }
    any.join(" OR ")
}

// ------------------------------------------------------------------ Encrypted Sync Pack

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallPackChunk {
    #[serde(flatten)]
    pub chunk: ChunkRecord,
    /// Empty when this session has no vectors.
    #[serde(default)]
    pub scale: f32,
    #[serde(default)]
    pub vec: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallPack {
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
    pub chunks: Vec<RecallPackChunk>,
}

// ------------------------------------------------------------------ SQLite Storage & Indexing

/// What a passage is embedded with: the title and what was said, tool output
/// last because the model only reads the first few hundred tokens.
fn passage(title: &str, body: &str, segs: &[Seg]) -> String {
    let segs = segments(body, segs);
    let said = segs.iter().filter(|s| s.0 .0 != Role::Tool).chain(segs.iter().filter(|s| s.0 .0 == Role::Tool));
    let mut out = title.to_string();
    for (_, t) in said {
        out.push('\n');
        out.push_str(t);
    }
    out.trim().to_string()
}

/// Take a passage out of the index. `title`: the one it was stored with.
fn delete_chunk(index: &Index, title: &str, id: i64, ch: &ChunkRecord) -> Result<()> {
    index.conn.prepare_cached("DELETE FROM memory_chunks WHERE id=?")?.execute([id])?;
    index.conn.prepare_cached("DELETE FROM memory_vectors WHERE chunk_id=?")?.execute([id])?;
    // It doesn't keep what it was given (see `index::SCHEMA`).
    index.conn.prepare_cached("INSERT INTO memory_fts(memory_fts, rowid, title, tokens) VALUES('delete',?1,?2,?3)")?.execute(params![id, title_tokens(title), ch.tokens()])?;
    Ok(())
}

fn title_tokens(title: &str) -> String {
    tokenize_for_fts(title).join(" ")
}

/// The passages stored of a session, by their number, and the title they have.
fn stored_chunks(index: &Index, key: &str) -> Result<(String, HashMap<u32, (i64, ChunkRecord)>)> {
    let title = index.conn.prepare_cached("SELECT title FROM memory_sources WHERE key=?")?.query_row([key], |r| r.get(0)).optional()?.unwrap_or_default();
    let mut st = index.conn.prepare_cached(&format!("SELECT {CHUNK_COLS}, id FROM memory_chunks WHERE key=?"))?;
    let rows = st.query_map([key], |r| row_to_chunk(r).and_then(|c| Ok((c.chunk_idx, (r.get(CHUNK_COLS_N)?, c)))))?;
    Ok((title, rows.collect::<Result<_, _>>()?))
}

/// Store a session's text for search, in place of what was there. Passages that
/// are the same stay as they are, with their vectors: mostly all but the last
/// one of a conversation that goes on. Returns how many were written.
fn store_chunks(index: &Index, row: &SessionRow, chunks: &[ChunkRecord], unreadable: bool) -> Result<usize> {
    let clean = crate::redact::sanitize_indexed;
    let title = clean(&row.meta.title);
    let tokens_of_title = title_tokens(&title);
    index.atomically(|| {
        let (old_title, mut old) = stored_chunks(index, &row.key)?;
        let mut written = 0;
        for ch in chunks {
            // It's found and embedded by the title, too.
            let mut was = old.remove(&ch.chunk_idx);
            let same = |was: &Option<(i64, ChunkRecord)>, body: &str| old_title == title && was.as_ref().is_some_and(|w| w.1.body == body && w.1.segs == ch.segs);
            let mut body = Cow::Borrowed(ch.body.as_str());
            if !same(&was, &body) {
                // Whoever made it: a pack may come from another computer.
                body = Cow::Owned(clean(&ch.body));
            }
            if same(&was, &body) {
                let (id, w) = was.take().unwrap();
                let place = |c: &ChunkRecord| (c.ts, c.turn_start, c.turn_end, c.msg_start, c.msg_end);
                if place(&w) != place(ch) {
                    index
                        .conn
                        .prepare_cached("UPDATE memory_chunks SET ts=?2, turn_start=?3, turn_end=?4, msg_start=?5, msg_end=?6 WHERE id=?1")?
                        .execute(params![id, ch.ts, ch.turn_start, ch.turn_end, ch.msg_start, ch.msg_end])?;
                }
                continue;
            }
            if let Some((id, w)) = was {
                delete_chunk(index, &old_title, id, &w)?;
            }
            let ch = ChunkRecord { body: body.into_owned(), ..ch.clone() };
            index
                .conn
                .prepare_cached("INSERT INTO memory_chunks(key, chunk_idx, ts, turn_start, turn_end, msg_start, msg_end, body, segs) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)")?
                .execute(params![row.key, ch.chunk_idx, ch.ts, ch.turn_start, ch.turn_end, ch.msg_start, ch.msg_end, ch.body, serde_json::to_string(&ch.segs)?])?;
            index
                .conn
                .prepare_cached("INSERT INTO memory_fts(rowid, title, tokens) VALUES(?1,?2,?3)")?
                .execute(params![index.conn.last_insert_rowid(), tokens_of_title, ch.tokens()])?;
            written += 1;
        }
        for (id, w) in old.into_values() {
            delete_chunk(index, &old_title, id, &w)?;
        }
        index
            .conn
            .prepare_cached(
                "INSERT INTO memory_sources(key, title, fingerprint, snapshot, chunk_count, updated, unreadable) VALUES(?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(key) DO UPDATE SET title=?2, fingerprint=?3, snapshot=?4, chunk_count=?5, updated=?6, unreadable=?7, model_id=CASE WHEN ?8 THEN '' ELSE model_id END",
            )?
            .execute(params![row.key, title, row.fingerprint, row.snapshot, chunks.len() as i64, now_ms(), unreadable, written > 0])?;
        Ok(written)
    })
}

/// Add vectors to passages of a session (id, scale, vector). The session has
/// them once none is missing, unless its text has changed since it was read.
/// Says how many were stored (a passage may be gone by now), and whether the
/// session has all of its vectors.
fn store_vectors(index: &Index, key: &str, fingerprint: &str, model_id: &str, dims: usize, vectors: &[(i64, f32, Vec<u8>)]) -> Result<(usize, bool)> {
    index.atomically(|| {
        let mut stored = 0;
        for (id, scale, vec) in vectors {
            stored += index
                .conn
                .prepare_cached("INSERT OR REPLACE INTO memory_vectors(chunk_id, model_id, dims, scale, vec) SELECT id,?3,?4,?5,?6 FROM memory_chunks WHERE id=?1 AND key=?2")?
                .execute(params![id, key, model_id, dims as i64, *scale as f64, vec])?;
        }
        let n = index
            .conn
            .prepare_cached(&format!("UPDATE memory_sources SET model_id=?2 WHERE key=?1 AND fingerprint=?3 AND NOT EXISTS({NO_VECTOR})"))?
            .execute(params![key, model_id, fingerprint])?;
        Ok((stored, n == 1))
    })
}

/// The passages of session ?1 without a vector of model ?2.
const NO_VECTOR: &str = "SELECT c.id FROM memory_chunks c LEFT JOIN memory_vectors v ON v.chunk_id=c.id AND v.model_id=?2 WHERE c.key=?1 AND v.chunk_id IS NULL";

/// Part of a transaction: see `Index::atomically`.
pub fn delete_session_passages(index: &Index, key: &str) -> Result<()> {
    let (title, chunks) = stored_chunks(index, key)?;
    for (id, ch) in chunks.into_values() {
        delete_chunk(index, &title, id, &ch)?;
    }
    index.conn.prepare_cached("DELETE FROM memory_sources WHERE key=?")?.execute([key])?;
    Ok(())
}

/// Is what was read of session `s` (its `memory_sources` row `m`) still current?
const CURRENT: &str = "(m.key IS NOT NULL AND CASE WHEN s.fingerprint<>'' THEN m.fingerprint=s.fingerprint ELSE m.snapshot=s.snapshot END)";
/// A session that couldn't be read may be readable later: its backup location
/// is back, or another computer sent its text.
const RETRY_UNREADABLE_MS: i64 = 6 * 3_600_000;

/// How much of the library search covers. A session is searchable once its text
/// has been read, and counts as such also when there was nothing in it to read
/// or it couldn't be read, so `complete` is always reached.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Coverage {
    /// Every session hibernut lists: here, hibernating, moved out, only in the
    /// backup, or on another computer.
    pub discovered_sessions: u64,
    pub fts_indexed_sessions: u64,
    /// New or changed since they were read. Always discovered − indexed.
    pub pending_sessions: u64,
    /// Those with vectors of the model in use, for search by meaning.
    pub embedded_sessions: u64,
    /// Of the indexed ones, those that couldn't be read (retried now and then).
    pub unreadable_sessions: u64,
    /// Nothing pending.
    pub complete: bool,
}

/// The only place coverage is worked out, so every screen says the same.
/// `model`: whose vectors count ("" for none).
pub fn coverage(index: &Index, model: &str) -> Result<Coverage> {
    let sql = format!(
        "SELECT COUNT(*), COALESCE(SUM({CURRENT}),0), COALESCE(SUM({CURRENT} AND ?1<>'' AND m.model_id=?1),0), COALESCE(SUM({CURRENT} AND m.unreadable),0)
         FROM sessions s LEFT JOIN memory_sources m ON m.key=s.key"
    );
    let c: (i64, i64, i64, i64) = index.conn.prepare_cached(&sql)?.query_row([model], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    Ok(Coverage {
        discovered_sessions: c.0 as u64,
        fts_indexed_sessions: c.1 as u64,
        pending_sessions: (c.0 - c.1) as u64,
        embedded_sessions: c.2 as u64,
        unreadable_sessions: c.3 as u64,
        complete: c.0 == c.1,
    })
}

/// The model whose vectors are in use, "" without one.
pub(crate) fn model_in_use(paths: &Paths) -> String {
    let spec = active_model_spec_for(paths);
    let ready = is_test_embedder_enabled_for(paths) || is_model_downloaded(&model_dir_for(paths, &spec.id));
    if ready { spec.id } else { String::new() }
}

pub fn engine_coverage(engine: &Engine) -> Result<Coverage> {
    coverage(&engine.index, &model_in_use(&engine.paths))
}

/// Sessions whose text must be read (`true`) or that only lack vectors of
/// `model`, the most recent first.
fn todo(index: &Index, model: &str) -> Result<Vec<(String, bool)>> {
    let sql = format!(
        "SELECT s.key, NOT {CURRENT} OR (m.unreadable AND m.updated<?2) AS text FROM sessions s LEFT JOIN memory_sources m ON m.key=s.key
         WHERE text OR (?1<>'' AND m.model_id<>?1) ORDER BY text DESC, s.mtime DESC"
    );
    let mut st = index.conn.prepare_cached(&sql)?;
    let rows = st.query_map(params![model, now_ms() - RETRY_UNREADABLE_MS], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Read a session (from disk or its backup) and make it searchable by text.
/// Returns how many passages are new.
fn index_text(engine: &Engine, row: &SessionRow) -> Result<usize> {
    let messages = match engine.read_transcript(&row.key, None) {
        Ok((_, m)) => m,
        // There is nothing to find in it as it is.
        Err(e) if matches!(crate::archive::code_of(&e), crate::archive::OLD_FORMAT | crate::archive::NO_MESSAGES) => vec![],
        Err(e) => {
            // Keep what an earlier version of it said, and don't try again at once.
            let n = engine.index.conn.execute(
                "UPDATE memory_sources SET fingerprint=?2, snapshot=?3, updated=?4, unreadable=1 WHERE key=?1",
                params![row.key, row.fingerprint, row.snapshot, now_ms()],
            )?;
            if n == 0 {
                store_chunks(&engine.index, row, &[], true)?;
            }
            return Err(e);
        }
    };
    let chunks = chunk_transcript(&messages, if row.mtime > 0 { row.mtime } else { row.meta.started });
    let written = store_chunks(&engine.index, row, &chunks, false)?;
    if row.state != State::Local {
        // `scan` doesn't read these. After the index was lost there is only
        // the first and last message, from the list of backups.
        engine.index.set_text(&row.key, &row.meta.title, &crate::transcript::search_text(&messages))?;
    }
    Ok(written)
}

/// Give the passages of an indexed session the vectors they lack, from the text
/// already in the index. They are stored a slice at a time, so one that was
/// stopped goes on where it was: `go_on` is asked before each slice, and `done`
/// told how many passages it had. Says how many vectors were stored, and
/// whether none is missing now.
fn embed_session(engine: &Engine, key: &str, embedder: &ActiveEmbedder, go_on: &dyn Fn() -> bool, mut done: impl FnMut(usize)) -> Result<(usize, bool)> {
    let ix = &engine.index;
    let Some((fp, title)) = ix.conn.prepare_cached("SELECT fingerprint, title FROM memory_sources WHERE key=?")?.query_row([key], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).optional()? else { return Ok((0, false)) };
    let passages: Vec<(i64, String)> = ix
        .conn
        .prepare_cached(&format!("SELECT id, body, segs FROM memory_chunks WHERE id IN ({NO_VECTOR}) ORDER BY chunk_idx"))?
        .query_map([key, embedder.model_id()], |r| {
            let segs: Vec<Seg> = serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default();
            Ok((r.get(0)?, passage(&title, &r.get::<_, String>(1)?, &segs)))
        })?
        .collect::<Result<_, _>>()?;
    let (ids, texts): (Vec<i64>, Vec<String>) = passages.into_iter().unzip();
    if ids.is_empty() {
        return store_vectors(ix, key, &fp, embedder.model_id(), embedder.dims(), &[]);
    }
    let (mut stored, mut complete) = (0, false);
    for (ids, texts) in ids.chunks(EMBED_SLICE).zip(texts.chunks(EMBED_SLICE)) {
        if !go_on() {
            break;
        }
        let vectors: Vec<(i64, f32, Vec<u8>)> = ids
            .iter()
            .zip(embedder.embed_passages(texts)?)
            .map(|(id, v)| {
                let (scale, bytes) = quantize_int8(&v);
                (*id, scale, bytes)
            })
            .collect();
        let (n, all) = store_vectors(ix, key, &fp, embedder.model_id(), embedder.dims(), &vectors)?;
        stored += n;
        complete = all;
        done(ids.len());
        if n == 0 {
            // It was read again meanwhile, and these passages are no more. The
            // next round takes the new ones.
            break;
        }
    }
    Ok((stored, complete))
}

/// Give a session backed up here the encrypted pack that lets another computer
/// search it without reading it again. Made from the index, so with vectors if
/// it has any; without, only if there is no model that would add them soon.
fn ensure_pack(engine: &Engine, key: &str, embedder: bool) -> Result<bool> {
    let Some(row) = engine.index.session(key)? else { return Ok(false) };
    if row.device != engine.cfg.device_id || row.snapshot.is_empty() {
        return Ok(false);
    }
    let sql = format!("SELECT m.model_id FROM sessions s JOIN memory_sources m ON m.key=s.key WHERE s.key=? AND NOT m.unreadable AND {CURRENT}");
    let Some(model_id) = engine.index.conn.prepare_cached(&sql)?.query_row([key], |r| r.get::<_, String>(0)).optional()? else { return Ok(false) };
    if model_id.is_empty() && embedder {
        return Ok(false);
    }
    let pack_id = format!("{}-{}", row.snapshot, model_pack_tag(&model_id));
    if engine.store.local.exists(&format!("memory/{}/{pack_id}", engine.cfg.device_id)).unwrap_or(false) {
        return Ok(false);
    }
    let mut dims = 0;
    let chunks: Vec<RecallPackChunk> = engine
        .index
        .conn
        .prepare_cached(
            "SELECT c.chunk_idx, c.turn_start, c.turn_end, c.msg_start, c.msg_end, c.ts, c.body, c.segs, v.scale, v.vec, v.dims
             FROM memory_chunks c LEFT JOIN memory_vectors v ON v.chunk_id=c.id AND v.model_id=?2 WHERE c.key=?1 ORDER BY c.chunk_idx",
        )?
        .query_map([key, &model_id], |r| {
            dims = r.get::<_, Option<i64>>(10)?.unwrap_or(dims as i64) as usize;
            Ok(RecallPackChunk {
                chunk: ChunkRecord {
                    chunk_idx: r.get(0)?,
                    turn_start: r.get(1)?,
                    turn_end: r.get(2)?,
                    msg_start: r.get(3)?,
                    msg_end: r.get(4)?,
                    ts: r.get(5)?,
                    body: crate::redact::sanitize_indexed(&r.get::<_, String>(6)?),
                    segs: serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or_default(),
                },
                scale: r.get::<_, Option<f64>>(8)?.unwrap_or(0.0) as f32,
                vec: r.get::<_, Option<Vec<u8>>>(9)?.unwrap_or_default(),
            })
        })?
        .collect::<Result<_, _>>()?;
    let pack = RecallPack {
        format: RECALL_PACK_FORMAT,
        key: row.key,
        root: row.root,
        agent: row.agent.slug().to_string(),
        session_id: row.session_id,
        device: row.device,
        snapshot: row.snapshot.clone(),
        fingerprint: row.fingerprint,
        title: crate::redact::sanitize_indexed(&row.meta.title),
        project: crate::redact::sanitize_indexed(&row.meta.project),
        model_id,
        dims,
        created: now_ms(),
        chunks,
    };
    // The one without vectors, or of another model.
    let _ = engine.store.delete_other_recall_packs(&engine.cfg.device_id, &row.snapshot, &pack_id);
    engine.store.write_recall_pack(&engine.cfg.device_id, &pack_id, &serde_json::to_vec(&pack)?)?;
    Ok(true)
}

/// Import an `age`-encrypted recall pack fetched during `Engine::sync` or `reindex`.
pub fn import_encrypted_pack(engine: &Engine, object_key: &str, sealed: &[u8]) -> Result<bool> {
    #[derive(Deserialize)]
    struct Head {
        #[serde(default)]
        format: u32,
    }
    // Named like the tables (see SCHEMA in index.rs): under a new key every pack
    // would be fetched and imported again. Not about the AI tools' memory files.
    let done = || engine.index.kv_set(&format!("mem-imported:{object_key}"), "1");
    let plain = engine.store.open_recall_pack(sealed)?;
    if serde_json::from_slice::<Head>(&plain).map(|h| h.format).unwrap_or(0) != RECALL_PACK_FORMAT {
        // Another version's: nothing here can read it, now or on the next sync.
        done()?;
        return Ok(false);
    }
    let pack: RecallPack = serde_json::from_slice(&plain)?;
    if engine.index.is_deleted(&pack.snapshot)? {
        return Ok(false);
    }
    let Some(mut row) = engine.index.session(&pack.key)? else {
        return Ok(false);
    };
    // An older version's text would pass for the current one's.
    // One that is here may have gone on since the backup.
    let same_files = !row.fingerprint.is_empty() && pack.fingerprint == row.fingerprint;
    let current = same_files || (row.state != State::Local || row.fingerprint.is_empty()) && (row.snapshot.is_empty() || pack.snapshot == row.snapshot);
    if !current {
        if engine.index.has_snapshot(&pack.snapshot)? {
            done()?;
        }
        return Ok(false);
    }
    let known = engine
        .index
        .conn
        .prepare_cached("SELECT fingerprint, snapshot, model_id FROM memory_sources WHERE key=? AND NOT unreadable")?
        .query_row([&pack.key], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
        .optional()?;
    if let Some((fp, snap, model)) = known {
        let same = (!row.snapshot.is_empty() && snap == row.snapshot) || (!row.fingerprint.is_empty() && fp == row.fingerprint);
        if same && (!model.is_empty() || pack.model_id.is_empty()) {
            done()?;
            return Ok(false);
        }
    }
    if row.meta.title.is_empty() {
        row.meta.title = pack.title;
    }
    if row.meta.project.is_empty() {
        row.meta.project = pack.project;
    }
    let (chunks, vecs): (Vec<ChunkRecord>, Vec<(f32, Vec<u8>)>) = pack.chunks.into_iter().map(|c| (c.chunk, (c.scale, c.vec))).unzip();
    store_chunks(&engine.index, &row, &chunks, false)?;
    if row.state != State::Local {
        // As in `index_text`: it won't be read here again.
        let said: Vec<Turn> = chunks.iter().flat_map(|c| segments(&c.body, &c.segs)).map(|(s, t)| Turn { role: s.0, text: t.to_string(), ts: String::new(), echo: false }).collect();
        engine.index.set_text(&row.key, &row.meta.title, &crate::transcript::search_text(&said))?;
    }
    if !pack.model_id.is_empty() && vecs.iter().all(|v| v.1.len() == pack.dims) {
        let ids: Vec<i64> = engine.index.conn.prepare_cached("SELECT id FROM memory_chunks WHERE key=? ORDER BY chunk_idx")?.query_map([&row.key], |r| r.get(0))?.collect::<Result<_, _>>()?;
        let vecs: Vec<_> = ids.into_iter().zip(vecs).map(|(id, (scale, vec))| (id, scale, vec)).collect();
        store_vectors(&engine.index, &row.key, &row.fingerprint, &pack.model_id, pack.dims, &vecs)?;
    }
    done()?;
    Ok(true)
}

// ------------------------------------------------------------------ Status, Backfill & Recall

pub fn status(engine: &Engine) -> Result<SemanticStatus> {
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
    let coverage = coverage(&engine.index, if model_ready { &spec.id } else { "" })?;
    let count = |sql: &str, p: &[&dyn rusqlite::ToSql]| engine.index.conn.query_row(sql, p, |r| r.get::<_, i64>(0)).map(|n| n.max(0) as u64);
    let total_chunks = count("SELECT COALESCE(SUM(chunk_count), 0) FROM memory_sources", &[])?;
    let embedded_chunks = if model_ready { count("SELECT COUNT(*) FROM memory_vectors WHERE model_id=?", &[&spec.id])? } else { 0 };
    let synced_packs = engine.store.local.list("memory").map(|v| v.len() as u64).unwrap_or(0);

    Ok(SemanticStatus {
        model_id: spec.id,
        model_name: spec.name,
        dims: spec.dims,
        model_bytes,
        model_dir: dir.display().to_string(),
        model_downloaded,
        model_ready,
        test_embedder,
        mode: if coverage.embedded_sessions > 0 { RecallMode::Hybrid } else { RecallMode::Bm25 },
        indexed_sessions: coverage.fts_indexed_sessions,
        embedded_sessions: coverage.embedded_sessions,
        total_sessions: coverage.discovered_sessions,
        pending_sessions: coverage.pending_sessions,
        unembedded_sessions: if model_ready { coverage.discovered_sessions - coverage.embedded_sessions } else { 0 },
        coverage,
        total_chunks,
        embedded_chunks,
        index_bytes: engine.index.disk_bytes(),
        synced_packs,
        paused: paused(engine)?,
    })
}

/// Drop what is kept of sessions that no longer exist.
fn drop_orphans(engine: &Engine) -> Result<usize> {
    let orphans: Vec<String> = engine
        .index
        .conn
        .prepare("SELECT m.key FROM memory_sources m WHERE NOT EXISTS(SELECT 1 FROM sessions s WHERE s.key=m.key)")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for k in &orphans {
        engine.index.atomically(|| delete_session_passages(&engine.index, k))?;
    }
    Ok(orphans.len())
}

/// Whether indexing in the background is paused, by itself or with everything else.
pub fn paused(engine: &Engine) -> Result<bool> {
    Ok(engine.cfg.paused || engine.index.kv_get(PAUSED)?.as_deref() == Some("1"))
}

/// How long a search started from the command line or by an AI may first spend
/// on sessions that aren't searchable yet. Beyond that the answer says so.
pub const CATCH_UP: std::time::Duration = std::time::Duration::from_secs(5);

/// Make new and changed sessions searchable by text, the most recent first and
/// for `budget` at most: a few ms each, so a normal library is done within
/// seconds. `go_on` is asked before each. Vectors are left to `backfill`.
/// Says how many are done; `coverage` how many are left.
pub fn catch_up(engine: &Engine, budget: std::time::Duration, mut go_on: impl FnMut() -> bool) -> Result<usize> {
    let t0 = std::time::Instant::now();
    let mut done = 0;
    for (key, _) in todo(&engine.index, "")? {
        if t0.elapsed() > budget || !go_on() {
            break;
        }
        let Some(row) = engine.index.session(&key)? else { continue };
        // One that can't be read is noted as such.
        let _ = index_text(engine, &row);
        done += 1;
    }
    if done > 0 {
        engine.index.tidy()?;
    }
    Ok(done)
}

/// Bring up to `max_sessions` sessions up to date: first the text of all of
/// them, then their vectors if there is a model.
pub fn backfill(engine: &mut Engine, max_sessions: Option<usize>, progress: Progress) -> Result<BackfillReport> {
    run(engine, &Extent { max_sessions, ..ALL }, progress)
}

/// The text of every session, which takes seconds. Vectors can take hours, so
/// they are left to `embed`; `remaining_sessions` are those that lack them.
pub fn read_texts(engine: &mut Engine, progress: Progress) -> Result<BackfillReport> {
    run(engine, &Extent { vectors: false, ..ALL }, progress)
}

/// Like `backfill`, for as long as `go_on` says: it is asked every few seconds.
pub fn embed(engine: &mut Engine, go_on: &dyn Fn() -> bool) -> Result<BackfillReport> {
    run(engine, &Extent { pause: Pause::Any, go_on, ..ALL }, &crate::engine::no_progress)
}

/// Which pause stops `run`.
#[derive(Clone, Copy, PartialEq)]
enum Pause {
    Any,
    /// Who starts it while only indexing is paused wants it done now. Pausing
    /// it afterwards stops it.
    Later,
    Never,
}

/// How far `run` goes.
struct Extent<'a> {
    max_sessions: Option<usize>,
    vectors: bool,
    pause: Pause,
    go_on: &'a dyn Fn() -> bool,
}

const ALL: Extent<'static> = Extent { max_sessions: None, vectors: true, pause: Pause::Later, go_on: &|| true };

/// How many passages of each session have no vector of `model`.
fn without_vectors(index: &Index, model: &str) -> Result<HashMap<String, usize>> {
    let mut st = index
        .conn
        .prepare_cached("SELECT c.key, COUNT(*) FROM memory_chunks c WHERE NOT EXISTS(SELECT 1 FROM memory_vectors v WHERE v.chunk_id=c.id AND v.model_id=?1) GROUP BY c.key")?;
    let rows = st.query_map([model], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as usize)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn run(engine: &mut Engine, extent: &Extent, progress: Progress) -> Result<BackfillReport> {
    let Extent { max_sessions, vectors, pause, go_on } = *extent;
    let _ = engine.reload();
    // Before the model is loaded, which takes a while.
    let index_paused = |engine: &Engine| engine.index.kv_get(PAUSED).is_ok_and(|v| v.as_deref() == Some("1"));
    let was_paused = pause == Pause::Later && index_paused(engine);
    let paused = |engine: &Engine| {
        pause != Pause::Never && (crate::config::Config::load_or_init(&engine.paths).is_ok_and(|c| c.paused) || !was_paused && index_paused(engine))
    };
    if pause != Pause::Never && engine.cfg.paused {
        return Ok(BackfillReport { paused: true, mode: status(engine)?.mode, ..Default::default() });
    }
    let removed_sessions = drop_orphans(engine)?;
    let embedder = ActiveEmbedder::try_load(&engine.paths);
    let model = embedder.as_ref().map(|e| e.model_id()).unwrap_or("");
    let mut todo = todo(&engine.index, if vectors { model } else { "" })?;
    let total: i64 = engine.index.conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?;
    let cap = max_sessions.unwrap_or(todo.len()).min(todo.len());
    let mut rep = BackfillReport {
        removed_sessions,
        skipped_unchanged: (total as usize).saturating_sub(todo.len()),
        remaining_sessions: todo.len() - cap,
        mode: if embedder.is_some() { RecallMode::Hybrid } else { RecallMode::Bm25 },
        ..Default::default()
    };
    todo.truncate(cap);
    let texts: Vec<&String> = todo.iter().filter(|t| t.1).map(|t| &t.0).collect();
    let mut failed: HashSet<&String> = HashSet::new();
    let only_text = embedder.is_none() || !vectors;
    if !texts.is_empty() || only_text {
        progress("index", 0, texts.len(), "");
    }
    for (i, key) in texts.iter().enumerate() {
        if i % 4 == 3 && (paused(engine) || !go_on()) {
            rep.paused = paused(engine);
            rep.remaining_sessions += cap - i;
            return Ok(rep);
        }
        let Some(row) = engine.index.session(key)? else { continue };
        match index_text(engine, &row) {
            Ok(n) => {
                rep.chunks_written += n;
                rep.indexed_sessions += only_text as usize;
                rep.packs_written += ensure_pack(engine, key, embedder.is_some()).unwrap_or(false) as usize;
            }
            Err(e) => {
                // One that is only elsewhere can't be read here until its recall
                // pack is synced: note it without failing the rest.
                failed.insert(key);
                rep.failed.push((key.to_string(), format!("{e:#}")));
            }
        }
        progress("index", i + 1, texts.len(), key);
    }
    let Some(embedder) = &embedder else { return Ok(rep) };
    if !vectors {
        let c = coverage(&engine.index, embedder.model_id())?;
        rep.remaining_sessions = (c.discovered_sessions - c.embedded_sessions) as usize;
        return Ok(rep);
    }

    // This takes a while and all the cores it gets: let everything else go first.
    crate::util::patient_thread();
    // Counted in passages: one session may have thousands, and most have a few.
    let lacking = without_vectors(&engine.index, embedder.model_id())?;
    let lacks = |key: &String| lacking.get(key).copied().unwrap_or(0);
    let total: usize = todo.iter().map(|t| lacks(&t.0)).sum();
    let mut before = 0;
    let shown = std::cell::Cell::new(0);
    progress("embed", 0, total, "");
    for (i, (key, _)) in todo.iter().enumerate() {
        let stopped = std::cell::Cell::new(false);
        let may = || {
            stopped.set(paused(engine) || !go_on());
            !stopped.get()
        };
        let mut done = before;
        let res = embed_session(engine, key, embedder, &may, |n| {
            done += n;
            shown.set(done.min(total));
            progress("embed", shown.get(), total, key);
        });
        match res {
            Ok((n, complete)) => {
                rep.chunks_embedded += n;
                if stopped.get() {
                    rep.paused = paused(engine);
                    rep.remaining_sessions += cap - i;
                    return Ok(rep);
                }
                rep.indexed_sessions += (complete && !failed.contains(key)) as usize;
                rep.packs_written += ensure_pack(engine, key, true).unwrap_or(false) as usize;
            }
            Err(e) => rep.failed.push((key.clone(), format!("{e:#}"))),
        }
        before += lacks(key);
    }
    if shown.get() < total {
        // Some failed, or changed meanwhile.
        progress("embed", total, total, "");
    }
    Ok(rep)
}

/// Read everything anew. Without `vectors`, those are left to `embed`.
pub fn rebuild(engine: &mut Engine, vectors: bool, progress: Progress) -> Result<BackfillReport> {
    engine.index.conn.execute_batch(
        "BEGIN IMMEDIATE;
         DELETE FROM memory_vectors;
         INSERT INTO memory_fts(memory_fts) VALUES('delete-all');
         DELETE FROM memory_chunks;
         DELETE FROM memory_sources;
         DELETE FROM kv WHERE substr(k, 1, 13)='mem-imported:';
         COMMIT;",
    )?;
    // Re-import any synced remote recall packs first so remote moved-out sessions stay searchable.
    if let Ok(keys) = engine.store.local.list("memory") {
        for k in keys {
            if let Ok(sealed) = engine.store.local.get(&k) {
                let _ = import_encrypted_pack(engine, &k, &sealed);
            }
        }
    }
    let mut rep = run(engine, &Extent { vectors, pause: Pause::Never, ..ALL }, progress)?;
    engine.index.tidy()?;
    // Also what came from the packs.
    let st = status(engine)?;
    rep.indexed_sessions = (st.coverage.fts_indexed_sessions - st.coverage.unreadable_sessions) as usize;
    rep.chunks_written = st.total_chunks as usize;
    rep.chunks_embedded = st.embedded_chunks as usize;
    Ok(rep)
}

/// Index specific session keys incrementally (called by `Engine::backup` and `Engine::archive`),
/// and ensure backed-up sessions have an `age`-encrypted recall pack ready for `sync`.
pub fn index_keys_incremental(engine: &Engine, keys: &[String]) -> Result<()> {
    if keys.is_empty() {
        return Ok(());
    }
    let embedder = ActiveEmbedder::try_load(&engine.paths);
    let model = embedder.as_ref().map(|e| e.model_id()).unwrap_or("");
    let due: HashMap<String, bool> = todo(&engine.index, model)?.into_iter().collect();
    for key in keys.iter().filter(|k| due.get(*k) == Some(&true)) {
        let Some(row) = engine.index.session(key)? else { continue };
        let _ = index_text(engine, &row);
    }
    // Nobody else can back up or archive meanwhile, so only a few passages:
    // the rest get their vectors, and with them their pack, in the background.
    const EMBED_NOW: usize = 256;
    if let Some(emb) = &embedder {
        let done = std::cell::Cell::new(0);
        let room = || done.get() < EMBED_NOW;
        for key in keys.iter().filter(|k| due.contains_key(*k)) {
            if !room() {
                break;
            }
            let _ = embed_session(engine, key, emb, &room, |n| done.set(done.get() + n));
        }
    }
    for key in keys {
        let _ = ensure_pack(engine, key, embedder.is_some());
    }
    Ok(())
}

// ------------------------------------------------------------------ Hybrid Recall

/// A session recall may look at.
struct Allowed {
    row: SessionRow,
    embedded: bool,
}

/// The sessions a query is about. Worked out first, so that filters never eat
/// into the candidates.
fn allowed_sessions(engine: &Engine, q: &RecallQuery, model: &str) -> Result<HashMap<String, Allowed>> {
    let project = q.project.as_ref().map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty());
    let f = crate::index::Filter { agent: q.agent, states: q.states.clone(), project: q.project_exact.clone(), device: q.device.clone(), ..Default::default() };
    let sql = format!("SELECT s.key FROM sessions s JOIN memory_sources m ON m.key=s.key WHERE ?1<>'' AND m.model_id=?1 AND {CURRENT}");
    let embedded: HashSet<String> = engine.index.conn.prepare_cached(&sql)?.query_map([model], |r| r.get(0))?.collect::<Result<_, _>>()?;
    let rows = engine.index.list_sessions(&f)?.0;
    Ok(rows
        .into_iter()
        .filter(|r| project.as_ref().is_none_or(|p| r.meta.project.to_lowercase().contains(p)))
        .map(|row| (row.key.clone(), Allowed { embedded: embedded.contains(&row.key), row }))
        .collect())
}

struct Candidate {
    id: i64,
    key: String,
    chunk: ChunkRecord,
    /// For each term: how well this chunk shows it (0–1), by itself and with
    /// what is around it.
    own: Vec<f32>,
    with_near: Vec<f32>,
    exact: Vec<bool>,
    partial: Vec<bool>,
    /// For each term: does it follow the one before it, as in the query?
    pairs: Vec<f32>,
    /// The best single message, as a share of the whole query.
    message: f32,
    /// The message to open.
    best: Option<(Role, u32)>,
    phrase: bool,
    cos: Option<f32>,
}

const EXACT: f32 = 1.0;
const INFLECTED: f32 = 0.85;
/// `timeout` for `busy_timeout`, `WebP` for `web`: maybe something else entirely.
const SUBWORD: f32 = 0.35;

fn role_weight(role: Role, ident: bool) -> f32 {
    match role {
        // Where decisions and explanations are.
        Role::Assistant => 1.0,
        Role::User => 0.85,
        // Logs and listings hold every common word there is; a precise error
        // code in one is still what was looked for.
        Role::Tool => if ident { 0.75 } else { 0.3 },
    }
}

/// How well one text shows each term, from 0 to 1, and whether as itself.
struct Found {
    score: Vec<f32>,
    exact: Vec<bool>,
    pairs: Vec<bool>,
}

impl Found {
    fn look(terms: &[Term], needles: &Needles, text: &str) -> Found {
        let mut exact = vec![0u32; terms.len()];
        let mut inflected = vec![false; terms.len()];
        let mut sub = vec![false; terms.len()];
        let mut parts: Vec<u64> = vec![0; terms.len()];
        let mut pairs = vec![false; terms.len()];
        let mut before = None;
        each_token(text, |tok, whole| {
            let Some(hits) = needles.get(stem(tok).as_ref()) else {
                if whole && !is_stopword(tok) {
                    before = None;
                }
                return;
            };
            for &(t, part) in hits {
                if whole && part.is_none() && terms[t].weight > 0.0 {
                    pairs[t] |= before.is_some() && before == terms[t].after;
                    before = Some(t);
                }
                match part {
                    Some(p) => parts[t] |= 1 << p.min(63),
                    None if whole && terms[t].text == tok => exact[t] += 1,
                    None if whole => inflected[t] = true,
                    None => sub[t] = true,
                }
            }
        });
        let score = terms
            .iter()
            .enumerate()
            .map(|(i, t)| {
                if exact[i] > 0 {
                    // Said more than once: more likely what it is about.
                    EXACT * (0.88 + 0.04 * exact[i].min(3) as f32)
                } else if inflected[i] {
                    INFLECTED
                } else {
                    let of = t.parts.len().max(1) as f32;
                    let part = parts[i].count_ones() as f32 / of;
                    let part = if part >= 0.5 { part * 0.5 } else { 0.0 };
                    part.max(if sub[i] { SUBWORD } else { 0.0 })
                }
            })
            .collect();
        Found { score, exact: exact.iter().map(|n| *n > 0).collect(), pairs }
    }
}

/// By stem: the term, and which of its parts if only that.
type Needles<'a> = HashMap<Cow<'a, str>, Vec<(usize, Option<usize>)>>;

fn needles(terms: &[Term]) -> Needles<'_> {
    let mut m = Needles::new();
    for (i, t) in terms.iter().enumerate() {
        m.entry(stem(&t.text)).or_default().push((i, None));
        for (p, part) in t.parts.iter().enumerate() {
            m.entry(stem(part)).or_default().push((i, Some(p)));
        }
    }
    m
}

/// How much finding each term tells: rare ones a lot, common ones little. From
/// this library's own passages, so `table` means little to who writes Go tests
/// all day.
fn term_weights(index: &Index, terms: &[Term], n: i64) -> Result<Vec<f32>> {
    let mut st = index.conn.prepare_cached("SELECT doc FROM memory_fts_terms WHERE term=?")?;
    let mut df = |t: &str| -> Result<i64> { Ok(st.query_row([t], |r| r.get(0)).optional()?.unwrap_or(0)) };
    terms
        .iter()
        .map(|t| {
            let mut d = df(&t.text)?;
            if !t.cjk && t.parts.is_empty() {
                for form in forms(&t.text) {
                    d = d.max(df(&form)?);
                }
            }
            // One that is nowhere can't tell passages apart. Counted as the rarest
            // of all, it would only leave the text little say next to the vectors.
            let there = if d > 0 || t.parts.iter().map(|p| df(p)).sum::<Result<i64>>()? > 0 { 1.0 } else { 0.25 };
            let (n, d) = (n as f32, d as f32);
            Ok(there * t.weight * (1.0 + ((n - d).max(0.0) + 0.5) / (d + 0.5)).ln())
        })
        .collect()
}

pub fn recall(engine: &Engine, q: &RecallQuery) -> Result<RecallResult> {
    let t0 = std::time::Instant::now();
    let spec = active_model_spec_for(&engine.paths);
    let model = model_in_use(&engine.paths);
    let query = crate::redact::sanitize_indexed(q.query.trim());
    let limit = q.limit.clamp(1, 50);
    let neighbors = q.neighbors.min(3);
    let allowed = allowed_sessions(engine, q, &model)?;
    let mut res = RecallResult {
        query: query.clone(),
        mode: RecallMode::Bm25,
        model_id: spec.id,
        model_ready: !model.is_empty(),
        coverage: coverage(&engine.index, &model)?,
        searched_sessions: allowed.len() as u64,
        searched_embedded_sessions: allowed.values().filter(|a| a.embedded).count() as u64,
        elapsed_ms: 0,
        hits: vec![],
    };
    if query.is_empty() || allowed.is_empty() {
        return Ok(res);
    }
    let since_ms = q.since_ms.unwrap_or(i64::MIN);
    let terms = parse_query(&query);
    let all_chunks: i64 = engine.index.conn.query_row("SELECT COUNT(*) FROM memory_chunks", [], |r| r.get(0))?;
    let weights = term_weights(&engine.index, &terms, all_chunks)?;
    let total_weight: f32 = weights.iter().sum::<f32>().max(1e-6);

    // 1. Candidates by text.
    let mut ids: Vec<i64> = vec![];
    let expr = fts_expr(&terms);
    if !expr.is_empty() {
        let mut st = engine.index.conn.prepare_cached(
            "SELECT c.id, c.key, c.ts FROM memory_fts JOIN memory_chunks c ON c.id = memory_fts.rowid
             WHERE memory_fts MATCH ?1 ORDER BY bm25(memory_fts, 3.0, 1.0)",
        )?;
        let mut rows = st.query([&expr])?;
        while let Some(r) = rows.next()? {
            if r.get::<_, i64>(2)? >= since_ms && allowed.contains_key(r.get_ref(1)?.as_str()?) {
                ids.push(r.get(0)?);
                if ids.len() >= CANDIDATE_LIMIT {
                    break;
                }
            }
        }
    }

    // 2. Every vector, by meaning. Only if any of the searched sessions has some.
    let mut cosines: HashMap<i64, f32> = HashMap::new();
    let embedder = if res.searched_embedded_sessions > 0 { ActiveEmbedder::try_load(&engine.paths) } else { None };
    // What counts as close depends on the model: most texts have something in
    // common. So it is judged against the whole library, once there is enough.
    let (mut all, mut sum, mut squares) = (0.0f32, 0.0f32, 0.0f32);
    if let Some(qvec) = embedder.and_then(|e| e.embed_query(&query).ok()) {
        let (q_scale, q_bytes) = quantize_int8(&qvec);
        let mut st = engine.index.conn.prepare_cached(
            "SELECT v.chunk_id, v.scale, v.vec, c.key, c.ts FROM memory_vectors v JOIN memory_chunks c ON c.id = v.chunk_id WHERE v.model_id = ?1",
        )?;
        let mut rows = st.query([&model])?;
        while let Some(r) = rows.next()? {
            let cos = dot_int8(q_scale, &q_bytes, r.get::<_, f64>(1)? as f32, r.get_ref(2)?.as_blob()?);
            all += 1.0;
            sum += cos;
            squares += cos * cos;
            if r.get::<_, i64>(4)? >= since_ms && allowed.contains_key(r.get_ref(3)?.as_str()?) {
                cosines.insert(r.get(0)?, cos);
            }
        }
        if !cosines.is_empty() {
            res.mode = RecallMode::Hybrid;
            let mut top: Vec<(i64, f32)> = cosines.iter().map(|(id, c)| (*id, *c)).collect();
            top.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            ids.extend(top.into_iter().take(CANDIDATE_LIMIT / 2).map(|t| t.0));
        }
    }
    ids.sort_unstable();
    ids.dedup();
    let mean = sum / all.max(1.0);
    let spread = ((squares / all.max(1.0) - mean * mean).max(0.0).sqrt() * 4.0).max(0.25);
    let enough = all / (all + 8.0);
    let closeness = |cos: f32| enough * ((cos - mean) / spread).clamp(0.0, 1.0) + (1.0 - enough) * cos.clamp(0.0, 1.0);

    // 3. Look closely at each: which words it has, where, and who said them.
    let needles = needles(&terms);
    let lower_query = fold_lower(&query);
    // One word is found as a term already.
    let phrase = (terms.len() > 1).then_some(lower_query.as_str());
    let mut titles: HashMap<&str, Found> = HashMap::new();
    let mut found: Vec<Candidate> = Vec::with_capacity(ids.len());
    {
        let mut st = engine.index.conn.prepare_cached(&format!("SELECT {CHUNK_COLS}, id, key FROM memory_chunks WHERE id = ?1"))?;
        for id in ids {
            let Some((chunk, id, key)) = st.query_row([id], |r| Ok((row_to_chunk(r)?, r.get::<_, i64>(CHUNK_COLS_N)?, r.get::<_, String>(CHUNK_COLS_N + 1)?))).optional()? else { continue };
            let Some((key, a)) = allowed.get_key_value(&key) else { continue };
            let title = titles.entry(key.as_str()).or_insert_with(|| Found::look(&terms, &needles, &a.row.meta.title));
            let mut c = Candidate {
                cos: cosines.get(&id).copied(),
                id,
                key: key.clone(),
                chunk,
                own: vec![0.0; terms.len()],
                with_near: vec![],
                exact: vec![false; terms.len()],
                partial: vec![false; terms.len()],
                pairs: title.pairs.iter().map(|p| if *p { 0.6 } else { 0.0 }).collect(),
                message: 0.0,
                best: None,
                phrase: false,
            };
            let mut best = 0.0;
            for (seg, text) in segments(&c.chunk.body, &c.chunk.segs) {
                let f = Found::look(&terms, &needles, text);
                let mut whole = 0.0;
                for (i, t) in terms.iter().enumerate() {
                    let s = f.score[i] * role_weight(seg.0, t.ident);
                    c.own[i] = c.own[i].max(s);
                    c.exact[i] |= f.exact[i];
                    c.partial[i] |= f.score[i] > 0.0;
                    if f.pairs[i] {
                        c.pairs[i] = c.pairs[i].max(role_weight(seg.0, t.ident));
                    }
                    whole += s * weights[i];
                }
                c.phrase |= seg.0 != Role::Tool && phrase.is_some_and(|p| fold_lower(text).contains(p));
                c.message = c.message.max(whole / total_weight);
                // Open at what was said rather than at a log, unless only the log has it.
                let whole = if seg.0 == Role::Tool { whole * 0.6 } else { whole + 1e-4 };
                if whole > best {
                    best = whole;
                    c.best = Some((seg.0, seg.1));
                }
            }
            for (i, t) in title.score.iter().enumerate() {
                c.own[i] = c.own[i].max(t * 0.6);
            }
            found.push(c);
        }
    }

    // 4. What the passages right before and after show counts too, by half: an
    // answer is often split over several.
    let at: HashMap<(String, u32), usize> = found.iter().enumerate().map(|(i, c)| ((c.key.clone(), c.chunk.chunk_idx), i)).collect();
    for i in 0..found.len() {
        let (key, idx) = (found[i].key.clone(), found[i].chunk.chunk_idx);
        let mut all = found[i].own.clone();
        for near in [idx.checked_sub(1), Some(idx + 1)].into_iter().flatten() {
            if let Some(&j) = at.get(&(key.clone(), near)) {
                all.iter_mut().zip(&found[j].own).for_each(|(a, n)| *a = a.max(n * 0.5));
            }
        }
        found[i].with_near = all;
    }

    // 5. Two words next to each other, as in the query, tell more than both
    // somewhere: `container image`. The more so the fewer passages have them.
    let chunks = all_chunks as f32;
    let pair_weights: Vec<f32> = (0..terms.len())
        .map(|i| {
            let n = found.iter().filter(|c| c.pairs[i] > 0.0).count() as f32;
            let weight = terms[i].after.map_or(0.0, |b| terms[i].weight.min(terms[b].weight));
            if n == 0.0 { 0.0 } else { 0.5 * weight * (1.0 + ((chunks - n).max(0.0) + 0.5) / (n + 0.5)).ln() }
        })
        .collect();
    let whole_weight = total_weight + pair_weights.iter().sum::<f32>();

    // 6. One score from it all. How close a passage without a vector is isn't
    // known, which isn't the same as far: it counts as an average candidate, or
    // the best answer would sink while the vectors are still being made.
    let known: Vec<f32> = found.iter().filter_map(|c| c.cos.map(closeness)).collect();
    let unknown = known.iter().sum::<f32>() / known.len().max(1) as f32;
    let now = now_ms();
    let mut scored: Vec<(f32, f32, Option<f32>, Candidate)> = found
        .into_iter()
        .map(|c| {
            let words = c.with_near.iter().zip(&weights).chain(c.pairs.iter().zip(&pair_weights));
            let cover = words.map(|(s, w)| s * w).sum::<f32>() / whole_weight;
            let lex = (0.65 * cover + 0.35 * c.message + if c.phrase { 0.12 } else { 0.0 }).clamp(0.0, 1.0);
            let sem = c.cos.map(closeness);
            // Either can carry a passage; both together are better than each.
            // Words weigh more: that they are there is a fact, closeness an estimate.
            let score = 1.0 - (1.0 - 0.8 * lex) * (1.0 - 0.5 * sem.unwrap_or(unknown));
            let age_days = (now - c.chunk.ts).max(0) as f32 / 86_400_000.0;
            (score * (1.0 + 0.04 * 0.5f32.powf(age_days / 45.0)), lex, sem, c)
        })
        .filter(|(_, lex, sem, _)| *lex > 0.02 || sem.is_some_and(|s| s > 0.2))
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.3.chunk.ts.cmp(&a.3.chunk.ts)).then_with(|| a.3.id.cmp(&b.3.id)));

    // 7. The best ones, not all from one session if others match.
    let sessions = scored.iter().map(|s| s.3.key.as_str()).collect::<HashSet<_>>().len();
    let per_session_cap = if sessions > 2 { 3 } else { limit };
    let mut per_session: HashMap<String, usize> = HashMap::new();
    let mut chosen: HashSet<(String, u32)> = HashSet::new();
    for (score, lex, sem, c) in scored {
        if res.hits.len() >= limit {
            break;
        }
        let count = per_session.entry(c.key.clone()).or_insert(0);
        if *count >= per_session_cap {
            continue;
        }
        let idx = c.chunk.chunk_idx;
        // Shown next to its neighbour already.
        if neighbors >= 1 && sessions > 1 && [idx.wrapping_sub(1), idx + 1].iter().any(|n| chosen.contains(&(c.key.clone(), *n))) {
            continue;
        }
        *count += 1;
        chosen.insert((c.key.clone(), idx));
        let row = &allowed[&c.key].row;
        let (before, after) = if neighbors > 0 { fetch_neighbors(&engine.index, &c.key, idx, neighbors as u32)? } else { (vec![], vec![]) };
        let matched = matched_terms(&lower_query, &terms, &c, titles.get(c.key.as_str()));
        let segs = segments(&c.chunk.body, &c.chunk.segs);
        // Found by meaning only: open at the answer.
        let said = |r: Role| segs.iter().find(|s| s.0 .0 == r).map(|s| (s.0 .0, s.0 .1));
        let (kind, message_index) = c.best.or_else(|| said(Role::Assistant)).or_else(|| said(Role::User)).unwrap_or((segs[0].0 .0, segs[0].0 .1));
        let text = clean_out(&c.chunk.body);
        let project = clean_out(&row.meta.project);
        let resume = engine.resume_command(&row.root, &row.session_id, &project);
        res.hits.push(RecallHit {
            segments: segments_out(&c.chunk),
            key: c.key,
            agent: row.agent,
            session_id: row.session_id.clone(),
            title: clean_out(&row.meta.title),
            project,
            state: row.state,
            is_put_away: row.state.is_put_away(),
            resume,
            device: row.device.clone(),
            ts: c.chunk.ts,
            chunk_idx: idx,
            turn_start: c.chunk.turn_start,
            turn_end: c.chunk.turn_end,
            message_start: c.chunk.msg_start,
            message_end: c.chunk.msg_end,
            message_index,
            kind,
            matched,
            score,
            semantic_score: sem,
            lexical_score: lex,
            text,
            before,
            after,
        });
    }
    res.elapsed_ms = t0.elapsed().as_millis() as u64;
    Ok(res)
}

const CHUNK_COLS: &str = "chunk_idx, turn_start, turn_end, msg_start, msg_end, ts, body, segs";
const CHUNK_COLS_N: usize = 8;

fn row_to_chunk(r: &rusqlite::Row) -> rusqlite::Result<ChunkRecord> {
    Ok(ChunkRecord {
        chunk_idx: r.get(0)?,
        turn_start: r.get(1)?,
        turn_end: r.get(2)?,
        msg_start: r.get(3)?,
        msg_end: r.get(4)?,
        ts: r.get(5)?,
        body: r.get(6)?,
        segs: serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or_default(),
    })
}

/// What leaves the index is masked once more, whatever got in.
fn clean_out(text: &str) -> String {
    crate::redact::for_output(text, true)
}

fn segments_out(c: &ChunkRecord) -> Vec<RecallSegment> {
    segments(&c.body, &c.segs)
        .into_iter()
        // Only its header tells, also for the second part of a long one.
        .map(|(s, t)| RecallSegment { role: s.0, tool: s.0 == Role::Tool, automatic: c.body[..s.2 as usize].lines().next_back().is_some_and(|l| l.starts_with(AUTOMATIC)), message_index: s.1, text: clean_out(t) })
        .collect()
}

/// The words of the query (`query`: all of it, folded and in lower case) that
/// this passage or its title has, as typed. Chinese has no spaces: pairs found next to each other are joined again.
fn matched_terms(query: &str, terms: &[Term], c: &Candidate, title: Option<&Found>) -> RecallMatch {
    let body = &c.chunk.body;
    let folded = fold(body);
    let hay = fold_lower(body);
    let mut m = RecallMatch::default();
    let mut joined = false;
    for (i, t) in terms.iter().enumerate() {
        let exact = c.exact[i] || title.is_some_and(|s| s.exact[i]);
        if t.weight < 0.1 {
            joined = false;
            continue;
        }
        if !exact {
            joined = false;
            if c.partial[i] || title.is_some_and(|s| s.score[i] > 0.0) {
                m.partial.push(t.show.clone());
            }
            continue;
        }
        if t.cjk && t.follows && joined {
            if let (Some(last), Some(end)) = (m.exact.last_mut(), t.show.chars().last()) {
                let longer = format!("{last}{end}");
                let same = fold(&longer);
                if query.contains(&*same) && hay.contains(&*same) {
                    *last = longer;
                    continue;
                }
            }
        }
        m.exact.push(t.show.clone());
        joined = t.cjk;
    }
    // In the other script: 備份 for 备份.
    for typed in m.exact.iter().filter(|t| t.starts_with(is_cjk)) {
        for (at, found) in folded.match_indices(&*fold(typed)) {
            let written = &body[at..at + found.len()];
            if written != typed && !m.forms.iter().any(|f| f == written) {
                m.forms.push(written.to_string());
            }
        }
    }
    let stems: HashMap<Cow<str>, &str> = terms.iter().filter(|t| !t.cjk && t.weight >= 0.1).map(|t| (stem(&t.text), t.text.as_str())).collect();
    let mut other = |tok: &str, whole: bool| {
        if whole && stems.get(stem(tok).as_ref()).is_some_and(|t| *t != tok) && !m.forms.iter().any(|f| f == tok) {
            m.forms.push(tok.to_string());
        }
    };
    for (_, text) in segments(&c.chunk.body, &c.chunk.segs) {
        each_token(text, &mut other);
    }
    m
}

fn fetch_neighbors(index: &Index, key: &str, center: u32, radius: u32) -> Result<(Vec<NeighborChunk>, Vec<NeighborChunk>)> {
    let mut st = index.conn.prepare_cached(&format!(
        "SELECT {CHUNK_COLS} FROM memory_chunks WHERE key = ?1 AND chunk_idx BETWEEN ?2 AND ?3 AND chunk_idx <> ?4 ORDER BY chunk_idx"
    ))?;
    let rows = st.query_map(params![key, center.saturating_sub(radius), center.saturating_add(radius), center], row_to_chunk)?;
    let near = rows.map(|c| {
        c.map(|c| NeighborChunk {
            chunk_idx: c.chunk_idx,
            turn_start: c.turn_start,
            turn_end: c.turn_end,
            message_start: c.msg_start,
            message_end: c.msg_end,
            text: clean_out(&c.body),
            segments: segments_out(&c),
        })
    });
    Ok(near.collect::<Result<Vec<_>, _>>()?.into_iter().partition(|n| n.chunk_idx < center))
}

// ------------------------------------------------------------------ Suggestions

/// Something to search for that is known to work here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    pub query: String,
    /// The session it finds first.
    pub key: String,
}

const SUGGESTIONS: usize = 3;

/// Up to three short queries made from the titles of the person's own sessions.
/// Each was tried and finds its session first. None while sessions are still
/// being read, as it could come out differently a moment later.
pub fn suggestions(engine: &Engine) -> Result<Vec<Suggestion>> {
    type Cache = Mutex<HashMap<PathBuf, ((i64, i64, u64), Vec<Suggestion>)>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let model = model_in_use(&engine.paths);
    let cov = coverage(&engine.index, &model)?;
    if !cov.complete {
        return Ok(vec![]);
    }
    // The same index gives the same answer, so it's worked out once.
    let state: (i64, i64) = engine.index.conn.query_row("SELECT COUNT(*), COALESCE(MAX(updated),0) FROM memory_sources", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
    let state = (state.0, state.1, cov.embedded_sessions);
    let cache = CACHE.get_or_init(Default::default);
    let db = engine.paths.index_db();
    if let Some((s, list)) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&db) {
        if *s == state {
            return Ok(list.clone());
        }
    }
    let mut out: Vec<Suggestion> = vec![];
    let mut projects: HashSet<String> = HashSet::new();
    let (rows, _) = engine.index.list_sessions(&crate::index::Filter { limit: Some(60), ..Default::default() })?;
    // One per project first, then whatever is left.
    let (first, rest): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| projects.insert(r.meta.project.clone()));
    let mut tries = 0;
    for r in first.into_iter().chain(rest) {
        if out.len() >= SUGGESTIONS || tries >= 12 {
            break;
        }
        let Some(query) = short_query(&r.meta.title).filter(|q| !out.iter().any(|s| s.query == *q)) else { continue };
        tries += 1;
        let found = recall(engine, &RecallQuery { query: query.clone(), limit: 1, neighbors: 0, ..Default::default() })?;
        if found.hits.first().is_some_and(|h| h.key == r.key) {
            out.push(Suggestion { query, key: r.key });
        }
    }
    cache.lock().unwrap_or_else(|e| e.into_inner()).insert(db, (state, out.clone()));
    Ok(out)
}

/// The first clause of a title, if it is something one would type into a
/// search box: a few words, nothing private, not cut off.
fn short_query(title: &str) -> Option<String> {
    const MAX: usize = 32;
    // Titles made from the first message end in "…" where they were cut.
    let cut = title.ends_with('…');
    let ends = |c: char| matches!(c, '，' | '。' | '；' | '：' | '？' | '！' | '、' | ',' | ';' | '?' | '!' | '\n' | '（' | '(' | '…');
    let q = title.trim_start_matches(|c: char| !c.is_alphanumeric()).split(ends).next()?.trim();
    let whole = q.len() < title.trim_end_matches('…').trim_end().len() || !cut;
    let mut q = q.to_string();
    if !whole || crate::util::width(&q) > MAX {
        // Keep whole words only; without spaces there is no telling where one ends.
        while crate::util::width(&q) > MAX || !whole {
            q.truncate(q.rfind(' ')?);
            if crate::util::width(&q) <= MAX {
                break;
            }
        }
    }
    let q = q.trim_end_matches(|c: char| !c.is_alphanumeric()).to_string();
    let private = q.contains(['/', '\\', '@', '~', '*', '<', '>', '[', '{', '=', '$']) || q.split_whitespace().any(|w| w.chars().count() > 24 || w.bytes().filter(u8::is_ascii_digit).count() > 5);
    if private || crate::redact::mask(&q) != q {
        return None;
    }
    let terms = parse_query(&q);
    let telling = terms.iter().filter(|t| t.weight >= if t.cjk { 0.6 } else { 1.0 }).count();
    (telling >= 2 && crate::util::width(&q) >= 6).then_some(q)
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
    fn names_with_signs_are_words_of_their_own() {
        for (text, name) in [
            ("the C++ part", "c++"),
            ("用C++写的", "c++"),
            ("C++17", "c++"),
            ("Visual-C++.", "c++"),
            ("(C#)", "c#"),
            ("C#/.NET", "c#"),
            ("C#/.NET", ".net"),
            ("F#, too", "f#"),
            ("用.NET写", ".net"),
            ("the .env file", ".env"),
        ] {
            assert!(tokenize_for_fts(text).iter().any(|t| t == name), "{name} in {text}: {:?}", tokenize_for_fts(text));
        }
        // Headings, issue numbers, anchors, method calls and dots.
        for text in ["# C and #42", "issue#12", "Class#method", "a++b", "load().map", "...then", "main.rs"] {
            assert!(!tokenize_for_fts(text).iter().any(|t| t.contains(['+', '#']) || t.starts_with('.')), "{text}: {:?}", tokenize_for_fts(text));
        }
        // The word without its signs is still there.
        assert_eq!(tokenize_for_fts("count++"), ["count++", "count"]);
        let terms = |q: &str| parse_query(q).into_iter().map(|t| t.text).collect::<Vec<_>>();
        assert_eq!(terms("C++ or C# in .NET, F#?"), ["c++", "or", "c#", "in", ".net", "f#"]);
        assert_eq!(terms("## heading"), ["heading"]);
    }

    #[test]
    fn forms_of_a_word_come_to_the_same() {
        for same in [
            &["shrink", "shrinks", "shrinking", "shrank", "shrunk"][..],
            &["fix", "fixes", "fixed", "fixing"],
            &["query", "queries"],
            &["retry", "retries", "retried", "retrying"],
            &["cookie", "cookies"],
            &["drop", "drops", "dropped", "dropping"],
            &["log", "logs", "logged", "logging"],
            &["image", "images", "imaging"],
            &["call", "calls", "called", "calling"],
            &["pass", "passes", "passed", "passing"],
            &["setting", "settings"],
        ] {
            let all = forms(same[0]);
            for w in same {
                assert_eq!(stem(w), stem(same[0]), "{w}");
                assert!(all.iter().any(|f| f == w), "{w} isn't looked up for {}: {all:?}", same[0]);
            }
        }
        for (a, b) in [("set", "settings"), ("part", "party"), ("factor", "factory"), ("string", "strong"), ("web", "webp"), ("contain", "container")] {
            assert_ne!(stem(a), stem(b));
        }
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
                echo: false,
            },
            Turn {
                role: Role::Assistant,
                text: format!("看这段代码：\n```rust\n{code}\n```\n已经处理好了。"),
                ts: "2026-12-01T10:00:05Z".into(),
                echo: false,
            },
        ];
        let chunks = chunk_transcript(&turns, 1000);
        assert!(chunks.len() >= 2);
        for c in &chunks {
            assert!(!c.body.contains("SECRETKEY1234567890"));
            assert!(!c.tokens().contains("secretkey1234567890"));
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
        let scoped = ScopedTestEmbedder::new(&base, true, &empty_models);

        let mut a = mk_engine("a", true);
        a.set_passphrase("correct horse battery").unwrap();
        a.backup(None, "manual", &no_progress).unwrap();

        let st = a.semantic_status().unwrap();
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

        // 3. Assert ZERO plaintext secrets anywhere in SQLite or NAS recall packs!
        let secrets = ["TOPSECRET998877", "TOPSECRETGITHUB", "supersecrettokenvalue", "1QQQQQQQQQQQQQQQQ"];
        let db_bytes = std::fs::read(a.paths.index_db()).unwrap();
        let db_lossy = String::from_utf8_lossy(&db_bytes);
        for sec in secrets {
            assert!(!db_lossy.contains(sec), "secret {sec} leaked into SQLite index.db!");
        }
        let nas_recall_dir = nas.join("hibernut-store/memory");
        let mut pack_count = 0;
        for entry in walkdir::WalkDir::new(&nas_recall_dir).into_iter().flatten() {
            if entry.file_type().is_file() {
                pack_count += 1;
                let raw_cipher = std::fs::read(entry.path()).unwrap();
                assert!(
                    raw_cipher.starts_with(b"age-encryption.org/v1"),
                    "recall pack must be age-encrypted!"
                );
                let plain = a.store.open_recall_pack(&raw_cipher).unwrap();
                let plain_str = String::from_utf8_lossy(&plain);
                for sec in secrets {
                    assert!(!plain_str.contains(sec), "secret {sec} leaked inside decrypted recall pack!");
                }
            }
        }
        assert!(pack_count >= 3, "expected encrypted recall packs on NAS");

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
        // existing neural vectors and recall packs without downgrading or re-uploading `-bm25` packs.
        scoped.set_test_embedder(false, &empty_models);
        a.backup(None, "auto", &no_progress).unwrap();
        let settle = a.sync(&no_progress).unwrap();
        assert_eq!(settle[0].uploaded, 0, "must not regenerate or re-upload recall packs: {:?}", settle[0]);
        scoped.set_test_embedder(true, &empty_models);
        assert_eq!(a.semantic_status().unwrap().embedded_sessions, 3);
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

        let scoped = ScopedTestEmbedder::new(&base, false, &empty_models);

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
            .semantic_backfill(None, &|st, done, total, _| {
                stages.lock().unwrap().push((st.to_string(), done, total));
            })
            .unwrap();
        assert_eq!(rep_bm25.indexed_sessions, 3);
        assert_eq!(rep_bm25.chunks_embedded, 0);
        let recorded = stages.lock().unwrap().clone();
        assert!(!recorded.is_empty());
        assert!(recorded.iter().all(|(s, _, _)| s == "index"), "expected stage 'index', got {recorded:?}");
        assert_eq!(recorded.last().cloned(), Some(("index".into(), 3, 3)));

        let st0 = e.semantic_status().unwrap();
        assert!(!st0.model_ready);
        assert_eq!(st0.mode, RecallMode::Bm25);
        assert_eq!(st0.total_sessions, 3);
        assert_eq!(st0.indexed_sessions, 3);
        assert_eq!(st0.embedded_sessions, 0);
        assert_eq!(st0.embedded_chunks, 0);
        assert_eq!(st0.pending_sessions, 0);

        // 2. Semantic model becomes ready, BEFORE vector backfill runs:
        // all 3 are searchable by text and none by meaning.
        scoped.set_test_embedder(true, &empty_models);
        let st1 = e.semantic_status().unwrap();
        assert!(st1.model_ready);
        assert_eq!(st1.indexed_sessions, 3);
        assert_eq!(st1.embedded_sessions, 0);
        assert_eq!(st1.embedded_chunks, 0);
        assert_eq!(st1.pending_sessions, 0, "their text is searchable");
        assert!(st1.coverage.complete);
        assert_eq!(st1.unembedded_sessions, 3);

        // 3. Partial vector backfill (1 session) reports stage "embed" and increments embedded_sessions to 1.
        stages.lock().unwrap().clear();
        let rep_part = e
            .semantic_backfill(Some(1), &|st, done, total, _| {
                stages.lock().unwrap().push((st.to_string(), done, total));
            })
            .unwrap();
        assert_eq!(rep_part.indexed_sessions, 1);
        assert!(rep_part.chunks_embedded >= 1);
        let recorded_embed = stages.lock().unwrap().clone();
        assert!(recorded_embed.iter().all(|(s, _, _)| s == "embed"), "expected stage 'embed', got {recorded_embed:?}");

        let st2 = e.semantic_status().unwrap();
        assert_eq!(st2.indexed_sessions, 3);
        assert_eq!(st2.embedded_sessions, 1);
        assert_eq!(st2.unembedded_sessions, 2);

        // 4. Model download reports stage "download" and unbounded backfill embeds all remaining sessions.
        let dl_stages = Mutex::new(Vec::<String>::new());
        e.semantic_download_model(&|st, _, _, _| dl_stages.lock().unwrap().push(st.to_string())).unwrap();
        assert!(dl_stages.lock().unwrap().iter().all(|s| s == "download"));

        let rep_rest = e.semantic_backfill(None, &no_progress).unwrap();
        assert_eq!(rep_rest.indexed_sessions, 2);
        let st3 = e.semantic_status().unwrap();
        assert_eq!(st3.indexed_sessions, 3);
        assert_eq!(st3.embedded_sessions, 3);
        assert_eq!(st3.unembedded_sessions, 0);
        assert_eq!(st3.embedded_chunks, st3.total_chunks);
    }
}
