# Bunsho Domain Glossary

Bunsho (文書, "document") is a self-hosted knowledge base that one operator and
their agents share. These terms mean the same thing in code, tests, docs and
ADRs.

- **Operator**: the person who owns this Bunsho and signs in with a password.
  There is one. Stored in makami's `admin_users`.
  _Avoid_: admin, user, account.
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
- **API token**: the credential an agent presents instead of the operator's
  password. Only its hash is stored.
  _Avoid_: API key.
