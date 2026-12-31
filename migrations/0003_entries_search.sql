CREATE EXTENSION IF NOT EXISTS pg_trgm;

-- squawk-ignore adding-field-with-default
ALTER TABLE entries ADD COLUMN search_doc tsvector GENERATED ALWAYS AS (
    setweight(to_tsvector('simple'::regconfig, title), 'A') ||
    setweight(to_tsvector('simple'::regconfig, summary), 'B') ||
    setweight(to_tsvector('simple'::regconfig, rationale), 'B') ||
    setweight(to_tsvector('simple'::regconfig, content), 'C')
) STORED;

-- squawk-ignore require-concurrent-index-creation
CREATE INDEX entries_search_doc_idx ON entries USING gin (search_doc);
-- squawk-ignore require-concurrent-index-creation
CREATE INDEX entries_title_trgm_idx ON entries USING gin (title gin_trgm_ops);
