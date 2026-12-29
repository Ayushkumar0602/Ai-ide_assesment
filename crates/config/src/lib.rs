#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::{env, net::SocketAddr, time::Duration};

use platform_types::CellId;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ConfigError {
    #[error("missing required environment variable: {0}")]
    MissingEnv(&'static str),
    #[error("invalid value for {key}: {reason}")]
    InvalidValue { key: &'static str, reason: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ControlPlaneConfig {
    pub service_name: String,
    pub cell_id: CellId,
    pub http: HttpServerConfig,
    pub database: DatabaseConfig,
    pub redis: RedisConfig,
    pub nats: NatsConfig,
    pub telemetry: TelemetryConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HttpServerConfig {
    pub bind_addr: SocketAddr,
    pub request_timeout_ms: u64,
    pub max_body_bytes: usize,
    pub shutdown_grace_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DatabaseConfig {
    pub url: String,
    pub max_connections: u32,
    pub min_connections: u32,
    pub acquire_timeout_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RedisConfig {
    pub url: String,
    pub operation_timeout_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NatsConfig {
    pub url: String,
    pub publish_timeout_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TelemetryConfig {
    pub log_filter: String,
    pub json_logs: bool,
}

impl ControlPlaneConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        let cell_raw = env_or_default("PLATFORM_CELL_ID", "local-cell-01");
        let cell_id = CellId::parse(cell_raw).map_err(|e| ConfigError::InvalidValue {
            key: "PLATFORM_CELL_ID",
            reason: e.to_string(),
        })?;

        let bind_raw = env_or_default("HTTP_BIND_ADDR", "127.0.0.1:8080");
        let bind_addr: SocketAddr =
            bind_raw
                .parse()
                .map_err(|e: std::net::AddrParseError| ConfigError::InvalidValue {
                    key: "HTTP_BIND_ADDR",
                    reason: e.to_string(),
                })?;

        let cfg = Self {
            service_name: env_or_default("SERVICE_NAME", "control-plane"),
            cell_id,
            http: HttpServerConfig {
                bind_addr,
                request_timeout_ms: parse_u64("HTTP_REQUEST_TIMEOUT_MS", 60_000)?,
                max_body_bytes: parse_usize("HTTP_MAX_BODY_BYTES", 1_048_576)?,
                shutdown_grace_ms: parse_u64("HTTP_SHUTDOWN_GRACE_MS", 10_000)?,
            },
            database: DatabaseConfig {
                url: env_or_default(
                    "DATABASE_URL",
                    "postgres://platform:platform@127.0.0.1:5432/cloud_ide",
                ),
                max_connections: parse_u32("DATABASE_MAX_CONNECTIONS", 20)?,
                min_connections: parse_u32("DATABASE_MIN_CONNECTIONS", 2)?,
                acquire_timeout_ms: parse_u64("DATABASE_ACQUIRE_TIMEOUT_MS", 3_000)?,
            },
            redis: RedisConfig {
                url: env_or_default("REDIS_URL", "redis://127.0.0.1:6379"),
                operation_timeout_ms: parse_u64("REDIS_OPERATION_TIMEOUT_MS", 1_000)?,
            },
            nats: NatsConfig {
                url: env_or_default("NATS_URL", "nats://127.0.0.1:4222"),
                publish_timeout_ms: parse_u64("NATS_PUBLISH_TIMEOUT_MS", 2_000)?,
            },
            telemetry: TelemetryConfig {
                log_filter: env_or_default("RUST_LOG", "info"),
                json_logs: parse_bool("LOG_JSON", true)?,
            },
        };

        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.service_name.trim().is_empty() {
            return Err(ConfigError::InvalidValue {
                key: "SERVICE_NAME",
                reason: "must not be empty".to_string(),
            });
        }
        if self.http.request_timeout_ms == 0 || self.http.request_timeout_ms > 120_000 {
            return Err(ConfigError::InvalidValue {
                key: "HTTP_REQUEST_TIMEOUT_MS",
                reason: "must be in 1..=120000".to_string(),
            });
        }
        if self.http.max_body_bytes == 0 || self.http.max_body_bytes > 16 * 1024 * 1024 {
            return Err(ConfigError::InvalidValue {
                key: "HTTP_MAX_BODY_BYTES",
                reason: "must be in 1..=16MiB".to_string(),
            });
        }
        if self.database.max_connections == 0
            || self.database.min_connections > self.database.max_connections
        {
            return Err(ConfigError::InvalidValue {
                key: "DATABASE_MAX_CONNECTIONS",
                reason: "min_connections must be <= max_connections and max_connections > 0"
                    .to_string(),
            });
        }
        if !self.database.url.starts_with("postgres://")
            && !self.database.url.starts_with("postgresql://")
        {
            return Err(ConfigError::InvalidValue {
                key: "DATABASE_URL",
                reason: "must start with postgres:// or postgresql://".to_string(),
            });
        }
        if !self.redis.url.starts_with("redis://") && !self.redis.url.starts_with("rediss://") {
            return Err(ConfigError::InvalidValue {
                key: "REDIS_URL",
                reason: "must start with redis:// or rediss://".to_string(),
            });
        }
        if !self.nats.url.starts_with("nats://") && !self.nats.url.starts_with("tls://") {
            return Err(ConfigError::InvalidValue {
                key: "NATS_URL",
                reason: "must start with nats:// or tls://".to_string(),
            });
        }
        Ok(())
    }

    #[must_use]
    pub const fn request_timeout(&self) -> Duration {
        Duration::from_millis(self.http.request_timeout_ms)
    }
}

fn env_or_default(key: &'static str, default: &str) -> String {
    env::var(key).unwrap_or_else(|_| default.to_string())
}

fn parse_u64(key: &'static str, default: u64) -> Result<u64, ConfigError> {
    match env::var(key) {
        Ok(raw) => raw.parse::<u64>().map_err(|e| ConfigError::InvalidValue {
            key,
            reason: e.to_string(),
        }),
        Err(_) => Ok(default),
    }
}

fn parse_u32(key: &'static str, default: u32) -> Result<u32, ConfigError> {
    match env::var(key) {
        Ok(raw) => raw.parse::<u32>().map_err(|e| ConfigError::InvalidValue {
            key,
            reason: e.to_string(),
        }),
        Err(_) => Ok(default),
    }
}

fn parse_usize(key: &'static str, default: usize) -> Result<usize, ConfigError> {
    match env::var(key) {
        Ok(raw) => raw.parse::<usize>().map_err(|e| ConfigError::InvalidValue {
            key,
            reason: e.to_string(),
        }),
        Err(_) => Ok(default),
    }
}

fn parse_bool(key: &'static str, default: bool) -> Result<bool, ConfigError> {
    match env::var(key) {
        Ok(raw) => match raw.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Ok(true),
            "false" | "0" | "no" => Ok(false),
            _ => Err(ConfigError::InvalidValue {
                key,
                reason: "expected true/false".to_string(),
            }),
        },
        Err(_) => Ok(default),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_valid_config() -> ControlPlaneConfig {
        ControlPlaneConfig {
            service_name: "control-plane".to_string(),
            cell_id: CellId::parse("local-cell-01").unwrap(),
            http: HttpServerConfig {
                bind_addr: "127.0.0.1:8080".parse().unwrap(),
                request_timeout_ms: 15_000,
                max_body_bytes: 1_048_576,
                shutdown_grace_ms: 10_000,
            },
            database: DatabaseConfig {
                url: "postgres://user:pass@127.0.0.1:5432/db".to_string(),
                max_connections: 10,
                min_connections: 2,
                acquire_timeout_ms: 3_000,
            },
            redis: RedisConfig {
                url: "redis://127.0.0.1:6379".to_string(),
                operation_timeout_ms: 1_000,
            },
            nats: NatsConfig {
                url: "nats://127.0.0.1:4222".to_string(),
                publish_timeout_ms: 2_000,
            },
            telemetry: TelemetryConfig {
                log_filter: "info".to_string(),
                json_logs: true,
            },
        }
    }

    #[test]
    fn valid_config_passes_validation() {
        assert!(sample_valid_config().validate().is_ok());
    }

    #[test]
    fn rejects_invalid_pool_bounds() {
        let mut cfg = sample_valid_config();
        cfg.database.min_connections = 20;
        cfg.database.max_connections = 10;
        assert!(matches!(
            cfg.validate(),
            Err(ConfigError::InvalidValue {
                key: "DATABASE_MAX_CONNECTIONS",
                ..
            })
        ));
    }

    #[test]
    fn rejects_unbounded_body_size() {
        let mut cfg = sample_valid_config();
        cfg.http.max_body_bytes = 64 * 1024 * 1024;
        assert!(matches!(
            cfg.validate(),
            Err(ConfigError::InvalidValue {
                key: "HTTP_MAX_BODY_BYTES",
                ..
            })
        ));
    }

    #[test]
    fn rejects_invalid_database_scheme() {
        let mut cfg = sample_valid_config();
        cfg.database.url = "mysql://127.0.0.1:3306/db".to_string();
        assert!(matches!(
            cfg.validate(),
            Err(ConfigError::InvalidValue {
                key: "DATABASE_URL",
                ..
            })
        ));
    }
}
