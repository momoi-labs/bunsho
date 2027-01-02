//! Bunsho's web server: configuration, sign-in and the browser UI around `bunsho-core`.

#![recursion_limit = "256"]

mod api;
pub mod auth;
pub mod config;
mod http;
mod mcp;
pub mod server;
mod ui;
