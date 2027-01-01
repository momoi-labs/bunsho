# Bunsho

Bunsho (文書, "document") is a self-hosted knowledge base for one operator and
their agents. It keeps topics, decisions, ideas and learnings searchable, with
every revision.

## Run it locally

You need [mise](https://mise.jdx.dev) and a running Docker.

```bash
mise trust && mise install
mise run operator-init seba   # asks for a password of 12 characters or more
mise run dev                  # http://localhost:3000
```

`operator-init` works once. If you lose the password, run
`cargo run -- operator reset-password seba` and enter the new password twice.
For recovery without a terminal, pipe one line from a secret manager to
`bunsho operator reset-password seba --password-stdin`. A reset signs out all
browser sessions and leaves API tokens unchanged.

## Run in Docker

Set `DATABASE_URL` to a PostgreSQL 19 database reachable from the container.
Set `BUNSHO_PUBLIC_URL` to the HTTPS origin served by your reverse proxy.
Stop the old server before migrating. Migration 0004 changes how token names
are reserved, so older binaries can no longer create tokens after the upgrade.

```bash
docker build -t bunsho .
docker run --rm --read-only --cap-drop=ALL -e DATABASE_URL bunsho migrate
docker run --rm -it --read-only --cap-drop=ALL -e DATABASE_URL bunsho operator init seba
docker run --read-only --cap-drop=ALL -e DATABASE_URL -e BUNSHO_PUBLIC_URL \
  -p 127.0.0.1:8080:8080 bunsho
```

Skip `operator init` when upgrading. Point the proxy at `http://localhost:8080`.
Check `/readyz` for a 200 response before routing traffic.

## Connect an MCP client

After you initialize the operator, create an API token for each agent. For a
read-only agent with a 30-day token, run the following commands.

```bash
bunsho token create --name researcher --scopes read --expires-days 30
bunsho token list
```

Save the credential when `create` prints it. Bunsho stores only its hash.
`list` shows the token's ID, name, scopes and dates. Use
`--scopes read,write` for an agent that also updates entries. That's the default.
A `write` token alone cannot read entries. Omit `--expires-days` for a token
without an expiry. To revoke a token immediately, run
`bunsho token revoke researcher` or supply its ID in place of the name.
Revocation frees the name for reuse. Expired tokens keep their names until
you revoke them.

Set the client's transport to Streamable HTTP and its URL to
`http://localhost:3000/mcp` for local development or
`https://bunsho.int.momoi.cloud/mcp` for an HTTPS deployment at that origin.
Send the API token as a Bearer credential on every request. Browser cookies
do not authenticate MCP calls. The endpoint is stateless and accepts only
`POST` with a JSON body up to 1 MiB.

With the token in `BUNSHO_TOKEN`, check that `tools/list` returns six tools.
The client must accept both JSON and server-sent events, even when the
response is JSON.

```bash
curl --fail-with-body http://localhost:3000/mcp \
  -H "Authorization: Bearer $BUNSHO_TOKEN" \
  -H 'Content-Type: application/json' \
  -H 'Accept: application/json, text/event-stream' \
  --data '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}'
```

| Tool | Scope | Behavior |
| --- | --- | --- |
| `bunsho_search` | `read` | Ranks matches for `query` and returns snippets and summaries. |
| `bunsho_get` | `read` | Returns the entry and its rationale by `slug`. Specify `revision_no` for an immutable snapshot. Links are always current and omitted by default for snapshots. |
| `bunsho_list` | `read` | Filters summaries by `entry_type`, `status` or `tag`. Set `include_archived` to include archived entries. |
| `bunsho_recent` | `read` | Lists unarchived entries by latest update, newest first. |
| `bunsho_upsert` | `write` | Creates or fully replaces an entry. Changed fields create a new revision. |
| `bunsho_link` | `write` | Adds or removes a directed link. For example, `from_slug` supersedes `to_slug`. |

Call `bunsho_get` before updating an existing slug. Send the full entry with
`entry_type`, `title`, `summary`, `content`, `rationale`, `status`, `tags` and
`change_note`. Include `source_thread` when distilling a thread. Omitting
`source_thread` or `skill_ref` clears that field.

Behind a reverse proxy, preserve the original `Host` header, including any
non-default port. Bunsho checks it against `BUNSHO_PUBLIC_URL` and ignores
`X-Forwarded-Host`. Clients may omit `Origin`. When present, it must match the
configured scheme, host and port.

## Skills

This repository includes three agent skills under [`skills/`](skills):

- [`bunsho-recall`](skills/bunsho-recall/SKILL.md): query Bunsho before making cross-repo technology choices, weighing trade-offs, or searching the web.
- [`bunsho-save`](skills/bunsho-save/SKILL.md): create or update a single cross-repo entry with explicit rationale, change notes, and links.
- [`bunsho-harvest`](skills/bunsho-harvest/SKILL.md): user-invoked distillation of completed threads or session work into Bunsho entries.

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
| `bunsho operator reset-password <username> [--password-stdin]` | Sets a new password and revokes all browser sessions. |
| `bunsho serve` | Serves the UI, `/api/v1`, `/mcp`, `/healthz` (process is up) and `/readyz` (database answers). |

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
- `skills`: repo-local agent skills (`bunsho-recall`, `bunsho-save`, `bunsho-harvest`).
- [`CONTEXT.md`](CONTEXT.md): the words this project uses.
- [`docs/adr`](docs/adr): why things are the way they are.
