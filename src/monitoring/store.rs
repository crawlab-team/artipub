use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{FromRow, Row, SqlitePool, sqlite::SqliteRow};

#[derive(Clone)]
pub struct MonitoringStore {
    pool: SqlitePool,
}

#[derive(FromRow, Serialize)]
pub(super) struct Account {
    pub platform: String,
    pub actor_id: String,
    pub handle: String,
    pub label: String,
    pub followers: Option<i64>,
    pub posts_count: Option<i64>,
    pub snapshot_date: String,
    pub collected_at: String,
}

#[derive(FromRow, Serialize)]
pub(super) struct Post {
    pub id: String,
    pub platform: String,
    pub uri: String,
    pub actor_id: String,
    pub handle: String,
    pub product_slug: Option<String>,
    pub label: Option<String>,
    pub title: Option<String>,
    pub text_excerpt: Option<String>,
    pub url: String,
    pub published_at: Option<String>,
    pub snapshot_date: String,
    pub collected_at: String,
    pub views: Option<i64>,
    pub likes: Option<i64>,
    pub reposts: Option<i64>,
    pub replies: Option<i64>,
    pub quotes: Option<i64>,
    pub unreplied_comments_count: Option<i64>,
}

#[derive(FromRow, Serialize)]
pub(super) struct PageView {
    pub platform: String,
    #[serde(skip)]
    pub project_id: String,
    #[sqlx(rename = "stable_slug")]
    pub project_slug: String,
    pub project_name: String,
    pub request_path: String,
    pub snapshot_date: String,
    pub collected_at: String,
    pub window_day: String,
    pub window_7d_start: String,
    pub window_7d_end: String,
    pub pageviews_day: Option<i64>,
    pub visitors_day: Option<i64>,
    pub pageviews_7d: Option<i64>,
    pub visitors_7d: Option<i64>,
}

#[derive(FromRow, Serialize)]
struct Attention {
    id: String,
    platform: String,
    post_url: String,
    kind: String,
    summary: String,
    created_at: String,
}

#[derive(Serialize)]
struct Compared<S, W> {
    #[serde(flatten)]
    snapshot: S,
    wow: Option<W>,
}

#[derive(FromRow, Serialize)]
struct AccountWow {
    baseline_date: String,
    #[sqlx(rename = "wow_followers")]
    followers: Option<i64>,
}

#[derive(FromRow, Serialize)]
struct PostWow {
    baseline_date: String,
    #[sqlx(rename = "wow_likes")]
    likes: Option<i64>,
    #[sqlx(rename = "wow_reposts")]
    reposts: Option<i64>,
    #[sqlx(rename = "wow_replies")]
    replies: Option<i64>,
    #[sqlx(rename = "wow_quotes")]
    quotes: Option<i64>,
}

#[derive(FromRow, Serialize)]
struct PageViewWow {
    baseline_date: String,
    #[sqlx(rename = "wow_pageviews_day")]
    pageviews_day: Option<i64>,
    #[sqlx(rename = "wow_visitors_day")]
    visitors_day: Option<i64>,
    #[sqlx(rename = "wow_pageviews_7d")]
    pageviews_7d: Option<i64>,
    #[sqlx(rename = "wow_visitors_7d")]
    visitors_7d: Option<i64>,
}

#[derive(FromRow, Serialize)]
struct DailyActivity {
    date: String,
    blog_views: Option<i64>,
    bluesky_interactions: Option<i64>,
    tracked_posts: Option<i64>,
}

#[derive(Serialize)]
pub(crate) struct Summary {
    collected_at: Option<String>,
    accounts: Vec<Compared<Account, AccountWow>>,
    posts: Vec<Compared<Post, PostWow>>,
    page_views: Vec<Compared<PageView, PageViewWow>>,
    attention: Vec<Attention>,
    daily_series: Vec<DailyActivity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    campaign_rollup: Option<crate::campaigns_track::Rollup>,
    publications: Vec<crate::campaigns_track::PublicationEvent>,
}

impl MonitoringStore {
    pub(crate) fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub(crate) async fn migrate(&self) -> Result<(), sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        sqlx::raw_sql(
            "CREATE TABLE IF NOT EXISTS monitoring_account_snapshots (
                platform TEXT NOT NULL, actor_id TEXT NOT NULL, snapshot_date TEXT NOT NULL,
                handle TEXT NOT NULL, label TEXT NOT NULL, followers INTEGER, posts_count INTEGER,
                collected_at TEXT NOT NULL, PRIMARY KEY (platform, actor_id, snapshot_date)
            );
            CREATE TABLE IF NOT EXISTS monitoring_post_snapshots (
                platform TEXT NOT NULL, uri TEXT NOT NULL, snapshot_date TEXT NOT NULL,
                id TEXT NOT NULL, actor_id TEXT NOT NULL, handle TEXT NOT NULL, product_slug TEXT,
                label TEXT, title TEXT, text_excerpt TEXT, url TEXT NOT NULL, published_at TEXT,
                collected_at TEXT NOT NULL, views INTEGER, likes INTEGER, reposts INTEGER,
                replies INTEGER, quotes INTEGER, unreplied_comments_count INTEGER,
                PRIMARY KEY (platform, uri, snapshot_date)
            );
            CREATE TABLE IF NOT EXISTS monitoring_page_view_snapshots (
                platform TEXT NOT NULL, project_id TEXT NOT NULL, request_path TEXT NOT NULL,
                snapshot_date TEXT NOT NULL, project_slug TEXT NOT NULL, project_name TEXT NOT NULL, collected_at TEXT NOT NULL,
                window_day TEXT NOT NULL, window_7d_start TEXT NOT NULL, window_7d_end TEXT NOT NULL,
                pageviews_day INTEGER, visitors_day INTEGER, pageviews_7d INTEGER, visitors_7d INTEGER,
                PRIMARY KEY (platform, project_id, request_path, snapshot_date)
            );
            CREATE INDEX IF NOT EXISTS monitoring_bluesky_posts_by_actor
            ON monitoring_post_snapshots (platform, actor_id, uri);
            CREATE TABLE IF NOT EXISTS monitoring_tracked_paths (
                project_id TEXT NOT NULL, request_path TEXT NOT NULL,
                PRIMARY KEY (project_id, request_path)
            );
            CREATE TABLE IF NOT EXISTS monitoring_vercel_projects (
                project_id TEXT NOT NULL PRIMARY KEY,
                project_slug TEXT NOT NULL UNIQUE,
                project_name TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS monitoring_attention_items (
                id TEXT NOT NULL PRIMARY KEY, platform TEXT NOT NULL, post_url TEXT NOT NULL,
                kind TEXT NOT NULL CHECK (kind IN ('unreplied_comment', 'failed_publish', 'needs_approval')),
                summary TEXT NOT NULL, created_at TEXT NOT NULL, resolved_at TEXT
            );
            CREATE INDEX IF NOT EXISTS monitoring_open_attention
            ON monitoring_attention_items (platform, post_url, kind) WHERE resolved_at IS NULL;
            UPDATE monitoring_post_snapshots SET text_excerpt = NULL WHERE text_excerpt IS NOT NULL;",
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await
    }

    pub(super) async fn save_social(
        &self,
        account: &Account,
        posts: &[(Post, Option<Vec<String>>)],
    ) -> Result<(), sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO monitoring_account_snapshots
             (platform, actor_id, snapshot_date, handle, label, followers, posts_count, collected_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (platform, actor_id, snapshot_date) DO UPDATE SET
                 handle = excluded.handle, label = excluded.label, followers = excluded.followers,
                 posts_count = excluded.posts_count, collected_at = excluded.collected_at
             WHERE excluded.collected_at >= monitoring_account_snapshots.collected_at",
        )
        .bind(&account.platform)
        .bind(&account.actor_id)
        .bind(&account.snapshot_date)
        .bind(&account.handle)
        .bind(&account.label)
        .bind(account.followers)
        .bind(account.posts_count)
        .bind(&account.collected_at)
        .execute(&mut *tx)
        .await?;

        for (post, comments) in posts {
            let saved = sqlx::query(
                "INSERT INTO monitoring_post_snapshots
                 (platform, uri, snapshot_date, id, actor_id, handle, product_slug, label, title,
                  text_excerpt, url, published_at, collected_at, views, likes, reposts, replies,
                  quotes, unreplied_comments_count)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (platform, uri, snapshot_date) DO UPDATE SET
                     handle = excluded.handle, product_slug = excluded.product_slug,
                     label = excluded.label, title = excluded.title, text_excerpt = NULL,
                     url = excluded.url, published_at = excluded.published_at, collected_at = excluded.collected_at,
                     views = excluded.views, likes = excluded.likes, reposts = excluded.reposts,
                     replies = excluded.replies, quotes = excluded.quotes,
                     unreplied_comments_count = excluded.unreplied_comments_count
                 WHERE excluded.collected_at >= monitoring_post_snapshots.collected_at",
            )
            .bind(&post.platform)
            .bind(&post.uri)
            .bind(&post.snapshot_date)
            .bind(&post.id)
            .bind(&post.actor_id)
            .bind(&post.handle)
            .bind(&post.product_slug)
            .bind(&post.label)
            .bind(&post.title)
            .bind(&post.url)
            .bind(&post.published_at)
            .bind(&post.collected_at)
            .bind(post.views)
            .bind(post.likes)
            .bind(post.reposts)
            .bind(post.replies)
            .bind(post.quotes)
            .bind(post.unreplied_comments_count)
            .execute(&mut *tx)
            .await?;
            let Some(comments) = comments else {
                continue;
            };
            if saved.rows_affected() == 0 {
                continue;
            }
            let latest: String = sqlx::query_scalar(
                "SELECT max(snapshot_date) FROM monitoring_post_snapshots WHERE platform = ? AND uri = ?",
            )
            .bind(&post.platform)
            .bind(&post.uri)
            .fetch_one(&mut *tx)
            .await?;
            if latest != post.snapshot_date {
                continue;
            }
            let open: Vec<String> = sqlx::query_scalar(
                "SELECT id FROM monitoring_attention_items
                 WHERE platform = ? AND post_url = ? AND kind = 'unreplied_comment' AND resolved_at IS NULL",
            )
            .bind(&post.platform)
            .bind(&post.url)
            .fetch_all(&mut *tx)
            .await?;
            for id in open.iter().filter(|id| !comments.contains(id)) {
                sqlx::query("UPDATE monitoring_attention_items SET resolved_at = ? WHERE id = ?")
                    .bind(&post.collected_at)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            }
            for id in comments {
                sqlx::query(
                    "INSERT INTO monitoring_attention_items
                     (id, platform, post_url, kind, summary, created_at)
                     VALUES (?, ?, ?, 'unreplied_comment', 'A Bluesky comment is awaiting a reply.', ?)
                     ON CONFLICT (id) DO UPDATE SET resolved_at = NULL",
                )
                .bind(id)
                .bind(&post.platform)
                .bind(&post.url)
                .bind(&post.collected_at)
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await
    }

    pub(super) async fn save_page_views(&self, pages: &[PageView]) -> Result<(), sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        for page in pages {
            sqlx::query(
                "INSERT INTO monitoring_page_view_snapshots
                 (platform, project_id, request_path, snapshot_date, project_slug, project_name, collected_at,
                  window_day, window_7d_start, window_7d_end, pageviews_day, visitors_day,
                  pageviews_7d, visitors_7d)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (platform, project_id, request_path, snapshot_date) DO UPDATE SET
                     project_slug = excluded.project_slug, project_name = excluded.project_name, collected_at = excluded.collected_at,
                     window_day = excluded.window_day, window_7d_start = excluded.window_7d_start,
                     window_7d_end = excluded.window_7d_end, pageviews_day = excluded.pageviews_day,
                     visitors_day = excluded.visitors_day, pageviews_7d = excluded.pageviews_7d,
                     visitors_7d = excluded.visitors_7d
                 WHERE excluded.collected_at >= monitoring_page_view_snapshots.collected_at",
            )
            .bind(&page.platform)
            .bind(&page.project_id)
            .bind(&page.request_path)
            .bind(&page.snapshot_date)
            .bind(&page.project_slug)
            .bind(&page.project_name)
            .bind(&page.collected_at)
            .bind(&page.window_day)
            .bind(&page.window_7d_start)
            .bind(&page.window_7d_end)
            .bind(page.pageviews_day)
            .bind(page.visitors_day)
            .bind(page.pageviews_7d)
            .bind(page.visitors_7d)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await
    }

    pub(super) async fn vercel_paths(
        &self,
        project_id: &str,
        date: &str,
    ) -> Result<Vec<String>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT request_path FROM monitoring_tracked_paths WHERE project_id = ?1
             UNION
             SELECT request_path FROM monitoring_page_view_snapshots
             WHERE platform = 'vercel' AND project_id = ?1
               AND snapshot_date BETWEEN date(?2, '-7 days') AND ?2
               AND (pageviews_day IS NOT NULL OR pageviews_7d IS NOT NULL)",
        )
        .bind(project_id)
        .bind(date)
        .fetch_all(&self.pool)
        .await
    }

    pub(super) async fn explicit_vercel_paths(
        &self,
        project_id: &str,
    ) -> Result<Vec<String>, sqlx::Error> {
        sqlx::query_scalar("SELECT request_path FROM monitoring_tracked_paths WHERE project_id = ?")
            .bind(project_id)
            .fetch_all(&self.pool)
            .await
    }

    pub(super) async fn track_vercel_paths(
        &self,
        project_id: &str,
        paths: &[&str],
    ) -> Result<(), sqlx::Error> {
        if paths.is_empty() {
            return Ok(());
        }
        let mut tx = self.pool.begin().await?;
        for &path in paths {
            sqlx::query(
                "INSERT INTO monitoring_tracked_paths (project_id, request_path) VALUES (?, ?)
                 ON CONFLICT (project_id, request_path) DO NOTHING",
            )
            .bind(project_id)
            .bind(path)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await
    }

    pub(super) async fn register_vercel_project(
        &self,
        id: &str,
        name: &str,
        collected_at: &str,
    ) -> Result<String, sqlx::Error> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(slug) = sqlx::query_scalar(
            "UPDATE monitoring_vercel_projects
             SET project_name = CASE WHEN updated_at <= ? THEN ? ELSE project_name END,
                 updated_at = max(updated_at, ?)
             WHERE project_id = ? RETURNING project_slug",
        )
        .bind(collected_at)
        .bind(name)
        .bind(collected_at)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        {
            tx.commit().await?;
            return Ok(slug);
        }
        let name_slug = name.trim_start_matches(['-', '_', '.']);
        let base = if name_slug.is_empty() {
            "vercel"
        } else {
            name_slug
        };
        let tag = format!("{:x}", Sha256::digest(id.as_bytes()));
        let mut attempt = 0usize;
        loop {
            let suffix = match attempt {
                0 => String::new(),
                1 => format!("-{}", &tag[..8]),
                _ => format!("-{}-{attempt}", &tag[..8]),
            };
            let prefix: String = base.chars().take(64 - suffix.len()).collect();
            let slug = format!("{prefix}{suffix}");
            let inserted = sqlx::query(
                "INSERT INTO monitoring_vercel_projects (project_id, project_slug, project_name, updated_at)
                 VALUES (?, ?, ?, ?) ON CONFLICT (project_slug) DO NOTHING",
            )
            .bind(id)
            .bind(&slug)
            .bind(name)
            .bind(collected_at)
            .execute(&mut *tx)
            .await?;
            if inserted.rows_affected() == 1 {
                tx.commit().await?;
                return Ok(slug);
            }
            attempt += 1;
        }
    }

    pub(super) async fn bluesky_uris(
        &self,
        actor_id: &str,
        date: &str,
    ) -> Result<Vec<String>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT DISTINCT uri FROM monitoring_post_snapshots
             WHERE platform = 'bluesky' AND actor_id = ? AND snapshot_date <= ?",
        )
        .bind(actor_id)
        .bind(date)
        .fetch_all(&self.pool)
        .await
    }

    pub(crate) async fn summary(&self) -> Result<Summary, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        let accounts = sqlx::query(
            "SELECT s.*, b.snapshot_date AS baseline_date, s.followers - b.followers AS wow_followers
             FROM monitoring_account_snapshots s
             JOIN (
                 SELECT platform, actor_id, max(snapshot_date) AS snapshot_date
                 FROM monitoring_account_snapshots GROUP BY platform, actor_id
             ) latest USING (platform, actor_id, snapshot_date)
             LEFT JOIN monitoring_account_snapshots b ON b.platform = s.platform AND b.actor_id = s.actor_id
                 AND b.snapshot_date = (
                     SELECT max(snapshot_date) FROM monitoring_account_snapshots
                     WHERE platform = s.platform AND actor_id = s.actor_id
                     AND snapshot_date <= date(s.snapshot_date, '-7 days')
                 )
             ORDER BY s.platform, s.actor_id",
        )
        .try_map(compared::<Account, AccountWow>)
        .fetch_all(&mut *tx)
        .await?;
        let posts = sqlx::query(
            "SELECT s.*, b.snapshot_date AS baseline_date, s.likes - b.likes AS wow_likes,
                    s.reposts - b.reposts AS wow_reposts, s.replies - b.replies AS wow_replies,
                    s.quotes - b.quotes AS wow_quotes
             FROM monitoring_post_snapshots s
             JOIN (
                 SELECT platform, uri, max(snapshot_date) AS snapshot_date
                 FROM monitoring_post_snapshots GROUP BY platform, uri
             ) latest USING (platform, uri, snapshot_date)
             LEFT JOIN monitoring_post_snapshots b ON b.platform = s.platform AND b.uri = s.uri
                 AND b.snapshot_date = (
                     SELECT max(snapshot_date) FROM monitoring_post_snapshots
                     WHERE platform = s.platform AND uri = s.uri AND snapshot_date <= date(s.snapshot_date, '-7 days')
                 )
             ORDER BY s.published_at DESC, s.platform, s.uri",
        )
        .try_map(compared::<Post, PostWow>)
        .fetch_all(&mut *tx)
        .await?;
        let page_views = sqlx::query(
            "SELECT s.*, coalesce(project.project_slug, s.project_slug) AS stable_slug,
                    b.snapshot_date AS baseline_date, s.pageviews_day - b.pageviews_day AS wow_pageviews_day,
                    s.visitors_day - b.visitors_day AS wow_visitors_day, s.pageviews_7d - b.pageviews_7d AS wow_pageviews_7d,
                    s.visitors_7d - b.visitors_7d AS wow_visitors_7d
             FROM monitoring_page_view_snapshots s
             JOIN (
                 SELECT platform, project_id, request_path, max(snapshot_date) AS snapshot_date
                 FROM monitoring_page_view_snapshots GROUP BY platform, project_id, request_path
             ) latest USING (platform, project_id, request_path, snapshot_date)
             LEFT JOIN monitoring_vercel_projects project ON project.project_id = s.project_id
             LEFT JOIN monitoring_page_view_snapshots b ON b.platform = s.platform AND b.project_id = s.project_id
                 AND b.request_path = s.request_path AND b.snapshot_date = (
                     SELECT max(snapshot_date) FROM monitoring_page_view_snapshots
                     WHERE platform = s.platform AND project_id = s.project_id AND request_path = s.request_path
                     AND snapshot_date <= date(s.snapshot_date, '-7 days')
                 )
             ORDER BY s.platform, s.project_slug, s.request_path, s.project_id",
        )
        .try_map(compared::<PageView, PageViewWow>)
        .fetch_all(&mut *tx)
        .await?;
        let attention = sqlx::query_as(
            "SELECT id, platform, post_url, kind, summary, created_at FROM monitoring_attention_items
             WHERE resolved_at IS NULL ORDER BY created_at DESC, id",
        )
        .fetch_all(&mut *tx)
        .await?;
        // Vercel measures the previous complete UTC day. Bluesky counters
        // sum only the counters reported on the collector's UTC snapshot day.
        let daily_series = sqlx::query_as(
            "WITH daily AS (
                SELECT window_day AS date, sum(pageviews_day) AS blog_views,
                       NULL AS bluesky_interactions, NULL AS tracked_posts
                FROM monitoring_page_view_snapshots
                WHERE platform = 'vercel' AND window_day BETWEEN date('now', '-13 days') AND date('now')
                GROUP BY window_day
                UNION ALL
                SELECT snapshot_date AS date, NULL AS blog_views,
                       sum(CASE WHEN likes IS NOT NULL OR replies IS NOT NULL
                                      OR reposts IS NOT NULL OR quotes IS NOT NULL
                                THEN coalesce(likes, 0) + coalesce(replies, 0) + coalesce(reposts, 0) + coalesce(quotes, 0)
                           END) AS bluesky_interactions, count(*) AS tracked_posts
                FROM monitoring_post_snapshots
                WHERE platform = 'bluesky' AND snapshot_date BETWEEN date('now', '-13 days') AND date('now')
                GROUP BY snapshot_date
             )
             SELECT date, sum(blog_views) AS blog_views, sum(bluesky_interactions) AS bluesky_interactions,
                    sum(tracked_posts) AS tracked_posts
             FROM daily GROUP BY date ORDER BY date",
        )
        .fetch_all(&mut *tx)
        .await?;
        let campaign_rollup = crate::campaigns_track::rollup(&mut tx, None).await?;
        let publications = crate::campaigns_track::publications(&mut tx).await?;
        tx.commit().await?;

        let collected_at = accounts
            .iter()
            .map(|row| &row.snapshot.collected_at)
            .chain(posts.iter().map(|row| &row.snapshot.collected_at))
            .chain(page_views.iter().map(|row| &row.snapshot.collected_at))
            .max()
            .cloned();
        Ok(Summary {
            collected_at,
            accounts,
            posts,
            page_views,
            attention,
            daily_series,
            campaign_rollup: (campaign_rollup.total_campaigns > 0).then_some(campaign_rollup),
            publications,
        })
    }
}

fn compared<S, W>(row: SqliteRow) -> Result<Compared<S, W>, sqlx::Error>
where
    for<'r> S: FromRow<'r, SqliteRow>,
    for<'r> W: FromRow<'r, SqliteRow>,
{
    let snapshot = S::from_row(&row)?;
    let wow = row
        .try_get::<Option<String>, _>("baseline_date")?
        .map(|_| W::from_row(&row))
        .transpose()?;
    Ok(Compared { snapshot, wow })
}

#[cfg(test)]
mod tests {
    use super::PageView;

    #[tokio::test]
    async fn vercel_carries_only_explicit_paths_and_recent_non_null_pageviews() {
        let business = crate::BusinessStore::connect("sqlite::memory:")
            .await
            .unwrap();
        let store = business.monitoring_store();
        store
            .track_vercel_paths("project", &["/tracked"])
            .await
            .unwrap();
        let pages: Vec<_> = [
            ("/tracked", "2026-11-01", None, None),
            ("/stale-null", "2026-11-01", None, None),
            ("/stale-active", "2026-11-22", Some(1), None),
            ("/stale-active", "2026-11-29", None, None),
            ("/recent-null", "2026-11-29", None, None),
            ("/daily", "2026-11-23", Some(1), None),
            ("/weekly", "2026-11-29", None, Some(1)),
            ("/future", "2026-12-01", Some(1), None),
        ]
        .into_iter()
        .map(|(path, date, daily, weekly)| PageView {
            platform: "vercel".into(),
            project_id: "project".into(),
            project_slug: "project".into(),
            project_name: "project".into(),
            request_path: path.into(),
            snapshot_date: date.into(),
            collected_at: format!("{date}T10:00:00Z"),
            window_day: date.into(),
            window_7d_start: date.into(),
            window_7d_end: date.into(),
            pageviews_day: daily,
            visitors_day: None,
            pageviews_7d: weekly,
            visitors_7d: None,
        })
        .collect();
        store.save_page_views(&pages).await.unwrap();

        let mut paths = store.vercel_paths("project", "2026-11-30").await.unwrap();
        paths.sort_unstable();
        assert_eq!(paths, ["/daily", "/tracked", "/weekly"]);
        let paths = store.vercel_paths("project", "2027-01-01").await.unwrap();
        assert_eq!(paths, ["/tracked"]);
    }
}
