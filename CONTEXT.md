# Bunsho Domain Glossary

Bunsho (文書, "document") is a self-hosted knowledge base that users share
with their agents.

- A **User** signs in with a password. Bunsho stores each user in
  `admin_users` with one of two roles.
- A **Member** can read and edit shared entries and manage their own
  password and API tokens.
- An **Admin** has all Member permissions and can also manage users and
  revoke any user's API tokens.
- **Entry**: one piece of knowledge, found by its slug. Every entry is exactly
  one of the four types below.
  _Avoid_: document, note, page, article.
- **Topic**: an entry that is updated in place as understanding changes.
- **Decision**: an entry that records a choice, its context and the
  alternatives it rejected.
- **Idea**: an entry that starts as a `spark`, moves to `testing`, and ends
  `validated` or `killed`.
- **Learning**: an entry that records something found out the hard way.
- **Revision**: an immutable snapshot of an entry, numbered from 1.
  _Avoid_: version, history item.
- **Link**: a directed, typed relation from one entry to another.
- **API token**: the credential an agent presents instead of a user's
  password. Only its hash is stored.
  _Avoid_: API key.
