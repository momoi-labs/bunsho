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
| Screens | `src/ui.rs` |
| Product components | `src/ui.rs` |
| Kiso stylesheets | `assets/kiso/tokens.css`, `assets/kiso/ui.css` |
| Product CSS | `assets/app.css` |

## Product components

- `brand_mark` (`src/ui.rs`): 32x32 (`--size-control-sm`) Bunsho symbol (`文`) used in the login brand, sidebar header and phone header.
- `brand_lockup` (`src/ui.rs`): symbol + product name and subtitle.

## Product rules

- Follow the system color scheme (`<html>` carries no `data-theme` attribute).
- Keep the UI functional without client-side JavaScript so CSP stays at `default-src 'none'; style-src 'self'; img-src 'self'`. Interactive overlays (such as the header account menu and mobile login help) use native HTML (`popover` and `<details>`).
- Do not override Kiso shell chrome (`.sidebar-header`, `.topbar`, `.nav-item`, `.card`, `.empty`) in `assets/app.css`.

## Pattern choices

| Screen | Pattern |
| --- | --- |
| `/login` (`login_page`, `login`) | `Login / authentication` (two-column context panel + sign-in Card; collapses to one column with `Disclosure` on narrow viewports) |
| `/` (`home`) | `ConsoleShell` (`ApplicationShell` with sidebar, header breadcrumb + native popover account menu, `.page` with `PageHeader` and edge-to-edge `EmptyState` inside a `Card`, plus `BottomNav` on phones) |

## Exceptions

| Contract | What and why | Where | Issue | When to remove |
| --- | --- | --- | --- | --- |
| `ConsoleShell` & `Login` interactive controls | Sidebar collapse toggle, tablet (`700–1023px`) navigation drawer, theme switcher, password show/hide button and login submit busy state are omitted in M0 because Bunsho ships zero client JavaScript under its strict CSP (ADR-0001) and `Overview` is the only destination. | `src/ui.rs` | N/A (ADR-0001 M0 scope) | Tablet drawer before a second navigation destination ships; other controls when Topcoat browser runtime or progressive enhancement is introduced. |
| Webfonts (`Inter`, `JetBrains Mono`) | System font fallback is used while no local font files are bundled under `font-src 'self'`. | `src/ui.rs`, `src/server.rs` | N/A (M0 scope) | When self-hosted font assets are added. |
| CSP `img-src 'self'` | `ui.css` uses `data:` SVG backgrounds for custom `<select>` arrows and checkboxes; nothing uses them in M0. | `src/server.rs` | N/A (M0 scope) | Before adding `<select>` or custom checkboxes, allow `data:` or serve asset files under `'self'`. |

## Verify

1. Start PostgreSQL and run formatting, migration lint, clippy and tests: `mise run check`.
2. Initialize an operator once: `mise run operator-init seba`.
3. Serve locally: `mise run dev` and inspect `http://localhost:3000/login` and `http://localhost:3000/` in both light and dark system themes at desktop and 390px widths.
