//! SQLite business store for a small workspace aggregate. Immutable business
//! revisions are inside it; this is not an event sourcing framework.
use crate::model::Workspace;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};
use std::{
    fs,
    io::{self, Write},
    path::Path,
    str::FromStr,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub(crate) const LOCAL_WORKSPACE_ID: &str = "local";

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("Database operation failed: {0}")]
    Database(#[from] sqlx::Error),
    #[error("Migration failed: {0}")]
    Migration(#[from] sqlx::migrate::MigrateError),
    #[error("Stored business data is invalid: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Workspace changed. Refresh before submitting again.")]
    StaleRevision,
    #[error("Credential store configuration is invalid")]
    CredentialConfiguration,
}
pub type Result<T> = std::result::Result<T, StorageError>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredArticle {
    pub id: String,
    pub title: String,
    pub summary: Option<String>,
    pub body_markdown: String,
    pub tags: Vec<String>,
    pub category: Option<String>,
    pub cover: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
pub struct StoredArticlePackage {
    pub attempt_id: String,
    pub article_id: String,
    pub platform: String,
    #[sqlx(try_from = "i64")]
    pub proposal_version: u32,
    pub package_digest: String,
    pub manifest_json: String,
    pub article_md: String,
    pub article_html: Option<String>,
    pub checklist_md: String,
    pub supervised_draft_json: Option<String>,
    pub created_at: String,
}

#[derive(Clone)]
pub struct BusinessStore {
    pool: SqlitePool,
}

impl BusinessStore {
    pub fn credential_database(&self) -> crate::credentials::Database {
        crate::credentials::Database::new(self.pool.clone())
    }

    pub fn monitoring_store(&self) -> crate::monitoring::MonitoringStore {
        crate::monitoring::MonitoringStore::new(self.pool.clone())
    }

    pub fn campaign_store(&self) -> crate::campaigns_track::CampaignStore {
        crate::campaigns_track::CampaignStore::new(self.pool.clone())
    }

    pub async fn connect(url: &str) -> Result<Self> {
        let options = SqliteConnectOptions::from_str(url)?
            .create_if_missing(true)
            .foreign_keys(true)
            .pragma("recursive_triggers", "ON")
            .journal_mode(SqliteJournalMode::Wal)
            .busy_timeout(Duration::from_secs(10));
        let pool = SqlitePoolOptions::new()
            .max_connections(if url.contains(":memory:") { 1 } else { 4 })
            .connect_with(options)
            .await?;
        sqlx::migrate!("./migrations/sqlite").run(&pool).await?;
        crate::credentials::Database::new(pool.clone())
            .validate_product()
            .await
            .map_err(|_| StorageError::CredentialConfiguration)?;
        sqlx::query("CREATE TABLE IF NOT EXISTS articles (id TEXT PRIMARY KEY, title TEXT NOT NULL, summary TEXT, body_markdown TEXT NOT NULL, tags_json TEXT NOT NULL DEFAULT '[]', category TEXT, cover TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL)")
            .execute(&pool).await?;
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS article_packages (
                attempt_id TEXT PRIMARY KEY,
                article_id TEXT NOT NULL,
                platform TEXT NOT NULL,
                proposal_version INTEGER NOT NULL,
                package_digest TEXT NOT NULL,
                manifest_json TEXT NOT NULL,
                article_md TEXT NOT NULL,
                article_html TEXT,
                checklist_md TEXT NOT NULL,
                supervised_draft_json TEXT,
                created_at TEXT NOT NULL
            )",
        )
        .execute(&pool)
        .await?;
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS idx_article_packages_article_platform
             ON article_packages (article_id, platform)",
        )
        .execute(&pool)
        .await?;
        let store = Self { pool };
        store.monitoring_store().migrate().await?;
        store.campaign_store().migrate_review().await?;
        Ok(store)
    }

    /// Open an existing SQLite workspace without migrations or write access.
    pub async fn connect_readonly(url: &str) -> Result<Self> {
        let options = SqliteConnectOptions::from_str(url)?
            .read_only(true)
            .foreign_keys(true)
            .pragma("recursive_triggers", "ON")
            .busy_timeout(Duration::from_secs(10));
        let pool = SqlitePoolOptions::new()
            .max_connections(if url.contains(":memory:") { 1 } else { 4 })
            .connect_with(options)
            .await?;
        Ok(Self { pool })
    }

    pub async fn load_workspace(&self, id: &str) -> Result<Workspace> {
        let initial = serde_json::to_string(&Workspace::empty(id))?;
        sqlx::query("INSERT INTO business_workspaces (workspace_id, revision, document) VALUES (?, 0, ?) ON CONFLICT(workspace_id) DO NOTHING")
            .bind(id).bind(initial).execute(&self.pool).await?;
        let document: String =
            sqlx::query_scalar("SELECT document FROM business_workspaces WHERE workspace_id = ?")
                .bind(id)
                .fetch_one(&self.pool)
                .await?;
        Ok(serde_json::from_str(&document)?)
    }

    pub async fn read_workspace(&self, id: &str) -> Result<Option<Workspace>> {
        let document = sqlx::query_scalar::<_, String>(
            "SELECT document FROM business_workspaces WHERE workspace_id = ?",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        document
            .map(|document| serde_json::from_str(&document).map_err(StorageError::from))
            .transpose()
    }

    pub async fn list_articles(&self) -> Result<Vec<StoredArticle>> {
        let rows = sqlx::query_as::<_, ArticleRow>(
            "SELECT id, title, summary, body_markdown, tags_json, category, cover, created_at, updated_at FROM articles ORDER BY updated_at DESC, id ASC",
        ).fetch_all(&self.pool).await?;
        rows.into_iter().map(article_from_row).collect()
    }

    pub async fn get_article(&self, id: &str) -> Result<Option<StoredArticle>> {
        let row = sqlx::query_as::<_, ArticleRow>(
            "SELECT id, title, summary, body_markdown, tags_json, category, cover, created_at, updated_at FROM articles WHERE id = ?",
        ).bind(id).fetch_optional(&self.pool).await?;
        row.map(article_from_row).transpose()
    }

    pub async fn create_article(&self, article: &StoredArticle) -> Result<()> {
        let tags = serde_json::to_string(&article.tags)?;
        sqlx::query("INSERT INTO articles (id, title, summary, body_markdown, tags_json, category, cover, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
            .bind(&article.id).bind(&article.title).bind(&article.summary).bind(&article.body_markdown).bind(tags).bind(&article.category).bind(&article.cover).bind(&article.created_at).bind(&article.updated_at).execute(&self.pool).await?;
        Ok(())
    }

    pub async fn update_article(&self, article: &StoredArticle) -> Result<bool> {
        let tags = serde_json::to_string(&article.tags)?;
        let result = sqlx::query("UPDATE articles SET title = ?, summary = ?, body_markdown = ?, tags_json = ?, category = ?, cover = ?, updated_at = ? WHERE id = ?")
            .bind(&article.title).bind(&article.summary).bind(&article.body_markdown).bind(tags).bind(&article.category).bind(&article.cover).bind(&article.updated_at).bind(&article.id).execute(&self.pool).await?;
        Ok(result.rows_affected() == 1)
    }

    pub async fn delete_article(&self, id: &str) -> Result<bool> {
        let result = sqlx::query("DELETE FROM articles WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() == 1)
    }

    pub async fn commit_workspace(&self, expected: i64, workspace: &Workspace) -> Result<()> {
        self.commit_workspace_with_article_packages(expected, workspace, &[])
            .await
    }

    pub async fn commit_workspace_with_article_packages(
        &self,
        expected: i64,
        workspace: &Workspace,
        packages: &[StoredArticlePackage],
    ) -> Result<()> {
        if workspace.revision != expected + 1 {
            return Err(StorageError::StaleRevision);
        }
        let document = serde_json::to_string(workspace)?;
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query("UPDATE business_workspaces SET revision = ?, document = ? WHERE workspace_id = ? AND revision = ?")
            .bind(workspace.revision).bind(&document).bind(&workspace.id).bind(expected)
            .execute(&mut *tx).await?;
        let rows_affected = if result.rows_affected() == 0 && expected == 0 && !packages.is_empty()
        {
            // Browser packaging can be the first write to a workspace.
            sqlx::query("INSERT INTO business_workspaces (workspace_id, revision, document) VALUES (?, ?, ?) ON CONFLICT(workspace_id) DO NOTHING")
                .bind(&workspace.id).bind(workspace.revision).bind(&document)
                .execute(&mut *tx).await?.rows_affected()
        } else {
            result.rows_affected()
        };
        if rows_affected != 1 {
            return Err(StorageError::StaleRevision);
        }
        for package in packages {
            sqlx::query(
                "INSERT OR REPLACE INTO article_packages
                 (attempt_id, article_id, platform, proposal_version, package_digest,
                  manifest_json, article_md, article_html, checklist_md, supervised_draft_json, created_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&package.attempt_id)
            .bind(&package.article_id)
            .bind(&package.platform)
            .bind(i64::from(package.proposal_version))
            .bind(&package.package_digest)
            .bind(&package.manifest_json)
            .bind(&package.article_md)
            .bind(&package.article_html)
            .bind(&package.checklist_md)
            .bind(&package.supervised_draft_json)
            .bind(&package.created_at)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn get_article_package_by_attempt(
        &self,
        attempt_id: &str,
    ) -> Result<Option<StoredArticlePackage>> {
        Ok(sqlx::query_as::<_, StoredArticlePackage>(
            "SELECT attempt_id, article_id, platform, proposal_version, package_digest,
                    manifest_json, article_md, article_html, checklist_md, supervised_draft_json, created_at
             FROM article_packages WHERE attempt_id = ?",
        )
        .bind(attempt_id)
        .fetch_optional(&self.pool)
        .await?)
    }

    pub async fn close(&self) {
        self.pool.close().await;
    }

    pub fn backend(&self) -> &'static str {
        "sqlite"
    }
}

type ArticleRow = (
    String,
    String,
    Option<String>,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
    String,
);

fn article_from_row(row: ArticleRow) -> Result<StoredArticle> {
    Ok(StoredArticle {
        id: row.0,
        title: row.1,
        summary: row.2,
        body_markdown: row.3,
        tags: serde_json::from_str(&row.4)?,
        category: row.5,
        cover: row.6,
        created_at: row.7,
        updated_at: row.8,
    })
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn put_content(data_dir: &Path, bytes: &[u8]) -> io::Result<String> {
    let digest = sha256(bytes);
    let directory = data_dir.join("files");
    fs::create_dir_all(&directory)?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary = directory.join(format!(".upload-{}-{nonce}", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    // An interrupted write cannot truncate already referenced content.
    let persist = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&temporary, directory.join(&digest)));
    if persist.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    persist.map(|()| digest)
}
