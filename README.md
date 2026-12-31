# Bunsho

Bunsho (文書, "document") is a self-hosted knowledge base for one operator and
their agents. It keeps topics, decisions, ideas and learnings searchable, with
every revision.

Today it is only the foundation: the schema, sign-in and an empty home page.

## Run it locally

You need [mise](https://mise.jdx.dev) and a running Docker.

```bash
mise trust && mise install
mise run operator-init seba   # asks for a password of 12 characters or more
mise run dev                  # http://localhost:3000
```

`operator-init` works once. To start over, delete the local database with
`mise run down -v`.

## Check a change

```bash
mise run check   # formatting, migration lint, clippy and tests on PostgreSQL 19
```

CI runs the same command.

## Commands and settings

| Command | What it does |
| --- | --- |
| `bunsho migrate` | Applies pending migrations. `serve` never does it for you. |
| `bunsho operator init <username>` | Creates the operator. |
| `bunsho serve` | Serves the UI, `/healthz` (process is up) and `/readyz` (database answers). |

| Variable | Required | Meaning |
| --- | --- | --- |
| `DATABASE_URL` | yes | PostgreSQL 19 connection URL. |
| `BUNSHO_LISTEN` | by `serve` | Address to listen on. Must be loopback when `BUNSHO_PUBLIC_URL` uses `http://`. |
| `BUNSHO_PUBLIC_URL` | by `serve` | URL browsers use. `https://` turns on `Secure`, `__Host-` cookies and HSTS; `http://` is accepted only for localhost. |
| `BUNSHO_TRUSTED_PROXIES` | no | Comma-separated proxies whose `X-Real-IP` is believed. None by default. Over HTTPS, makami ignores private client addresses for per-IP rate limits; per-operator backoff still applies. |
| `BUNSHO_LOG_FORMAT` | no | `json` (default) or `pretty`. |

`mise.toml` sets the required variables and `BUNSHO_LOG_FORMAT` for local development.

## Layout

- `crates/bunsho-core`: schema and domain rules. It never imports the UI framework.
- `src`: the server, sign-in and the Topcoat UI.
- `migrations`: numbered SQL migrations.
- [`CONTEXT.md`](CONTEXT.md): the words this project uses.
- [`docs/adr`](docs/adr): why things are the way they are.
