---
status: accepted
date: 2026-12-31
supersedes: []
superseded_by: null
tags: [architecture, ui]
---

# Topcoat UI around a framework-free core

The browser UI is server-rendered with [Topcoat](https://github.com/tokio-rs/topcoat), and the domain lives in a separate crate, `bunsho-core`, that does not depend on it. Topcoat calls itself early-stage and warns of breaking changes, so the crate boundary keeps the cost of leaving it to one module.

> **Append-only:** never edit an accepted ADR. To change a decision, write a
> new ADR and link it to the old one via `supersedes` / `superseded_by`.

## Considered options

- **React, Kiso and TanStack, the Momoi Labs default for web applications.** Rejected: Bunsho's screens are mostly reading and forms, and one Rust binary with no client build is worth more here than a rich client.
- **The core as a module of the server crate.** Rejected: nothing but review would stop it from importing Topcoat.
- **Topcoat as the outer server.** Rejected: makami's `ProtectLayer` is axum middleware, and the MCP endpoint will come from an axum-compatible service too.
- **An axum router that mounts Topcoat as its fallback service.** Chosen.

## Consequences

- Topcoat 0.12 needs Rust 1.99, so Bunsho's MSRV is above makami's 1.98.
- `makami::axum::ProtectLayer` wraps the fallback, so every page Topcoat serves gets CSRF checks, security headers and rate limits without opting in.
- Topcoat's asset bundler and browser runtime stay off until a screen needs them. The stylesheet is embedded in the binary.
