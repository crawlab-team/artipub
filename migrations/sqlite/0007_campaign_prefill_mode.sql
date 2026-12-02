CREATE TABLE campaign_channel_items_new (
    campaign_id TEXT NOT NULL,
    post_id TEXT NOT NULL,
    channel TEXT NOT NULL CHECK (channel IN (
        'bluesky', 'x', 'linkedin', 'wechat_oa', 'v2ex', 'juejin', 'zhihu', 'xiaohongshu'
    )),
    id TEXT NOT NULL,
    lang TEXT NOT NULL CHECK (lang IN ('EN', 'ZH')),
    mode TEXT NOT NULL CHECK (mode IN ('auto', 'prefill', 'pack', 'manual_only')),
    status TEXT NOT NULL CHECK (status IN ('draft', 'approved', 'posted', 'failed')),
    copy_text TEXT NOT NULL,
    tags_json TEXT NOT NULL,
    target_url TEXT,
    alt_text TEXT NOT NULL,
    assets_json TEXT NOT NULL,
    posted_url TEXT,
    posted_at TEXT,
    owner_steps INTEGER NOT NULL DEFAULT 0 CHECK (owner_steps >= 0),
    pack_steps INTEGER NOT NULL CHECK (pack_steps >= 0),
    notes TEXT NOT NULL,
    PRIMARY KEY (campaign_id, post_id, channel),
    FOREIGN KEY (campaign_id, post_id) REFERENCES campaign_posts(campaign_id, id),
    CHECK (mode <> 'prefill' OR channel IN ('juejin', 'zhihu', 'xiaohongshu', 'wechat_oa')),
    CHECK ((status = 'posted') = (posted_at IS NOT NULL)),
    CHECK (status = 'posted' OR (posted_url IS NULL AND owner_steps = 0))
);

-- Copy the dependent friction log so foreign keys remain enforced throughout.
CREATE TABLE campaign_friction_counts_new (
    id INTEGER PRIMARY KEY,
    campaign_id TEXT NOT NULL,
    post_id TEXT NOT NULL,
    channel TEXT NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('imported_posted', 'mark_posted', 'reopen')),
    owner_steps INTEGER NOT NULL CHECK (owner_steps >= 0),
    recorded_at TEXT NOT NULL,
    FOREIGN KEY (campaign_id, post_id, channel)
        REFERENCES campaign_channel_items_new(campaign_id, post_id, channel)
);

INSERT INTO campaign_channel_items_new SELECT * FROM campaign_channel_items;
INSERT INTO campaign_friction_counts_new SELECT * FROM campaign_friction_counts;
DROP TABLE campaign_friction_counts;
DROP TABLE campaign_channel_items;
ALTER TABLE campaign_channel_items_new RENAME TO campaign_channel_items;
ALTER TABLE campaign_friction_counts_new RENAME TO campaign_friction_counts;
