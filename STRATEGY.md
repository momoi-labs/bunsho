# Bunsho Product Strategy

## Posture

Bunsho is a self-hosted, append-only knowledge store for cross-repository ways
of working, mental models, and technology trade-offs where an AI agent finds the
answer via MCP faster than searching the web, and a human opens the browser only
to verify, curate, or remove an entry.

## Trade-offs

1. **Agent retrieval speed over web UI polish:** Most reads and writes happen
   from T3 Code over `/mcp`, not in a browser; therefore we always optimize
   `bunsho_search` latency, ranking precision, and compact payloads before
   adding visual controls to the home or entry pages.
2. **Append-only timeline over silent overwrites:** Understanding evolves over
   months and past trade-offs matter when revisiting a decision; therefore we
   never mutate an entry in place without recording an immutable
   `entry_revisions` snapshot, and the entry detail screen always exposes
   revision history and diff.
3. **Direct agent writes with cheap recovery over pre-publish approval queues:**
   Blocking an agent behind a manual review inbox causes knowledge to stay
   trapped in chat threads; therefore `/mcp` writes take effect immediately, and
   the browser entry screen always offers one-click restore or delete/archive.
4. **Search-first SSR pages over SPA authoring tools:** Human visits are rare,
   targeted lookups or cleanup sessions; therefore we keep Topcoat
   server-rendered HTML with Kiso CSS and zero client framework, and never add a
   rich block editor, drag-and-drop canvas, or client-side router.
5. **Text store with external links over binary blob storage:** PostgreSQL stays
   small, fast to search, and trivial to back up on Hatago; therefore Bunsho
   stores plain text and Markdown only, and never stores PDFs, screenshots, or
   audio blobs inside database tables.

## Anti-vision

- **No nested folder tree or 2D link graph:** Never build an Obsidian-style
  sidebar folder hierarchy or interactive node-graph canvas; retrieval goes
  through search, type filters, tags, and typed `entry_links`.
- **No operational runbook dump:** Never turn Bunsho into a collection of
  step-by-step deploy or incident runbooks; entries capture criteria ("when to
  use or avoid X"), decisions, ideas, and learnings, while operational
  procedures live in repository docs or skills.
- **No giant conditional skill:** Never replace Bunsho lookup with one
  mega-skill full of `if/else` branches ("if X do Y, else do Z"); skills stay
  small and query Bunsho on demand.
- **No repository-specific ADRs:** Never copy single-repo ADRs (such as Hatago
  internal ADRs) into Bunsho; keep those in their own repositories and reserve
  Bunsho for cross-repo ways of working and technology notes.
- **No vanity productivity widgets:** Never put streak counters, entry-count KPI
  cards, or writing-activity charts on the home page.

### Binding "what if" decisions

- **Multi-user access (for example Deia collaborating):** **Yes.** Add
  multi-user support and an `/admin` area in a dedicated island (superseding
  ADR-0002's single-operator constraint) using `makami`.
- **Storing heavy binary files (PDFs, screenshots, audio):** **Only-if** via a
  thin wrapper to external object storage that stores only the link in Bunsho,
  never binary payloads in PostgreSQL.
- **Storing repo-specific ADRs inside Bunsho:** **No.** Those stay inside their
  owning repositories.
- **Revising taxonomy and search UX after Deia's Knowledge Management review:**
  **Yes.** Keep the initial UI and metadata lean so schema and labels stay cheap
  to refine after her review.

## Profiles

| Profile | Primary job | Context / device | UI rules | Critical journeys |
| --- | --- | --- | --- | --- |
| Agent (MCP) | Query prior criteria before deciding; distill threads into entries | Headless via T3 Code Streamable HTTP `/mcp` with Bearer token | No UI; compact ranked results, explicit `rationale` field, immutable revisions | J1, J2 |
| Operator / Admin | Verify agent writes, search when unsure, fix or delete entries, manage tokens and users | Browser on desktop LAN (`https://bunsho.int.momoi.cloud`), infrequent visits | Search input first, dense scannable lists, visible revision diff and restore, `/admin` for users, tokens, and password reset | J3, J4, J5 |
| Member (future) | Search, read, and curate shared knowledge taxonomy (for example Deia) | Browser on desktop or mobile LAN | Same search-first reading and editing screens; hide `/admin`, user management, and other operators' API tokens | J3 |

## Critical journeys

1. **J1 - Agent recall faster than web search (Agent via MCP):** Starting from a
   fresh T3 Code thread, the agent calls `bunsho_search` and `bunsho_get` for a
   past technology or workflow decision; passes when the matching entry and its
   `rationale` return in under 300 ms on the LAN without opening a browser.
2. **J2 - Agent distills a thread without losing history (Agent via MCP):** At
   the end of a research thread, the agent calls `bunsho_upsert` on an existing
   topic slug with a `change_note` and `source_thread`; passes when `entries`
   updates, `revision_no` increments, and the previous content remains intact in
   `entry_revisions`.
3. **J3 - Human verifies or looks up a doubt (Operator / Member):** Starting at
   `/`, the user searches a Portuguese or English term, opens the entry, and
   inspects its `rationale` and links; passes when the target entry appears in
   the top 5 results and renders cleanly with Kiso styles and zero client JS
   errors.
4. **J4 - Operator recovers from a bad agent edit (Operator / Admin):** Starting
   from an entry's history view, the operator inspects a line diff between two
   revisions and triggers restore (or deletes/archives a bad entry); passes when
   the entry reverts cleanly via a new revision without erasing prior history.
5. **J5 - Operator manages access and credentials (Operator / Admin):** Starting
   from `/admin`, the operator issues or revokes a scoped Bearer token (or
   changes their password, and once multi-user ships, invites/disables a
   member); passes when revoked tokens fail immediately with HTTP 401 and active
   tokens work on `/mcp`.
