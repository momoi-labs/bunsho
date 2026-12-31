-- Enforce the single-operator invariant (ADR-0002) without modifying makami's verbatim 0001 migration.
-- Runs inside sqlx's transaction on an empty bootstrap table, so CONCURRENTLY is neither legal nor needed.
-- squawk-ignore require-concurrent-index-creation
CREATE UNIQUE INDEX admin_users_one_operator_idx ON admin_users ((true));

CREATE TYPE entry_type AS ENUM ('topic', 'decision', 'idea', 'learning');
CREATE TYPE entry_status AS ENUM ('spark', 'testing', 'active', 'validated', 'superseded', 'killed');
CREATE TYPE link_kind AS ENUM ('relates_to', 'supersedes', 'originated_from', 'implemented_by');

CREATE TABLE entries (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    slug text NOT NULL UNIQUE CHECK (length(btrim(slug)) > 0 AND slug = lower(slug) AND slug !~ '\s'),
    entry_type entry_type NOT NULL,
    status entry_status NOT NULL,
    title text NOT NULL CHECK (title ~ '[^[:space:]]'),
    summary text NOT NULL DEFAULT '',
    content text NOT NULL,
    -- Why this choice, and which alternatives were rejected.
    rationale text NOT NULL DEFAULT '',
    tags text[] NOT NULL DEFAULT '{}',
    -- T3 Code thread link or external URL.
    source_thread text,
    -- Linked skill name or path.
    skill_ref text,
    revision_no bigint NOT NULL DEFAULT 1 CHECK (revision_no >= 1),
    -- NULL when an API token created the entry.
    created_by uuid REFERENCES admin_users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    archived_at timestamptz,
    CHECK (entry_type <> 'idea' OR status IN ('spark', 'testing', 'validated', 'killed'))
);

CREATE INDEX entries_tags_idx ON entries USING gin (tags);
CREATE INDEX entries_type_status_idx ON entries (entry_type, status) WHERE archived_at IS NULL;

-- UNIQUE (entry_id, revision_no) also serves the newest-first history of an entry.
-- `slug` and `entry_type` are immutable on `entries` and are not duplicated per revision.
CREATE TABLE entry_revisions (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    entry_id uuid NOT NULL REFERENCES entries (id) ON DELETE CASCADE,
    revision_no bigint NOT NULL CHECK (revision_no >= 1),
    title text NOT NULL CHECK (title ~ '[^[:space:]]'),
    summary text NOT NULL,
    content text NOT NULL,
    rationale text NOT NULL,
    status entry_status NOT NULL,
    tags text[] NOT NULL,
    change_note text NOT NULL DEFAULT '',
    -- For example 'operator:seba' or 'token:t3-code-mac'.
    actor_label text NOT NULL,
    source_thread text,
    skill_ref text,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (entry_id, revision_no)
);

CREATE TABLE entry_links (
    from_entry_id uuid NOT NULL REFERENCES entries (id) ON DELETE CASCADE,
    to_entry_id uuid NOT NULL REFERENCES entries (id) ON DELETE CASCADE,
    kind link_kind NOT NULL DEFAULT 'relates_to',
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (from_entry_id, to_entry_id, kind),
    CHECK (from_entry_id <> to_entry_id)
);

CREATE INDEX entry_links_to_entry_idx ON entry_links (to_entry_id);

CREATE TABLE api_tokens (
    id uuid PRIMARY KEY DEFAULT uuidv7(),
    operator_id uuid NOT NULL REFERENCES admin_users (id) ON DELETE CASCADE,
    -- For example 't3-code-macbook' or 'ios-shortcut'.
    name text NOT NULL CHECK (name ~ '[^[:space:]]'),
    -- SHA-256 digest from makami::token::hash_token. The raw token is never stored.
    token_hash bytea NOT NULL UNIQUE,
    scopes text[] NOT NULL CHECK (
        array_ndims(scopes) = 1
        AND array_lower(scopes, 1) = 1
        AND cardinality(scopes) > 0
        AND scopes <@ ARRAY['read', 'write']
    ),
    last_used_at timestamptz,
    expires_at timestamptz,
    revoked_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (operator_id, name)
);
