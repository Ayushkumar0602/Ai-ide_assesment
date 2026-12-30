use std::{
    collections::HashMap,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

/// Masked view of a configured Gemini API key (never exposes the raw secret).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeminiKeyStatusDto {
    pub id: String,
    pub masked: String,
    pub cooled_down_secs: u64,
}

static KEY_COOLDOWNS: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
static RUNTIME_KEY_POOL: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
static NEXT_KEY_CURSOR: AtomicUsize = AtomicUsize::new(0);

fn cooldown_map() -> &'static Mutex<HashMap<String, Instant>> {
    KEY_COOLDOWNS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn load_env_gemini_keys() -> Vec<String> {
    let multi = read_env_or_dotenv("GEMINI_API_KEYS");
    let single = read_env_or_dotenv("GEMINI_API_KEY");
    collect_gemini_keys_from(multi.as_deref(), single.as_deref())
}

pub(crate) fn key_pool_lock() -> &'static Mutex<Vec<String>> {
    RUNTIME_KEY_POOL.get_or_init(|| Mutex::new(load_env_gemini_keys()))
}

pub(crate) fn next_cursor_offset(len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    NEXT_KEY_CURSOR.fetch_add(1, Ordering::Relaxed) % len
}

fn key_fingerprint_id(key: &str) -> String {
    // Stable FNV-1a 64-bit hash so callers can target a key for deletion without exposing it.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("gk-{hash:016x}")
}

fn mask_gemini_key(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() <= 12 {
        return "****".to_string();
    }
    let head: String = chars[..7].iter().collect();
    let tail: String = chars[chars.len().saturating_sub(5)..].iter().collect();
    format!("{head}...{tail}")
}

fn persist_keys_to_dotenv(keys: &[String]) {
    let Ok(raw) = std::fs::read_to_string(".env") else {
        return;
    };
    let mut lines: Vec<String> = Vec::new();
    let mut wrote_multi = false;
    let mut wrote_single = false;
    let first = keys.first().cloned().unwrap_or_default();
    let joined = keys.join(",");

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("GEMINI_API_KEYS=") {
            lines.push(format!("GEMINI_API_KEYS={joined}"));
            wrote_multi = true;
        } else if trimmed.starts_with("GEMINI_API_KEY=") {
            lines.push(format!("GEMINI_API_KEY={first}"));
            wrote_single = true;
        } else {
            lines.push(line.to_string());
        }
    }
    if !wrote_single {
        lines.push(format!("GEMINI_API_KEY={first}"));
    }
    if !wrote_multi {
        lines.push(format!("GEMINI_API_KEYS={joined}"));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    let tmp_path = ".env.tmp";
    if std::fs::write(tmp_path, out).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(meta) = std::fs::metadata(tmp_path) {
                let mut perms = meta.permissions();
                perms.set_mode(0o600);
                let _ = std::fs::set_permissions(tmp_path, perms);
            }
        }
        let _ = std::fs::rename(tmp_path, ".env");
    }
}

/// Lists all currently configured Gemini keys in masked form with cooldown telemetry.
#[must_use]
pub fn list_gemini_keys_masked() -> Vec<GeminiKeyStatusDto> {
    let now = Instant::now();
    let keys = key_pool_lock()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    let cd = cooldown_map().lock().ok();
    keys.into_iter()
        .map(|k| {
            let fp = key_fingerprint_id(&k);
            let secs = cd
                .as_ref()
                .and_then(|map| map.get(&fp))
                .and_then(|until| until.checked_duration_since(now))
                .map(|d| d.as_secs())
                .unwrap_or(0);
            GeminiKeyStatusDto {
                id: fp,
                masked: mask_gemini_key(&k),
                cooled_down_secs: secs,
            }
        })
        .collect()
}

/// Adds a new Gemini API key to the fallback rotation pool and updates `.env` if present.
pub fn add_gemini_key(raw_key: &str) -> Result<GeminiKeyStatusDto, String> {
    let trimmed = raw_key.trim().to_string();
    if trimmed.len() < 12 {
        return Err("API key looks too short".to_string());
    }
    let mut guard = key_pool_lock()
        .lock()
        .map_err(|_| "key pool lock poisoned".to_string())?;
    if !guard.iter().any(|existing| existing == &trimmed) {
        guard.push(trimmed.clone());
        persist_keys_to_dotenv(&guard);
    }
    Ok(GeminiKeyStatusDto {
        id: key_fingerprint_id(&trimmed),
        masked: mask_gemini_key(&trimmed),
        cooled_down_secs: 0,
    })
}

/// Removes a Gemini API key by masked fingerprint ID from the rotation pool and `.env`.
pub fn remove_gemini_key_by_id(id: &str) -> Result<bool, String> {
    let mut guard = key_pool_lock()
        .lock()
        .map_err(|_| "key pool lock poisoned".to_string())?;
    let before = guard.len();
    guard.retain(|k| key_fingerprint_id(k) != id);
    let removed = guard.len() < before;
    if removed {
        persist_keys_to_dotenv(&guard);
    }
    Ok(removed)
}

pub(crate) fn collect_gemini_keys_from(
    raw_keys: Option<&str>,
    single_key: Option<&str>,
) -> Vec<String> {
    let mut keys = Vec::new();
    for src in [raw_keys, single_key].into_iter().flatten() {
        for part in src.split([',', ';', '\n']) {
            let trimmed = part.trim();
            if !trimmed.is_empty() && !keys.iter().any(|existing: &String| existing == trimmed) {
                keys.push(trimmed.to_string());
            }
        }
    }
    keys
}

pub(crate) fn select_healthy_key_index(
    keys: &[String],
    start_idx: usize,
    now: Instant,
) -> Option<usize> {
    if keys.is_empty() {
        return None;
    }
    let guard = cooldown_map().lock().ok();
    for offset in 0..keys.len() {
        let idx = (start_idx + offset) % keys.len();
        let fp = key_fingerprint_id(&keys[idx]);
        let cooled_down = guard
            .as_ref()
            .and_then(|map| map.get(&fp))
            .is_some_and(|until| *until > now);
        if !cooled_down {
            return Some(idx);
        }
    }
    None
}

pub(crate) fn mark_key_cooldown(key: &str, duration: Duration, now: Instant) {
    let fp = key_fingerprint_id(key);
    if let Ok(mut guard) = cooldown_map().lock() {
        guard.insert(fp, now + duration);
    }
}

pub(crate) fn read_env_or_dotenv(name: &str) -> Option<String> {
    if let Ok(v) = std::env::var(name)
        && !v.trim().is_empty()
    {
        return Some(v);
    }
    let raw = std::fs::read_to_string(".env").ok()?;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == name
        {
            let val = v.trim().trim_matches('"').trim_matches('\'');
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}
