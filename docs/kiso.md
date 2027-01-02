# Kiso in Bunsho

Bunsho's server-rendered browser UI follows Kiso. This file records only what
Kiso leaves to the product. The rules live in the Kiso contracts. If this file
and a contract disagree, the contract wins and this file has a bug.

## Contracts

- Package: `@momoi-labs/kiso` `1.24.0` (tokens and `ui.css` copied verbatim into `assets/kiso/`, no React/JS build per [ADR-0001](adr/0001-topcoat-ui-around-a-framework-free-core.md)).
- Contracts: `@momoi-labs/kiso@1.24.0` (`kiso/AGENTS.md`, `kiso/docs/`).

## Paths

| What | Where |
| --- | --- |
| Screens | `src/ui/` (`login.rs`, `entries.rs`, `editor.rs`, `detail.rs`, `settings.rs`) |
| Product components | `src/ui/shell.rs`, `src/ui/mod.rs` |
| Kiso stylesheets | `assets/kiso/tokens.css`, `assets/kiso/ui.css` |
| Product CSS | `assets/app.css` |

## Product components

- `brand_mark` (`src/ui/shell.rs`): 32x32 (`--size-control-sm`) Bunsho symbol (`文`) used in the login brand, sidebar header and phone header.
- `brand_lockup` (`src/ui/shell.rs`): symbol + product name and subtitle.
- `console_shell` (`src/ui/shell.rs`): `ConsoleShell` with `Entries` and `Settings` destinations in the sidebar, a native `popover="auto"` tablet drawer, the account popover and the phone `BottomNav`.
- `type_badge`, `status_badge`, `archived_badge` (`src/ui/mod.rs`): entry type, lifecycle status and archived state as Kiso badges.
- `alert` (`src/ui/mod.rs`): square Kiso `Alert` with a severity rail (`.alert-rail`) for refused forms, rate limits and confirmations.
- `confirm_dialog` (`src/ui/shell.rs`): centered `popover="auto"` dialog around one POST form. Archive, unarchive, restore, link removal and token revocation use it. No confirmation rows inside tables.
- Diff viewer (`src/ui/detail.rs`, `.diff-viewer` in `assets/app.css`): changed metadata with status badges, then added, removed and unchanged lines, flush with the card edges.
- History selection (`src/ui/detail.rs`, `.history-toolbar` in `assets/app.css`): a GET form with one checkbox per revision. CSS `:has()` and a counter update the hint for any number of revisions. The server answers `action=compare` and `action=restore`, and explains a selection it cannot use.

## Product rules

- Follow the system color scheme (`<html>` carries no `data-theme` attribute).
- Keep the UI functional without client-side JavaScript so CSP stays at `default-src 'none'; style-src 'self'; img-src 'self' data:; form-action 'self'; base-uri 'none'; frame-ancestors 'none'`. `data:` is allowed only for images, because `ui.css` draws `<select>` arrows and checkbox marks as `data:` SVG. Interactive overlays (the tablet navigation drawer, header account menu and confirmation dialogs) use the native `popover` attribute. Login help on narrow screens uses `<details>`.
- Render entry content as escaped plain text with `white-space: pre-wrap`. No Markdown and no raw HTML.
- Link `source_thread` and `skill_ref` only when they parse as `https` URLs.
- Show a new API token secret once, in the `POST /settings/tokens` response (`Cache-Control: private, no-store`), never in a URL.
- Answer a rate-limited `/login`, `/settings/tokens` or `/settings/password` form with its HTML page, keeping HTTP 429 and `Retry-After`.
- Show a refused field with `.field-error`, `aria-invalid` and `aria-describedby`, keep the submitted values (never passwords) and focus the first invalid field.
- Separate tags with commas. Quote a tag that contains a comma: `"a,b", c`.
- Do not override Kiso shell chrome (`.sidebar-header`, `.topbar`, `.nav-item`, `.card`, `.empty`) in `assets/app.css`.

## Pattern choices

| Screen | Pattern |
| --- | --- |
| `/login` (`login_page`, `login`) | `Login / authentication` (two-column context panel + sign-in Card; collapses to one column with `Disclosure` on narrow viewports) |
| Every signed-in screen | `ConsoleShell` (`ApplicationShell` with sidebar, tablet `popover` drawer, header breadcrumb + native popover account menu, `BottomNav` on phones) |
| `/` (`entries::home`) | `ListPage` (`width: full`): `PageHeader` with `New entry`, two-row GET filter form (search, then facets), dense `Table` with search snippets in the `Title` cell, filtered-empty row, `.table-footer` with the count and Previous/Next; edge-to-edge `EmptyState` in a `Card` when the database is empty |
| `/entries/new`, `/entries/{slug}/edit` (`editor`) | `FormPage` with a two-column metadata `.form-grid`, sticky `.form-actions`, and a danger `Alert` plus field errors on 422. An archived entry shows a guard instead of the form |
| `/entries/{slug}` (`detail::entry`) | `DetailPage` (`width: full`): one-line metadata list, `.detail-tabs` Card with `Content` and `History` links, compact links `Table`, flush history `Table` with its toolbar and diff viewer |
| `/settings` (`settings`) | `Settings` page (`.settings-split`): a section title beside each `.settings-group` Card, API tokens table + create form, password form, one-time secret in a warning `Alert` |

## Exceptions

| Contract | What and why | Where | Issue | When to remove |
| --- | --- | --- | --- | --- |
| `ConsoleShell` & `Login` interactive controls | Sidebar collapse toggle, theme switcher, password show/hide button and login submit busy state are omitted because Bunsho ships zero client JavaScript under its strict CSP (ADR-0001). The tablet drawer shipped in M3b as a native `popover`. | `src/ui/shell.rs`, `src/ui/login.rs` | N/A (ADR-0001 scope) | When Topcoat browser runtime or progressive enhancement is introduced. |
| `Tabs` | `.detail-nav` is a `<nav>` of ordinary links (`?tab=content`, `?tab=history`) with `aria-current="page"`. It has no `tablist`, `tab` or `tabpanel` roles, because each link loads a page and arrow keys do not move between tabs. | `src/ui/detail.rs` | N/A (ADR-0001 scope) | When progressive enhancement is introduced. |
| Webfonts (`Inter`, `JetBrains Mono`) | System font fallback is used while no local font files are bundled under `font-src 'self'`. | `src/ui/mod.rs`, `src/server.rs` | N/A (M0 scope) | When self-hosted font assets are added. |

## Verify

1. Start PostgreSQL and run formatting, migration lint, clippy and tests: `mise run check`.
2. Initialize an operator once: `mise run operator-init seba`.
3. Serve locally: `mise run dev` and inspect `/login`, `/`, `/entries/new`, an entry's `Content` and `History` tabs and `/settings` on `http://localhost:3000` in light and dark system themes at 390, 700, 1000, 1280 and 1440px widths.
