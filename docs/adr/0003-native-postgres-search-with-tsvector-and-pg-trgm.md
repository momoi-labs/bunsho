---
status: accepted
date: 2026-12-31
supersedes: []
superseded_by: null
tags: [architecture, search, postgres]
---

# Native Postgres search with tsvector and pg_trgm

Bunsho needs to find entries by their text, a misspelled title or an exact
tag. We chose PostgreSQL 19 full-text search and the bundled `pg_trgm`
extension so Hatago can run the standard Postgres image.

> **Append-only:** never edit an accepted ADR. To change a decision, write a
> new ADR and link it to the old one via `supersedes` / `superseded_by`.

## Considered options

- ParadeDB's `pg_search` offers BM25 ranking. Its AGPL-3.0 license would
  require review, and we would have to maintain a custom Postgres image for
  Hatago.
- Postgres can index a stored `tsvector` and title trigrams with GIN.
  The existing tags index supports exact matches. The `simple` configuration
  keeps terms searchable without assuming a single language for stemming.

## Consequences

- Titles carry the most weight, followed by summaries and rationales, then
  content. Title similarity and exact tags can also bring in entries that
  full-text search missed.
- Migration 0003 rewrites existing entries under an exclusive lock to
  populate the stored column. Run it during downtime. SQLx applies the
  migration in one transaction, so both indexes are built under that lock
  and cannot use `CONCURRENTLY`.
- `bunsho-core::search` owns the query, ranking and snippets. A different
  engine would need changes there and in the schema, along with tests for
  ranking and possibly a new deployment image.
