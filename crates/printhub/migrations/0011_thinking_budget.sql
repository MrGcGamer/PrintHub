-- At most this many reasoning tokens per failure check (0: no limit). The user's Mac generates
-- about 7 tokens a second, so 512 is about 70 s.
ALTER TABLE integration_settings ADD COLUMN thinking_budget INTEGER NOT NULL DEFAULT 512;
