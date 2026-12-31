//! Bunsho's domain core: the schema and every rule about it.
//!
//! This crate knows nothing about HTTP or the UI framework, so the web layer
//! can be replaced without touching it (ADR-0001).

pub mod operator;

use sqlx::migrate::Migrator;

/// Every numbered migration under `migrations/`, embedded in the binary.
pub static MIGRATOR: Migrator = sqlx::migrate!("../../migrations");
