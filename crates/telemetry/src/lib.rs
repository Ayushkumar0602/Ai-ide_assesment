#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::{
    collections::HashMap,
    fmt,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use chrono::{DateTime, Duration, Utc};
use platform_config::TelemetryConfig;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tracing_subscriber::{EnvFilter, fmt as subscriber_fmt};

#[derive(Debug, Error)]
pub enum TelemetryError {
    #[error("invalid log filter: {0}")]
    InvalidFilter(String),
    #[error("failed to initialize global subscriber: {0}")]
    InitFailed(String),
}

/// Wrapper that masks sensitive credentials in Debug and Display output.
#[derive(Clone, PartialEq, Eq)]
pub struct Redacted<T>(T);

impl<T> Redacted<T> {
    #[must_use]
    pub const fn new(value: T) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn expose(&self) -> &T {
        &self.0
    }
}

impl<T> fmt::Debug for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl<T> fmt::Display for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

pub fn init_tracing(cfg: &TelemetryConfig) -> Result<(), TelemetryError> {
    let filter = EnvFilter::try_new(&cfg.log_filter)
        .map_err(|e| TelemetryError::InvalidFilter(e.to_string()))?;

    if cfg.json_logs {
        subscriber_fmt()
            .json()
            .with_env_filter(filter)
            .with_target(true)
            .with_current_span(true)
            .try_init()
            .map_err(|e| TelemetryError::InitFailed(e.to_string()))
    } else {
        subscriber_fmt()
            .with_env_filter(filter)
            .with_target(true)
            .try_init()
            .map_err(|e| TelemetryError::InitFailed(e.to_string()))
    }
}

/// Low-cardinality Prometheus-style metrics store (never keyed by workspace_id, candidate_id, or paths).
#[derive(Default)]
pub struct PlatformMetrics {
    counters: Mutex<HashMap<(&'static str, String), u64>>,
    latency_samples_ms: Mutex<HashMap<&'static str, Vec<u64>>>,
}

impl PlatformMetrics {
    pub fn inc_counter(&self, metric: &'static str, cell_label: &str, delta: u64) {
        if let Ok(mut guard) = self.counters.lock() {
            *guard.entry((metric, cell_label.to_string())).or_insert(0) += delta;
        }
    }

    pub fn observe_latency_ms(&self, metric: &'static str, ms: u64) {
        if let Ok(mut guard) = self.latency_samples_ms.lock() {
            let buf = guard.entry(metric).or_default();
            if buf.len() >= 4096 {
                buf.remove(0);
            }
            buf.push(ms);
        }
    }

    #[must_use]
    pub fn counter_value(&self, metric: &'static str, cell_label: &str) -> u64 {
        self.counters
            .lock()
            .ok()
            .and_then(|g| g.get(&(metric, cell_label.to_string())).copied())
            .unwrap_or(0)
    }

    #[must_use]
    pub fn percentile_ms(&self, metric: &'static str, pct: usize) -> Option<u64> {
        let guard = self.latency_samples_ms.lock().ok()?;
        let mut vals = guard.get(metric)?.clone();
        if vals.is_empty() {
            return None;
        }
        vals.sort_unstable();
        let idx = ((vals.len() - 1) * pct.min(100)) / 100;
        vals.get(idx).copied()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CircuitState {
    Closed,
    Open,
    HalfOpen,
}

struct BreakerInner {
    state: CircuitState,
    consecutive_failures: u32,
    opened_at: Option<DateTime<Utc>>,
}

/// Circuit breaker protecting external dependencies (AI providers, package proxy, object store).
pub struct CircuitBreaker {
    failure_threshold: u32,
    cooldown: Duration,
    inner: Mutex<BreakerInner>,
}

impl CircuitBreaker {
    #[must_use]
    pub fn new(failure_threshold: u32, cooldown: Duration) -> Self {
        Self {
            failure_threshold: failure_threshold.max(1),
            cooldown,
            inner: Mutex::new(BreakerInner {
                state: CircuitState::Closed,
                consecutive_failures: 0,
                opened_at: None,
            }),
        }
    }

    pub fn allow_request(&self, now: DateTime<Utc>) -> bool {
        let Ok(mut guard) = self.inner.lock() else {
            return false;
        };
        match guard.state {
            CircuitState::Closed | CircuitState::HalfOpen => true,
            CircuitState::Open => {
                if guard
                    .opened_at
                    .is_some_and(|opened| now - opened >= self.cooldown)
                {
                    guard.state = CircuitState::HalfOpen;
                    true
                } else {
                    false
                }
            }
        }
    }

    pub fn record_success(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.state = CircuitState::Closed;
            guard.consecutive_failures = 0;
            guard.opened_at = None;
        }
    }

    pub fn record_failure(&self, now: DateTime<Utc>) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.consecutive_failures += 1;
            if guard.consecutive_failures >= self.failure_threshold {
                guard.state = CircuitState::Open;
                guard.opened_at = Some(now);
            }
        }
    }

    #[must_use]
    pub fn state(&self) -> CircuitState {
        self.inner.lock().map_or(CircuitState::Open, |g| g.state)
    }
}

/// Bounded retry budget preventing retry storms under downstream degradation.
pub struct RetryBudget {
    tokens: AtomicU64,
    max_tokens: u64,
}

impl RetryBudget {
    #[must_use]
    pub fn new(max_tokens: u64) -> Self {
        Self {
            tokens: AtomicU64::new(max_tokens),
            max_tokens,
        }
    }

    pub fn record_success_deposit(&self) {
        let _ = self
            .tokens
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |cur| {
                Some((cur + 1).min(self.max_tokens))
            });
    }

    pub fn try_consume_retry(&self) -> bool {
        self.tokens
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |cur| cur.checked_sub(1))
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacted_never_prints_secret() {
        let secret = Redacted::new("super-secret-token-123".to_string());
        assert_eq!(format!("{secret:?}"), "[REDACTED]");
        assert_eq!(format!("{secret}"), "[REDACTED]");
        assert_eq!(secret.expose(), "super-secret-token-123");
    }

    #[test]
    fn circuit_breaker_opens_and_recovers_via_half_open() {
        let cb = CircuitBreaker::new(2, Duration::seconds(30));
        let t0 = Utc::now();
        assert!(cb.allow_request(t0));
        cb.record_failure(t0);
        assert_eq!(cb.state(), CircuitState::Closed);
        cb.record_failure(t0);
        assert_eq!(cb.state(), CircuitState::Open);
        assert!(!cb.allow_request(t0 + Duration::seconds(10)));
        assert!(cb.allow_request(t0 + Duration::seconds(31)));
        assert_eq!(cb.state(), CircuitState::HalfOpen);
        cb.record_success();
        assert_eq!(cb.state(), CircuitState::Closed);
    }

    #[test]
    fn metrics_and_retry_budget_track_bounds() {
        let m = PlatformMetrics::default();
        m.inc_counter("admission_rejections_total", "cell-01", 2);
        assert_eq!(m.counter_value("admission_rejections_total", "cell-01"), 2);
        for v in [10, 20, 30, 40, 100] {
            m.observe_latency_ms("workspace_ready_ms", v);
        }
        assert_eq!(m.percentile_ms("workspace_ready_ms", 50), Some(30));

        let rb = RetryBudget::new(1);
        assert!(rb.try_consume_retry());
        assert!(!rb.try_consume_retry());
        rb.record_success_deposit();
        assert!(rb.try_consume_retry());
    }
}
