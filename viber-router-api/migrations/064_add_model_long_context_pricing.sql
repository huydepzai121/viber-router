-- Prompt-size pricing tier: when a request's prompt (input + cache write + cache read tokens)
-- is strictly greater than the threshold, the long_context_* prices apply to the whole request.
-- A NULL threshold disables the tier; a NULL long_context_* price falls back to the base price.
ALTER TABLE models ADD COLUMN long_context_threshold_tokens INTEGER CHECK (long_context_threshold_tokens > 0);
ALTER TABLE models ADD COLUMN long_context_input_1m_usd FLOAT8;
ALTER TABLE models ADD COLUMN long_context_output_1m_usd FLOAT8;
ALTER TABLE models ADD COLUMN long_context_cache_write_1m_usd FLOAT8;
ALTER TABLE models ADD COLUMN long_context_cache_read_1m_usd FLOAT8;
