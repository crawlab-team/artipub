-- The credential provider column already accepts X. Store confirmed post IDs
-- separately so the collector can fetch owned metrics without a timeline scan.
CREATE TABLE x_post_receipts (
    tweet_id TEXT NOT NULL PRIMARY KEY CHECK (
        length(tweet_id) BETWEEN 1 AND 32 AND tweet_id NOT GLOB '*[^0-9]*'),
    user_id TEXT NOT NULL CHECK (
        length(user_id) BETWEEN 1 AND 32 AND user_id NOT GLOB '*[^0-9]*'),
    published_at TEXT NOT NULL
);
CREATE INDEX x_post_receipts_owner ON x_post_receipts (user_id, tweet_id);
