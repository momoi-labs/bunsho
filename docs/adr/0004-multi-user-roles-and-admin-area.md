---
status: accepted
date: 2027-01-02
supersedes: [0002]
superseded_by: null
tags: [security, authentication, multi-user]
---

# Multi-user roles and admin area

People who share a knowledge base need separate credentials and a record of
who changed each entry. Each user has an Admin or Member role in
`admin_users`. The existing operator becomes an Admin, and
`bunsho operator init` creates the first Admin on a fresh installation.

> **Append-only:** never edit an accepted ADR. To change a decision, write a
> new ADR and link it to the old one via `supersedes` / `superseded_by`.

## Access and recovery

Both roles can read and edit shared entries. Each user manages their own
password and API tokens in `/settings`. Only Admins can manage users and
revoke other users' tokens in `/admin`. Bunsho reads the role from
PostgreSQL on each request.

Sign-in stays password-only through makami. When an Admin creates a user or
resets another user's password, makami generates a temporary password.
The first successful sign-in consumes it. Until the user chooses a permanent
password at `/password/setup`, they can only set that password or sign out.
Their API tokens also stop working during setup.

## Consequences

- A reset ends all browser sessions. Disabling a user also revokes every API
  token permanently. Enabling the user again cannot restore those tokens.
- Bunsho keeps disabled users so entries and revisions retain their authors.
  There is no hard delete. New revision labels include the username even
  when an agent writes with a token. Historical labels stay as recorded.
- An Admin cannot disable, demote or reset their own account. Bunsho also
  refuses to disable or demote the last active Admin. A transaction-scoped
  advisory lock serializes these checks with bootstrap and other admin
  changes. Each transaction rechecks the acting Admin's role and live
  session under the lock so two Admins cannot remove each other's access.
