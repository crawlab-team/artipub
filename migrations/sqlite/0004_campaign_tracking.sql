CREATE TABLE campaigns (
    id TEXT PRIMARY KEY NOT NULL,
    slug TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    description TEXT NOT NULL,
    start_date TEXT NOT NULL,
    end_date TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE campaign_posts (
    campaign_id TEXT NOT NULL REFERENCES campaigns(id),
    id TEXT NOT NULL,
    seq INTEGER NOT NULL CHECK (seq > 0),
    slug TEXT NOT NULL,
    title TEXT NOT NULL,
    target_date TEXT NOT NULL,
    approval_ref TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('draft', 'approved', 'posted', 'failed')),
    PRIMARY KEY (campaign_id, id),
    UNIQUE (campaign_id, slug),
    UNIQUE (campaign_id, seq)
);

CREATE TABLE campaign_channel_items (
    campaign_id TEXT NOT NULL,
    post_id TEXT NOT NULL,
    channel TEXT NOT NULL CHECK (channel IN (
        'bluesky', 'x', 'linkedin', 'wechat_oa', 'v2ex', 'juejin', 'zhihu', 'xiaohongshu'
    )),
    id TEXT NOT NULL,
    lang TEXT NOT NULL CHECK (lang IN ('EN', 'ZH')),
    mode TEXT NOT NULL CHECK (mode IN ('auto', 'pack', 'manual_only')),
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
    CHECK ((status = 'posted') = (posted_at IS NOT NULL)),
    CHECK (status = 'posted' OR (posted_url IS NULL AND owner_steps = 0))
);

CREATE TABLE campaign_assets (
    campaign_id TEXT NOT NULL REFERENCES campaigns(id),
    id TEXT NOT NULL,
    filename TEXT NOT NULL,
    stored_path TEXT NOT NULL,
    mime_type TEXT NOT NULL CHECK (mime_type IN ('image/png', 'image/jpeg', 'image/webp')),
    size INTEGER NOT NULL CHECK (size > 0),
    PRIMARY KEY (campaign_id, id)
);

CREATE TABLE campaign_friction_counts (
    id INTEGER PRIMARY KEY,
    campaign_id TEXT NOT NULL,
    post_id TEXT NOT NULL,
    channel TEXT NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('imported_posted', 'mark_posted', 'reopen')),
    owner_steps INTEGER NOT NULL CHECK (owner_steps >= 0),
    recorded_at TEXT NOT NULL,
    FOREIGN KEY (campaign_id, post_id, channel)
        REFERENCES campaign_channel_items(campaign_id, post_id, channel)
);
