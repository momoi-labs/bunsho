---
status: superseded
date: 2026-12-31
supersedes: []
superseded_by: 0004
tags: [security, authentication]
---

# One operator with a password

Bunsho has one operator, who signs in with a username and a password through makami's `AdminStore`. The account is created once, from the command line, so a fresh deployment never exposes a page where whoever arrives first becomes the owner.

> **Append-only:** never edit an accepted ADR. To change a decision, write a
> new ADR and link it to the old one via `supersedes` / `superseded_by`.

## Considered options

- **Magic links by email.** Rejected: signing in would depend on an external mail provider, for a single person on a home network.
- **A password from an environment variable.** Rejected: it stays readable in the process environment and the deployment's settings long after its one use.
- **makami's one-time temporary password.** Rejected for now: it needs a change-password screen, which does not exist yet.
- **`bunsho operator init`, which prompts for the password.** Chosen.

## Consequences

- There is no way to change or recover the password yet.
- makami's schema is copied whole, so its magic-link tables (`accounts`, `login_links`, `sessions`) exist and stay empty.
