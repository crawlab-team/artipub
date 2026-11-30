use axum::{body::Body, http::Request};
use http_body_util::BodyExt;
use kirzner::{
    BusinessStore, marketing,
    model::{Brief, Command, DraftReviewChoice, ProposalInput},
    publish::{Article, Bundle, GenericAdapter},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::{Command as Process, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "kirzner-publish-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn source(dir: &Path, article: &str) -> PathBuf {
    let path = dir.join("fixture.md");
    fs::write(&path, article).unwrap();
    path
}

#[test]
fn imports_frontmatter_and_requires_a_title() {
    let dir = TestDirectory::new();
    for (input, tags) in [
        ("tags: guide", vec!["guide"]),
        (
            "tags: [guide, 'owner''s guide, part two']",
            vec!["guide", "owner's guide, part two"],
        ),
        ("tags:\n  - guide\n  - release", vec!["guide", "release"]),
    ] {
        let path = source(
            &dir.0,
            &format!(
                "---\ntitle: 'Guide: local'\nsummary: A guide\ncategory: Work\n{input}\n---\nBody\n"
            ),
        );
        let article = Article::read(&path).unwrap();
        assert_eq!(article.metadata().title, "Guide: local");
        assert_eq!(article.metadata().summary.as_deref(), Some("A guide"));
        assert_eq!(article.metadata().category.as_deref(), Some("Work"));
        assert_eq!(article.metadata().tags, tags);
        assert_eq!(article.markdown(), "Body\n");
    }
    for frontmatter in ["summary: Missing title", "title: ' '"] {
        let path = source(&dir.0, &format!("---\n{frontmatter}\n---\nBody"));
        assert!(Article::read(&path).is_err());
    }
}

#[test]
fn orders_images_and_writes_identical_bundles_in_separate_directories() {
    let first = TestDirectory::new();
    let second = TestDirectory::new();
    let markdown = concat!(
        "---\r\ntitle: Fixture\r\ntags: [a, b]\r\ncover: cover.JPG\r\n---\r\n",
        "![Second alphabetically](z.png) ![First alphabetically](<a space.webp> \"Title\")\r\n",
        "![Repeated](z.png)\r\n",
        "`![Code](missing.png)`\r\n```md\r\n![Fence](missing.png)\r\n```\r\n"
    );
    let fixture = |dir: &Path| {
        fs::write(dir.join("z.png"), b"source bytes").unwrap();
        fs::write(dir.join("a space.webp"), b"other source bytes").unwrap();
        fs::write(dir.join("cover.JPG"), b"cover bytes").unwrap();
        Article::read(&source(dir, markdown)).unwrap()
    };
    let article = fixture(&first.0);
    let copy = fixture(&second.0);
    assert_eq!(article.metadata(), copy.metadata());
    assert_eq!(
        article.metadata().source_sha256,
        format!("{:x}", Sha256::digest(markdown))
    );
    let a = Bundle::build(&article, &GenericAdapter).unwrap();
    let b = Bundle::build(&copy, &GenericAdapter).unwrap();
    assert_eq!(a.digest(), b.digest());
    let a_out = a.write(&first.0.join("out")).unwrap();
    let b_out = b.write(&second.0.join("out")).unwrap();
    assert_eq!(a.write(&first.0.join("out")).unwrap(), a_out);
    for file in [
        "article.md",
        "manifest.json",
        "checklist.md",
        "assets/002-z.png",
        "assets/003-a-space.webp",
        "assets/001-cover.jpg",
    ] {
        assert_eq!(
            fs::read(a_out.join(file)).unwrap(),
            fs::read(b_out.join(file)).unwrap()
        );
    }
    let rewritten = fs::read_to_string(a_out.join("article.md")).unwrap();
    assert!(!rewritten.contains('\r'));
    assert!(rewritten.contains("![First alphabetically](<assets/003-a-space.webp> \"Title\")"));
    assert_eq!(rewritten.matches("assets/002-z.png").count(), 2);
    assert!(rewritten.contains("```md\n![Fence](missing.png)\n```"));
    assert_eq!(
        fs::read(a_out.join("assets/002-z.png")).unwrap(),
        b"source bytes"
    );
    let manifest: Value =
        serde_json::from_slice(&fs::read(a_out.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["schema_version"], 1);
    assert_eq!(manifest["article_id"], article.metadata().id);
    assert_eq!(manifest["cover"], "assets/001-cover.jpg");
    assert_eq!(manifest["platform"], "generic");
    assert!(!a_out.join("supervised-draft.json").exists());
    assert_eq!(manifest["tags"], serde_json::json!(["a", "b"]));
    let checklist = fs::read_to_string(a_out.join("checklist.md")).unwrap();
    assert!(checklist.contains("- [ ] Record the live public URL with `kirzner publish record`."));
    assert!(checklist.contains("- Cover: assets/001-cover.jpg"));
    assert_eq!(manifest["assets"][1]["media_type"], "image/png");
    assert_eq!(manifest["assets"][1]["bytes"], 12);
    assert_eq!(manifest["assets"][1]["order"], 2);
    assert_eq!(
        manifest["assets"][1]["sha256"],
        format!("{:x}", Sha256::digest(b"source bytes"))
    );
    assert_eq!(
        manifest["normalized_body_sha256"],
        format!("{:x}", Sha256::digest(rewritten))
    );
    fs::write(a_out.join("article.md"), "local edit").unwrap();
    assert!(a.write(&first.0.join("out")).is_err());
    assert_eq!(
        fs::read_to_string(a_out.join("article.md")).unwrap(),
        "local edit"
    );
}

#[test]
fn rejects_nonlocal_missing_and_unsupported_images() {
    let dir = TestDirectory::new();
    for destination in [
        "../secret.png",
        "sub/../../secret.png",
        "%2e%2e/secret.png",
        "/absolute.png",
        "C:/absolute.png",
        "//example.com/image.png",
        "https://example.com/image.png",
        "http://example.com/image.png",
        "data:image/png;base64,abc",
        "missing.png",
        "notes.txt",
    ] {
        let input = format!("---\ntitle: Fixture\n---\n![x]({destination})");
        let path = source(&dir.0, &input);
        assert!(Article::read(&path).is_err(), "Accepted {destination}");
    }
    let path = source(&dir.0, "---\ntitle: Fixture\ncover: missing.png\n---\nBody");
    assert!(Article::read(&path).is_err());
}

#[cfg(unix)]
#[test]
fn rejects_an_existing_symlink_to_an_image_outside_the_article_directory() {
    let dir = TestDirectory::new();
    let other = TestDirectory::new();
    let target = other.0.join("secret.png");
    fs::write(&target, b"outside article directory").unwrap();
    std::os::unix::fs::symlink(target, dir.0.join("escape.png")).unwrap();
    let path = source(&dir.0, "---\ntitle: Fixture\n---\n![x](escape.png)");
    assert!(Article::read(&path).is_err());
}

struct Fixture {
    dir: TestDirectory,
    store: BusinessStore,
}

impl Fixture {
    async fn new() -> Self {
        let dir = TestDirectory::new();
        let sqlite = dir.0.join("kirzner.sqlite3");
        let store = BusinessStore::connect(&format!("sqlite://{}", sqlite.display()))
            .await
            .unwrap();
        let fixture = Self { dir, store };
        fixture
            .apply(Command::SaveBrief {
                brief: Brief {
                    product: "Fixture product".into(),
                    objective: "Test publication handoff".into(),
                    constraints: "Synthetic only".into(),
                    ..Brief::default()
                },
            })
            .await;
        fixture
            .apply(Command::CreateExperiment {
                opportunity_id: None,
                proposal: proposal("Draft one"),
            })
            .await;
        fixture
    }

    async fn apply(&self, command: Command) {
        let mut workspace = self.store.load_workspace("local").await.unwrap();
        let expected = workspace.revision;
        assert!(marketing::apply(&mut workspace, command).unwrap().changed);
        workspace.revision += 1;
        self.store
            .commit_workspace(expected, &workspace)
            .await
            .unwrap();
    }

    async fn decide(&self, version: u32, approved: bool) {
        self.apply(Command::DecideProposal {
            experiment_id: "experiment-1".into(),
            version,
            approved,
            reason: "Synthetic decision".into(),
        })
        .await;
    }

    fn cli(&self, args: &[&OsStr]) -> Output {
        Process::new(env!("CARGO_BIN_EXE_kirzner"))
            .env("KIRZNER_DATA_DIR", &self.dir.0)
            .args(args)
            .output()
            .unwrap()
    }

    fn status(&self, args: &[&str]) -> Output {
        self.cli(&args.iter().map(OsStr::new).collect::<Vec<_>>())
    }

    fn package(&self, version: &str, article: &OsStr, out: &Path) -> Output {
        self.package_for("generic", version, article, out)
    }

    fn package_for(&self, platform: &str, version: &str, article: &OsStr, out: &Path) -> Output {
        self.cli(&[
            OsStr::new("publish"),
            OsStr::new("package"),
            OsStr::new("--experiment"),
            OsStr::new("experiment-1"),
            OsStr::new("--version"),
            OsStr::new(version),
            OsStr::new("--article"),
            article,
            OsStr::new("--platform"),
            OsStr::new(platform),
            OsStr::new("--out"),
            out.as_os_str(),
        ])
    }

    fn video_package(&self, video: &Path, out: &Path, extra: &[&OsStr]) -> Output {
        let mut args = vec![
            OsStr::new("publish"),
            OsStr::new("video-package"),
            OsStr::new("--experiment"),
            OsStr::new("experiment-1"),
            OsStr::new("--version"),
            OsStr::new("1"),
            OsStr::new("--platform"),
            OsStr::new("wechat_channels"),
            OsStr::new("--video"),
            video.as_os_str(),
            OsStr::new("--out"),
            out.as_os_str(),
        ];
        args.extend_from_slice(extra);
        self.cli(&args)
    }

    fn record(&self, version: &str, digest: &str, url: &str) -> Output {
        let args = [
            "publish",
            "record",
            "--experiment",
            "experiment-1",
            "--version",
            version,
            "--package-digest",
            digest,
            "--url",
            url,
        ];
        self.cli(&args.map(OsStr::new))
    }

    fn prepare_draft(&self, attempt: &str, version: &str, digest: &str) -> Output {
        let args = [
            "publish",
            "prepare",
            "--attempt",
            attempt,
            "--version",
            version,
            "--package-digest",
            digest,
            "--overwrite-check",
            "empty",
            "--evidence-kind",
            "synthetic",
            "--evidence",
            "Synthetic visible-editor fixture",
        ];
        self.cli(&args.map(OsStr::new))
    }

    fn verify_draft_with_url(
        &self,
        attempt: &str,
        version: &str,
        digest: &str,
        draft_url: Option<&str>,
    ) -> Output {
        let mut args = vec![
            "publish",
            "verify-draft",
            "--attempt",
            attempt,
            "--version",
            version,
            "--package-digest",
            digest,
            "--draft-id",
            "draft-synthetic-1",
            "--readback-digest",
            digest,
            "--evidence-kind",
            "synthetic",
        ];
        if let Some(url) = draft_url {
            let index = args.len() - 2;
            args.splice(index..index, ["--draft-url", url]);
        }
        self.cli(&args.iter().map(OsStr::new).collect::<Vec<_>>())
    }

    fn verify_draft(&self, attempt: &str, version: &str, digest: &str) -> Output {
        self.verify_draft_with_url(attempt, version, digest, None)
    }

    fn unknown_draft(&self, attempt: &str, version: &str, digest: &str) -> Output {
        let args = [
            "publish",
            "unknown",
            "--attempt",
            attempt,
            "--version",
            version,
            "--package-digest",
            digest,
            "--evidence-kind",
            "synthetic",
            "--reason",
            "Synthetic ambiguous save result",
        ];
        self.cli(&args.map(OsStr::new))
    }

    fn reconcile_draft(&self, attempt: &str) -> Output {
        let args = [
            "publish",
            "reconcile-draft",
            "--attempt",
            attempt,
            "--evidence-kind",
            "synthetic",
            "--note",
            "Synthetic operator reconciled the outcome",
            "--readback-evidence",
            "Read-back matched the prepared package digest",
        ];
        self.cli(&args.map(OsStr::new))
    }
}

async fn assert_cli_status(fixture: &Fixture, expected: &str, attempt_id: &str) -> Value {
    let before = fixture.store.load_workspace("local").await.unwrap();
    let output = fixture.status(&["publish", "status", "--json"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["attempts"][0]["state"], expected);
    assert_eq!(value["attempts"][0]["attempt_id"], attempt_id);
    let after = fixture.store.load_workspace("local").await.unwrap();
    assert_eq!(after, before);
    value
}

const SYNTHETIC_MP4_FTYP: &[u8] = b"\0\0\0\x10ftypisom\0\0\0\0";
const SYNTHETIC_MOV_FTYP: &[u8] = b"\0\0\0\x10ftypqt  \0\0\0\0";
const SYNTHETIC_PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

#[tokio::test]
async fn wechat_channels_video_package_and_supervised_draft_lifecycle() {
    let fixture = Fixture::new().await;
    fixture.decide(1, true).await;
    let video = fixture.dir.0.join("synthetic.MP4");
    let mut video_bytes = vec![0x5a; 65_537];
    video_bytes[..SYNTHETIC_MP4_FTYP.len()].copy_from_slice(SYNTHETIC_MP4_FTYP);
    fs::write(&video, &video_bytes).unwrap();
    let cover = fixture.dir.0.join("synthetic.PNG");
    fs::write(&cover, SYNTHETIC_PNG).unwrap();
    let args = [
        OsStr::new("--title"),
        OsStr::new("Synthetic walkthrough"),
        OsStr::new("--description"),
        OsStr::new("Synthetic video metadata"),
        OsStr::new("--tags"),
        OsStr::new(" demo,  walkthrough "),
        OsStr::new("--cover"),
        cover.as_os_str(),
    ];
    let out = fixture.dir.0.join("video packages");
    let fields = stdout(fixture.video_package(&video, &out, &args));
    let mut fields = fields.trim().splitn(3, ' ');
    let attempt_id = fields.next().unwrap();
    let digest = fields.next().unwrap();
    let package = Path::new(fields.next().unwrap());
    let video_sha256 = format!("{:x}", Sha256::digest(&video_bytes));
    let video_id = format!("video-{video_sha256}");
    assert_eq!(package, out.join(&video_id).join("wechat_channels"));
    let manifest: Value =
        serde_json::from_slice(&fs::read(package.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(
        manifest,
        serde_json::json!({
            "content_kind": "video",
            "platform": "wechat_channels",
            "video_id": video_id,
            "title": "Synthetic walkthrough",
            "description": "Synthetic video metadata",
            "tags": ["demo", "walkthrough"],
            "video": {
                "file_name": "synthetic.MP4",
                "size_bytes": video_bytes.len(),
                "sha256": video_sha256,
                "extension": "mp4"
            },
            "cover": "assets/001-cover.png",
            "proposal_version": 1
        })
    );
    assert_eq!(
        fs::read(package.join("assets/001-cover.png")).unwrap(),
        SYNTHETIC_PNG
    );
    assert_eq!(fs::read_dir(package).unwrap().count(), 4);
    assert_eq!(fs::read_dir(package.join("assets")).unwrap().count(), 1);
    let contract: Value =
        serde_json::from_slice(&fs::read(package.join("supervised-draft.json")).unwrap()).unwrap();
    assert_eq!(contract["content_kind"], "video");
    assert_eq!(contract["explicit_draft_action"], true);
    assert_eq!(contract["auto_submit"], false);
    assert_eq!(contract["scheduling_supported"], false);
    assert_eq!(contract["confirmed_public_requires_operator"], true);
    assert_eq!(contract["package_digest"], digest);
    assert_eq!(contract["expected_title"], "Synthetic walkthrough");
    assert_eq!(
        contract["editor_url"],
        "https://channels.weixin.qq.com/platform/post/create"
    );
    let checklist = fs::read_to_string(package.join("checklist.md")).unwrap();
    for phrase in [
        "kirzner publish prepare",
        "kirzner publish verify-draft",
        "kirzner publish unknown",
        "kirzner publish record",
        "populated_conflict",
        "prepared_in_editor",
        "confirmed_public",
        "Save Draft",
        "Live persistence is unverified",
    ] {
        assert!(checklist.contains(phrase), "{phrase}");
    }

    let before = fixture.store.load_workspace("local").await.unwrap();
    assert!(before.articles.is_empty());
    let repeated = stdout(fixture.video_package(&video, &out, &args));
    assert_eq!(
        repeated.trim(),
        format!("{attempt_id} {digest} {}", package.display())
    );
    let second_out = fixture.dir.0.join("other");
    let repeated = stdout(fixture.video_package(&video, &second_out, &args));
    let second = second_out.join(&video_id).join("wechat_channels");
    assert_eq!(
        repeated.trim(),
        format!("{attempt_id} {digest} {}", second.display())
    );
    for file in [
        "manifest.json",
        "checklist.md",
        "supervised-draft.json",
        "assets/001-cover.png",
    ] {
        assert_eq!(
            fs::read(package.join(file)).unwrap(),
            fs::read(second.join(file)).unwrap()
        );
    }
    assert_eq!(fixture.store.load_workspace("local").await.unwrap(), before);

    let public_url = "https://example.com/synthetic-published-video";
    assert_video_package_error(
        fixture.record("1", digest, public_url),
        "requires a verified_draft",
    );
    stdout(fixture.prepare_draft(attempt_id, "1", digest));
    assert_cli_status(&fixture, "prepared_in_editor", attempt_id).await;

    let app = kirzner::router(
        kirzner::AppState::new(fixture.store.clone(), fixture.dir.0.clone()),
        fixture.dir.0.join("frontend"),
    );
    let record_http = || {
        tower::ServiceExt::oneshot(
            app.clone(),
            Request::builder()
                .method("POST")
                .uri("/api/publish/record")
                .header("Host", "127.0.0.1:4317")
                .header("Content-Type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "experiment_id": "experiment-1",
                        "version": 1,
                        "package_digest": digest,
                        "url": public_url,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
    };
    let prepared = fixture.store.load_workspace("local").await.unwrap();
    let response = record_http().await.unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::CONFLICT);
    assert_eq!(
        fixture.store.load_workspace("local").await.unwrap(),
        prepared
    );

    stdout(fixture.verify_draft(attempt_id, "1", digest));
    assert_cli_status(&fixture, "verified_draft", attempt_id).await;
    let verified = fixture.store.load_workspace("local").await.unwrap();
    assert!(verified.experiments[0].actions.is_empty());
    let response = record_http().await.unwrap();
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    stdout(fixture.record("1", digest, public_url));
    let status = assert_cli_status(&fixture, "confirmed_public", attempt_id).await;
    let item = &status["attempts"][0];
    assert_eq!(item["platform"], "wechat_channels");
    assert_eq!(item["video_id"], video_id);
    assert!(item["article_id"].is_null());
    assert_eq!(item["package_digest"], digest);
    assert_eq!(item["public_url"], public_url);

    let response = tower::ServiceExt::oneshot(
        app,
        Request::builder()
            .uri("/api/publish/status?platform=wechat_channels")
            .header("Host", "127.0.0.1:4317")
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    assert!(response.status().is_success());
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let status: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(status["items"], serde_json::json!([item]));
}

fn assert_video_package_error(output: Output, expected: &str) {
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains(expected), "{error}");
}

#[tokio::test]
async fn video_packaging_requires_approval_valid_media_and_a_resolved_draft() {
    let fixture = Fixture::new().await;
    let video = fixture.dir.0.join("synthetic.MOV");
    let unsupported = fixture.dir.0.join("synthetic.avi");
    let empty = fixture.dir.0.join("empty.mp4");
    fs::write(&video, SYNTHETIC_MOV_FTYP).unwrap();
    fs::write(&unsupported, b"synthetic video").unwrap();
    fs::write(&empty, []).unwrap();
    let out = fixture.dir.0.join("out");
    let required = ["--title", "Synthetic"].map(OsStr::new);
    assert_video_package_error(
        fixture.video_package(&video, &out, &required),
        "no current founder approval",
    );

    fixture.decide(1, true).await;
    let before_invalid = fixture.store.load_workspace("local").await.unwrap();
    let article = source(&fixture.dir.0, "---\ntitle: Synthetic\n---\nBody\n");
    assert_video_package_error(
        fixture.package_for("wechat_channels", "1", article.as_os_str(), &out),
        "is video-only; use `kirzner publish video-package`",
    );
    assert_video_package_error(
        fixture.video_package(&unsupported, &out, &required),
        "Unsupported file extension",
    );
    assert_video_package_error(
        fixture.video_package(&empty, &out, &required),
        "Expected a non-empty regular file",
    );
    let fake_video = fixture.dir.0.join("fake.mp4");
    for bytes in [
        &b"plain text masquerading as video"[..],
        b"\0\0\0\x20ftypisom\0\0\0\0",
        b"\0\0\0\0ftypisom\0\0\0\0",
    ] {
        fs::write(&fake_video, bytes).unwrap();
        assert_video_package_error(
            fixture.video_package(&fake_video, &out, &required),
            "valid MP4 or MOV ftyp box",
        );
    }
    let oversized_video = fixture.dir.0.join("oversized.mp4");
    fs::write(&oversized_video, SYNTHETIC_MP4_FTYP).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&oversized_video)
        .unwrap()
        .set_len(2 * 1024 * 1024 * 1024 + 1)
        .unwrap();
    assert_video_package_error(
        fixture.video_package(&oversized_video, &out, &required),
        "Video may be at most 2 GiB",
    );
    assert_video_package_error(
        fixture.video_package(&video, &out, &["--title", " "].map(OsStr::new)),
        "Video title must have 1 to 100",
    );
    assert_video_package_error(
        fixture.video_package(
            &video,
            &out,
            &["--title", "Synthetic", "--tags", "demo, "].map(OsStr::new),
        ),
        "at most 10 non-empty tags",
    );
    let oversized_cover = fixture.dir.0.join("oversized.png");
    fs::File::create(&oversized_cover)
        .unwrap()
        .set_len(10 * 1024 * 1024 + 1)
        .unwrap();
    assert_video_package_error(
        fixture.video_package(
            &video,
            &out,
            &[
                required[0],
                required[1],
                OsStr::new("--cover"),
                oversized_cover.as_os_str(),
            ],
        ),
        "Cover image may be at most 10 MiB",
    );
    let fake_cover = fixture.dir.0.join("fake.png");
    fs::write(&fake_cover, b"plain text masquerading as a cover").unwrap();
    assert_video_package_error(
        fixture.video_package(
            &video,
            &out,
            &[
                required[0],
                required[1],
                OsStr::new("--cover"),
                fake_cover.as_os_str(),
            ],
        ),
        "Cover image signature does not match .png",
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let cover = fixture.dir.0.join("synthetic.png");
        fs::write(&cover, SYNTHETIC_PNG).unwrap();
        let video_link = fixture.dir.0.join("link.mp4");
        let cover_link = fixture.dir.0.join("link.png");
        symlink(&video, &video_link).unwrap();
        symlink(&cover, &cover_link).unwrap();
        assert_video_package_error(
            fixture.video_package(&video_link, &out, &required),
            "Expected a regular file without a symlink",
        );
        assert_video_package_error(
            fixture.video_package(
                &video,
                &out,
                &[
                    required[0],
                    required[1],
                    OsStr::new("--cover"),
                    cover_link.as_os_str(),
                ],
            ),
            "Expected a regular file without a symlink",
        );
    }
    assert!(!out.exists());
    assert_eq!(
        fixture.store.load_workspace("local").await.unwrap(),
        before_invalid
    );
    assert!(!fixture.dir.0.join("files").exists());

    let fields = stdout(fixture.video_package(&video, &out, &required));
    let mut fields = fields.trim().splitn(3, ' ');
    let attempt_id = fields.next().unwrap();
    let digest = fields.next().unwrap();
    let package = Path::new(fields.next().unwrap());
    let manifest: Value =
        serde_json::from_slice(&fs::read(package.join("manifest.json")).unwrap()).unwrap();
    assert!(manifest["cover"].is_null());
    assert!(manifest["description"].is_null());
    assert_eq!(manifest["tags"], serde_json::json!([]));
    assert_eq!(manifest["video"]["extension"], "mov");
    stdout(fixture.unknown_draft(attempt_id, "1", digest));
    let status = assert_cli_status(&fixture, "unknown", attempt_id).await;
    assert_eq!(status["attempts"][0]["unresolved_unknown"], true);
    assert_video_package_error(fixture.video_package(&video, &out, &required), "unknown");
}

#[tokio::test]
async fn publish_status_is_read_only_and_tracks_the_handoff_lifecycle() {
    let fixture = Fixture::new().await;
    fixture.decide(1, true).await;

    let before_empty = fixture.store.load_workspace("local").await.unwrap();
    let empty = fixture.status(&["publish", "status"]);
    assert!(empty.status.success());
    assert_eq!(stdout(empty).trim(), "No publish packages found.");
    assert_eq!(
        fixture
            .store
            .load_workspace("local")
            .await
            .unwrap()
            .revision,
        before_empty.revision
    );

    let article = source(&fixture.dir.0, "---\ntitle: Status fixture\n---\nBody\n");
    let output = fixture.package_for(
        "zhihu",
        "1",
        article.as_os_str(),
        &fixture.dir.0.join("out"),
    );
    let fields = stdout(output)
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let (attempt_id, digest) = (&fields[0], &fields[1]);

    let packaged = assert_cli_status(&fixture, "packaged", attempt_id).await;
    assert_eq!(packaged["attempts"][0]["event_count"], 0);
    assert_eq!(packaged["attempts"][0]["stale"], false);
    let plain = fixture.status(&[
        "publish",
        "status",
        "--experiment",
        "experiment-1",
        "--attempt",
        attempt_id,
    ]);
    assert!(plain.status.success());
    assert!(String::from_utf8_lossy(&plain.stdout).contains("state=packaged"));
    assert!(
        fixture
            .status(&["publish", "status", "--unexpected"])
            .status
            .code()
            .is_some_and(|code| code != 0)
    );
    assert!(
        fixture
            .status(&["publish", "status", "--attempt", "missing"])
            .status
            .success()
    );
    let filtered: Value = serde_json::from_slice(
        &fixture
            .status(&[
                "publish",
                "status",
                "--experiment",
                "experiment-1",
                "--json",
            ])
            .stdout,
    )
    .unwrap();
    assert_eq!(filtered["attempts"].as_array().unwrap().len(), 1);

    stdout(fixture.prepare_draft(attempt_id, "1", digest));
    let prepared = assert_cli_status(&fixture, "prepared_in_editor", attempt_id).await;
    assert_eq!(prepared["attempts"][0]["event_count"], 1);
    stdout(fixture.unknown_draft(attempt_id, "1", digest));
    let unknown = assert_cli_status(&fixture, "unknown", attempt_id).await;
    assert_eq!(unknown["attempts"][0]["unresolved_unknown"], true);
    stdout(fixture.reconcile_draft(attempt_id));
    let reconciled = assert_cli_status(&fixture, "reconciled", attempt_id).await;
    assert_eq!(reconciled["attempts"][0]["unresolved_unknown"], false);
    stdout(fixture.prepare_draft(attempt_id, "1", digest));
    assert_cli_status(&fixture, "prepared_in_editor", attempt_id).await;
    stdout(fixture.verify_draft_with_url(
        attempt_id,
        "1",
        digest,
        Some("https://example.com/draft"),
    ));
    let verified = assert_cli_status(&fixture, "verified_draft", attempt_id).await;
    assert_eq!(verified["attempts"][0]["draft_id"], "draft-synthetic-1");
    assert_eq!(
        verified["attempts"][0]["draft_url"],
        "https://example.com/draft"
    );
    stdout(fixture.record("1", digest, "https://example.com/public"));
    let confirmed = assert_cli_status(&fixture, "confirmed_public", attempt_id).await;
    assert_eq!(
        confirmed["attempts"][0]["public_url"],
        "https://example.com/public"
    );

    fixture
        .apply(Command::ReviseProposal {
            experiment_id: "experiment-1".into(),
            proposal: proposal("Revision after package publication"),
        })
        .await;
    let stale = assert_cli_status(&fixture, "confirmed_public", attempt_id).await;
    assert_eq!(stale["attempts"][0]["current_proposal_version"], 2);
    assert_eq!(stale["attempts"][0]["stale"], true);
}

fn proposal(action: &str) -> ProposalInput {
    ProposalInput {
        audience: "Synthetic audience".into(),
        action: action.into(),
        expected_deliverables: "Local article package".into(),
        observation_window: "One week".into(),
        success_criteria: "A founder records publication".into(),
        failure_criteria: "The founder declines publication".into(),
        inconclusive_criteria: "No evidence".into(),
        resource_limits: "No spend".into(),
        authorization_scope: "Founder publishes manually".into(),
    }
}

fn stdout(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[tokio::test]
async fn cli_packages_only_approved_current_versions_and_records_matching_urls() {
    let fixture = Fixture::new().await;
    let source = source(
        &fixture.dir.0,
        "---\ntitle: Fixture\n---\nArticle body\n![Fixture](feature.png)\n",
    );
    let image = fixture.dir.0.join("feature.png");
    fs::write(&image, b"synthetic asset").unwrap();
    let out = fixture.dir.0.join("out");
    assert!(
        !fixture
            .package("1", source.as_os_str(), &out)
            .status
            .success()
    );
    assert!(!out.exists());
    fixture.decide(1, true).await;
    fixture.decide(1, false).await;
    assert!(
        !fixture
            .package("1", source.as_os_str(), &out)
            .status
            .success()
    );
    fixture.decide(1, true).await;
    fixture
        .apply(Command::ReviseProposal {
            experiment_id: "experiment-1".into(),
            proposal: proposal("Draft two"),
        })
        .await;
    assert!(
        !fixture
            .package("1", source.as_os_str(), &out)
            .status
            .success()
    );
    assert!(!out.exists());
    fixture.decide(2, true).await;
    let imported = stdout(fixture.cli(&[
        OsStr::new("article"),
        OsStr::new("import"),
        source.as_os_str(),
    ]));
    let article_id = imported.split_whitespace().next().unwrap();
    let packaged = stdout(fixture.package("2", source.as_os_str(), &out));
    let mut fields = packaged.split_whitespace();
    let attempt_id = fields.next().unwrap();
    let digest = fields.next().unwrap();
    let workspace = fixture.store.load_workspace("local").await.unwrap();
    assert_eq!(workspace.articles.len(), 1);
    assert_eq!(workspace.articles[0].id, article_id);
    assert!(workspace.experiments[0].actions.is_empty());
    assert_eq!(workspace.attempts.len(), 1);
    let attempt = &workspace.attempts[0];
    assert_eq!(attempt.kind, "publish_package");
    assert_eq!(attempt.id, attempt_id);
    assert_eq!(attempt.proposal_version, Some(2));
    assert_eq!(
        attempt.snapshot["proposal"]["content"]["action"],
        "Draft two"
    );
    assert_eq!(attempt.publish_package.as_ref().unwrap().digest, digest);
    assert!(attempt.returns.is_empty());
    let stored = fs::read(fixture.dir.0.join("files").join(digest)).unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(stored)), digest);
    fs::remove_file(source).unwrap();
    fs::remove_file(image).unwrap();
    let retry = stdout(fixture.package("2", OsStr::new(article_id), &out));
    assert_eq!(retry, packaged);
    assert_eq!(
        fixture.store.load_workspace("local").await.unwrap(),
        workspace
    );
    for url in [
        "http://example.com/article",
        "https:///article",
        "https://",
        "https://example.com:bad/article",
        "https://example.com/a b",
        "https://user@example.com/article",
        "https://example.com/%xy",
    ] {
        assert!(
            !fixture.record("2", digest, url).status.success(),
            "Accepted {url}"
        );
    }
    let url = "https://example.com:443/article?x=1#body";
    assert!(!fixture.record("1", digest, url).status.success());
    assert!(!fixture.record("2", &"0".repeat(64), url).status.success());
    assert_eq!(
        fixture.store.load_workspace("local").await.unwrap(),
        workspace
    );
    let recorded = stdout(fixture.record("2", digest, url));
    assert_eq!(recorded, format!("action-1 {url}\n"));
    assert_eq!(stdout(fixture.record("2", digest, url)), recorded);
    assert!(
        !fixture
            .record("2", digest, "https://example.com/different")
            .status
            .success()
    );
    let workspace = fixture.store.load_workspace("local").await.unwrap();
    assert_eq!(workspace.experiments[0].actions.len(), 1);
    let action = &workspace.experiments[0].actions[0];
    assert_eq!(action.version, 2);
    assert_eq!(action.reference, url);
    assert_eq!(action.publish_attempt_id.as_deref(), Some(attempt_id));
    assert!(action.note.contains(digest));
    assert!(workspace.experiments[0].observations.is_empty());
}

#[tokio::test]
async fn supervised_draft_lifecycle_is_append_only_and_never_records_publication() {
    let fixture = Fixture::new().await;
    fixture.decide(1, true).await;
    let source = source(&fixture.dir.0, "---\ntitle: Draft\n---\nSynthetic body\n");
    let output = fixture.package_for("zhihu", "1", source.as_os_str(), &fixture.dir.0.join("out"));
    let mut fields = stdout(output)
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let digest = fields.remove(1);
    let attempt_id = fields.remove(0);

    stdout(fixture.prepare_draft(&attempt_id, "1", &digest));
    let prepared = fixture.store.load_workspace("local").await.unwrap();
    assert!(prepared.experiments[0].actions.is_empty());
    assert_eq!(prepared.attempts[0].supervised_draft_history.len(), 1);
    assert_eq!(
        prepared.attempts[0].supervised_draft_history[0].state,
        kirzner::model::SupervisedDraftState::PreparedInEditor
    );
    stdout(fixture.verify_draft(&attempt_id, "1", &digest));
    assert!(
        fixture
            .verify_draft(&attempt_id, "1", &digest)
            .status
            .success()
    );
    let verified = fixture.store.load_workspace("local").await.unwrap();
    assert_eq!(verified.attempts[0].supervised_draft_history.len(), 2);
    assert!(verified.experiments[0].actions.is_empty());
    assert_eq!(
        verified.attempts[0].supervised_draft_history[1]
            .draft_id
            .as_deref(),
        Some("draft-synthetic-1")
    );
    assert_eq!(
        verified.attempts[0].supervised_draft_history[1]
            .readback_evidence
            .as_deref(),
        Some(digest.as_str())
    );
    let mut already_verified = verified.clone();
    assert!(matches!(
        marketing::apply(
            &mut already_verified,
            Command::UnknownDraft {
                attempt_id: attempt_id.clone(),
                version: 1,
                package_digest: digest.clone(),
                evidence_kind: kirzner::model::DraftEvidenceKind::Synthetic,
                reason: "Synthetic second outcome".into(),
            }
        ),
        Err(kirzner::model::BusinessError::Conflict(_))
    ));

    let mut legacy = serde_json::to_value(&verified).unwrap();
    legacy["attempts"][0]
        .as_object_mut()
        .unwrap()
        .remove("supervised_draft_history");
    let legacy: kirzner::model::Workspace = serde_json::from_value(legacy).unwrap();
    assert!(legacy.attempts[0].supervised_draft_history.is_empty());

    let url = "https://example.com/published-draft";
    stdout(fixture.record("1", &digest, url));
    let published = fixture.store.load_workspace("local").await.unwrap();
    assert_eq!(published.attempts[0].supervised_draft_history.len(), 2);
    assert_eq!(published.experiments[0].actions.len(), 1);
    assert_eq!(published.experiments[0].actions[0].reference, url);
}

#[tokio::test]
async fn every_supervised_platform_completes_the_separate_draft_lifecycle() {
    for platform in [
        "zhihu",
        "wechat_oa",
        "juejin",
        "csdn",
        "segmentfault",
        "cnblogs",
        "jianshu",
        "oschina",
    ] {
        let fixture = Fixture::new().await;
        fixture.decide(1, true).await;
        let article = source(&fixture.dir.0, "---\ntitle: Draft\n---\nSynthetic body\n");
        let output = fixture.package_for(
            platform,
            "1",
            article.as_os_str(),
            &fixture.dir.0.join("out"),
        );
        let fields = stdout(output);
        let mut fields = fields.split_whitespace().map(str::to_owned);
        let attempt_id = fields.next().unwrap();
        let digest = fields.next().unwrap();
        stdout(fixture.prepare_draft(&attempt_id, "1", &digest));
        assert_cli_status(&fixture, "prepared_in_editor", &attempt_id).await;
        stdout(fixture.verify_draft(&attempt_id, "1", &digest));
        assert_cli_status(&fixture, "verified_draft", &attempt_id).await;
        assert!(
            fixture
                .store
                .load_workspace("local")
                .await
                .unwrap()
                .experiments[0]
                .actions
                .is_empty()
        );
        let live_url = "https://example.com/synthetic-published-article";
        stdout(fixture.record("1", &digest, live_url));
        assert_cli_status(&fixture, "confirmed_public", &attempt_id).await;
        let published = fixture.store.load_workspace("local").await.unwrap();
        assert_eq!(published.experiments[0].actions[0].reference, live_url);
    }
}

#[tokio::test]
async fn supervised_draft_refusal_version_binding_and_unknown_reconciliation() {
    let fixture = Fixture::new().await;
    fixture.decide(1, true).await;
    let source = source(&fixture.dir.0, "---\ntitle: Draft\n---\nSynthetic body\n");
    let output = fixture.package_for("zhihu", "1", source.as_os_str(), &fixture.dir.0.join("out"));
    let fields = stdout(output)
        .split_whitespace()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let attempt_id = &fields[0];
    let digest = &fields[1];

    let before = fixture.store.load_workspace("local").await.unwrap();
    let mut refused = before.clone();
    let result = marketing::apply(
        &mut refused,
        Command::PrepareDraft {
            attempt_id: attempt_id.clone(),
            version: 1,
            package_digest: digest.clone(),
            evidence_kind: kirzner::model::DraftEvidenceKind::Synthetic,
            overwrite_check: kirzner::model::OverwriteCheck::PopulatedConflict,
            evidence: "Synthetic conflicting editor content".into(),
        },
    );
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("Refusing to overwrite")
    );
    assert_eq!(refused, before);

    stdout(fixture.prepare_draft(attempt_id, "1", digest));
    stdout(fixture.unknown_draft(attempt_id, "1", digest));
    let blocked = fixture.prepare_draft(attempt_id, "1", digest);
    assert!(!blocked.status.success());
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("Reconcile the unknown"));
    stdout(fixture.reconcile_draft(attempt_id));
    stdout(fixture.prepare_draft(attempt_id, "1", digest));

    fixture
        .apply(Command::ReviseProposal {
            experiment_id: "experiment-1".into(),
            proposal: proposal("Revised after draft preparation"),
        })
        .await;
    fixture.decide(2, true).await;
    let replay = fixture.unknown_draft(attempt_id, "1", digest);
    assert!(!replay.status.success());
    let invalidated = fixture.verify_draft(attempt_id, "1", digest);
    assert!(!invalidated.status.success());
    let workspace = fixture.store.load_workspace("local").await.unwrap();
    assert_eq!(workspace.attempts[0].supervised_draft_history.len(), 4);
    assert!(workspace.experiments[0].actions.is_empty());
}

#[tokio::test]
async fn supervised_draft_verification_validates_evidence_and_state() {
    let fixture = Fixture::new().await;
    fixture.decide(1, true).await;
    let article = source(&fixture.dir.0, "---\ntitle: Draft\n---\nBody\n");
    let fields = stdout(fixture.package_for(
        "zhihu",
        "1",
        article.as_os_str(),
        &fixture.dir.0.join("out"),
    ))
    .split_whitespace()
    .map(str::to_owned)
    .collect::<Vec<_>>();
    let (attempt, digest) = (&fields[0], &fields[1]);
    let before = fixture.store.load_workspace("local").await.unwrap();

    let verify = |package_digest: &str, readback_digest: &str, draft_url: Option<&str>| {
        let mut candidate = before.clone();
        marketing::apply(
            &mut candidate,
            Command::VerifyDraft {
                attempt_id: attempt.clone(),
                version: 1,
                package_digest: package_digest.into(),
                draft_id: "draft-1".into(),
                draft_url: draft_url.map(str::to_owned),
                readback_digest: readback_digest.into(),
                evidence_kind: kirzner::model::DraftEvidenceKind::Synthetic,
                note: None,
            },
        )
    };
    for url in [
        "http://example.com/draft",
        "javascript:alert(1)",
        "https://bad url",
    ] {
        assert!(matches!(
            verify(digest, digest, Some(url)),
            Err(kirzner::model::BusinessError::Invalid(_))
        ));
    }
    assert!(matches!(
        verify("bad-digest", "bad-digest", None),
        Err(kirzner::model::BusinessError::Invalid(_))
    ));
    assert!(matches!(
        verify(digest, "0".repeat(64).as_str(), None),
        Err(kirzner::model::BusinessError::Conflict(_))
    ));
    assert!(matches!(
        verify(digest, digest, None),
        Err(kirzner::model::BusinessError::Conflict(_))
    ));

    stdout(fixture.prepare_draft(attempt, "1", digest));
    assert!(
        fixture
            .verify_draft_with_url(attempt, "1", digest, Some("https://example.com/draft"))
            .status
            .success()
    );

    let other = Fixture::new().await;
    other.decide(1, true).await;
    let article = source(&other.dir.0, "---\ntitle: Draft\n---\nBody\n");
    let fields =
        stdout(other.package_for("zhihu", "1", article.as_os_str(), &other.dir.0.join("out")))
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
    let (attempt, digest) = (&fields[0], &fields[1]);
    stdout(other.prepare_draft(attempt, "1", digest));
    stdout(other.unknown_draft(attempt, "1", digest));
    assert!(!other.verify_draft(attempt, "1", digest).status.success());
}

#[tokio::test]
async fn unknown_draft_can_start_empty_or_follow_reconciliation() {
    let fixture = Fixture::new().await;
    fixture.decide(1, true).await;
    let article = source(&fixture.dir.0, "---\ntitle: Draft\n---\nBody\n");
    let fields = stdout(fixture.package_for(
        "zhihu",
        "1",
        article.as_os_str(),
        &fixture.dir.0.join("out"),
    ))
    .split_whitespace()
    .map(str::to_owned)
    .collect::<Vec<_>>();
    let (attempt, digest) = (&fields[0], &fields[1]);
    let before_unknown = fixture.store.load_workspace("local").await.unwrap();
    let mut no_unknown = before_unknown.clone();
    assert!(matches!(
        marketing::apply(
            &mut no_unknown,
            Command::ReconcileDraft {
                attempt_id: attempt.clone(),
                note: "note".into(),
                readback_evidence: "evidence".into(),
                evidence_kind: kirzner::model::DraftEvidenceKind::Synthetic,
            }
        ),
        Err(kirzner::model::BusinessError::Conflict(_))
    ));
    assert!(fixture.unknown_draft(attempt, "1", digest).status.success());
    let mut unresolved = fixture.store.load_workspace("local").await.unwrap();
    assert!(matches!(
        marketing::apply(
            &mut unresolved,
            Command::UnknownDraft {
                attempt_id: attempt.clone(),
                version: 1,
                package_digest: digest.clone(),
                evidence_kind: kirzner::model::DraftEvidenceKind::Synthetic,
                reason: "Different unresolved outcome".into(),
            }
        ),
        Err(kirzner::model::BusinessError::Conflict(_))
    ));
    stdout(fixture.reconcile_draft(attempt));
    assert!(fixture.unknown_draft(attempt, "1", digest).status.success());
    for (note, readback_evidence) in [("", "evidence"), ("note", "")] {
        let mut candidate = before_unknown.clone();
        let result = marketing::apply(
            &mut candidate,
            Command::ReconcileDraft {
                attempt_id: attempt.clone(),
                note: note.into(),
                readback_evidence: readback_evidence.into(),
                evidence_kind: kirzner::model::DraftEvidenceKind::Synthetic,
            },
        );
        assert!(matches!(
            result,
            Err(kirzner::model::BusinessError::Invalid(_))
        ));
    }
}

#[tokio::test]
async fn identical_unknown_draft_replay_still_requires_current_authorization() {
    let fixture = Fixture::new().await;
    fixture.decide(1, true).await;
    let article = source(&fixture.dir.0, "---\ntitle: Draft\n---\nBody\n");
    let fields = stdout(fixture.package_for(
        "zhihu",
        "1",
        article.as_os_str(),
        &fixture.dir.0.join("out"),
    ))
    .split_whitespace()
    .map(str::to_owned)
    .collect::<Vec<_>>();
    let (attempt_id, digest) = (&fields[0], &fields[1]);
    let reason = "Synthetic ambiguous save result";
    assert!(
        fixture
            .unknown_draft(attempt_id, "1", digest)
            .status
            .success()
    );

    fixture
        .apply(Command::ReviseProposal {
            experiment_id: "experiment-1".into(),
            proposal: proposal("Draft two"),
        })
        .await;

    let mut workspace = fixture.store.load_workspace("local").await.unwrap();
    assert!(matches!(
        marketing::apply(
            &mut workspace,
            Command::UnknownDraft {
                attempt_id: attempt_id.clone(),
                version: 1,
                package_digest: digest.clone(),
                evidence_kind: kirzner::model::DraftEvidenceKind::Synthetic,
                reason: reason.into(),
            }
        ),
        Err(kirzner::model::BusinessError::Conflict(_))
    ));
}

#[tokio::test]
async fn supervised_draft_mutations_round_trip_through_http() {
    let fixture = Fixture::new().await;
    fixture.decide(1, true).await;
    let article = source(&fixture.dir.0, "---\ntitle: Draft\n---\nBody\n");
    let fields = stdout(fixture.package_for(
        "zhihu",
        "1",
        article.as_os_str(),
        &fixture.dir.0.join("out"),
    ))
    .split_whitespace()
    .map(str::to_owned)
    .collect::<Vec<_>>();
    let (attempt, digest) = (&fields[0], &fields[1]);
    let app = kirzner::router(
        kirzner::AppState::new(fixture.store.clone(), fixture.dir.0.clone()),
        fixture.dir.0.clone(),
    );
    for (kind, body) in [
        (
            "unknown_draft",
            serde_json::json!({
                "attempt_id": attempt, "version": 1, "package_digest": digest,
                "evidence_kind": "synthetic", "reason": "Synthetic uncertain save"
            }),
        ),
        (
            "reconcile_draft",
            serde_json::json!({
                "attempt_id": attempt, "note": "Synthetic reconciliation",
                "readback_evidence": "Digest absent from editor", "evidence_kind": "synthetic"
            }),
        ),
        (
            "prepare_draft",
            serde_json::json!({
                "attempt_id": attempt, "version": 1, "package_digest": digest,
                "evidence_kind": "synthetic", "overwrite_check": "empty", "evidence": "Editor clear"
            }),
        ),
        (
            "verify_draft",
            serde_json::json!({
                "attempt_id": attempt, "version": 1, "package_digest": digest,
                "draft_id": "draft-http", "draft_url": "https://example.com/draft",
                "readback_digest": digest, "evidence_kind": "synthetic"
            }),
        ),
    ] {
        let revision = fixture
            .store
            .load_workspace("local")
            .await
            .unwrap()
            .revision;
        let mut command = body;
        command["type"] = kind.into();
        let response = tower::ServiceExt::oneshot(
            app.clone(),
            Request::builder()
                .method("POST")
                .uri("/api/workspace")
                .header("Host", "127.0.0.1:4317")
                .header("Content-Type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "expected_revision": revision,
                        "command": command
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
        assert!(
            response.status().is_success(),
            "HTTP mutation failed: {}",
            response.status()
        );
        let _ = response.into_body().collect().await.unwrap();
    }
    let workspace = fixture.store.load_workspace("local").await.unwrap();
    assert_eq!(workspace.attempts[0].supervised_draft_history.len(), 4);
    assert_eq!(
        workspace.attempts[0]
            .supervised_draft_history
            .last()
            .unwrap()
            .state,
        kirzner::model::SupervisedDraftState::VerifiedDraft
    );
}

#[tokio::test]
async fn owner_draft_review_is_scoped_to_saved_evidence() {
    let fixture = Fixture::new().await;
    fixture.decide(1, true).await;
    let article = source(&fixture.dir.0, "---\ntitle: Draft\n---\nBody\n");
    let packaged = stdout(fixture.package_for(
        "zhihu",
        "1",
        article.as_os_str(),
        &fixture.dir.0.join("out"),
    ));
    let mut fields = packaged.split_whitespace();
    let attempt_id = fields.next().unwrap();
    let digest = fields.next().unwrap();
    let review = |event_id: &str, choice| Command::ReviewDraft {
        attempt_id: attempt_id.into(),
        event_id: event_id.into(),
        choice,
        note: String::new(),
    };
    assert!(
        fixture
            .prepare_draft(attempt_id, "1", digest)
            .status
            .success()
    );
    let mut workspace = fixture.store.load_workspace("local").await.unwrap();
    let prepared = workspace.attempts[0].supervised_draft_history[0].id.clone();
    assert!(
        marketing::apply(
            &mut workspace,
            review(&prepared, DraftReviewChoice::Approve)
        )
        .is_err()
    );
    assert!(
        fixture
            .verify_draft(attempt_id, "1", digest)
            .status
            .success()
    );

    let workspace = fixture.store.load_workspace("local").await.unwrap();
    let event_id = workspace.attempts[0]
        .supervised_draft_history
        .last()
        .unwrap()
        .id
        .clone();
    fixture
        .apply(review(&event_id, DraftReviewChoice::Approve))
        .await;
    let mut workspace = fixture.store.load_workspace("local").await.unwrap();
    assert_eq!(workspace.attempts[0].draft_reviews[0].event_id, event_id);
    assert_eq!(workspace.attempts[0].supervised_draft_history.len(), 2);
    assert!(workspace.experiments[0].actions.is_empty());
    assert_eq!(workspace.experiments[0].decisions.len(), 1);
    assert!(
        !marketing::apply(
            &mut workspace,
            review(&event_id, DraftReviewChoice::Approve)
        )
        .unwrap()
        .changed
    );

    assert!(
        fixture
            .record("1", digest, "https://example.com/published")
            .status
            .success()
    );
    let mut workspace = fixture.store.load_workspace("local").await.unwrap();
    assert!(marketing::apply(&mut workspace, review(&event_id, DraftReviewChoice::Hold)).is_err());

    let app = kirzner::router(
        kirzner::AppState::new(fixture.store.clone(), fixture.dir.0.clone()),
        fixture.dir.0.clone(),
    );
    let article_id = &workspace.articles[0].id;
    let response = tower::ServiceExt::oneshot(
        app,
        Request::builder()
            .uri(format!(
                "/api/articles/{article_id}/packages/zhihu?attempt={attempt_id}"
            ))
            .header("Host", "127.0.0.1:4317")
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    assert!(response.status().is_success());
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let bundle: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(bundle["package_digest"], digest);
    assert_eq!(bundle["attempt_id"], attempt_id);
    assert!(bundle["checklist_md"].is_string());
    assert!(bundle["article_md"].as_str().unwrap().contains("Body"));
}

#[tokio::test]
async fn platform_packages_preserve_markdown_and_support_manual_publication() {
    const CODE: &str = concat!(
        "  ````rust\n",
        "    let image = \"![not-an-image](fake.png)\";  \n",
        "```\n",
        "> ![still-code](fake.png)\n",
        "  ````\n\n",
        "> ~~~ts\n",
        ">   const image = '![not-an-image](fake.png)';\n",
        "> ~~~\n\n",
        "- ```js\n",
        "  const image = '![listed](fake.png)';\n",
        "  ```\n\n",
        "Keep `` `![inline](fake.png)`\n![continued](fake.png) `` verbatim.  \n\n",
    );
    for (platform, creator) in [
        ("juejin", "https://juejin.cn/editor/drafts/new"),
        ("zhihu", "https://zhuanlan.zhihu.com/write"),
        ("csdn", "https://editor.csdn.net/md/"),
        ("segmentfault", "https://segmentfault.com/write"),
        ("cnblogs", "https://i.cnblogs.com/posts/edit"),
        ("v2ex", "https://www.v2ex.com/write"),
        ("jianshu", "https://www.jianshu.com/writer"),
        ("oschina", "https://my.oschina.net/"),
        ("wechat_oa", "https://mp.weixin.qq.com/"),
    ] {
        let fixture = Fixture::new().await;
        let markdown = format!(
            "---\ntitle: 发布示例\nsummary: Synthetic summary\ntags: [Rust, 图文]\n\
             category: Engineering\ncover: cover.jpg\n---\n\n{CODE}\
             ![First](z.png)\n![Second](a.png) \t\n\n"
        );
        let source = source(&fixture.dir.0, &markdown.replace('\n', "\r\n"));
        for (path, bytes) in [
            ("cover.jpg", b"cover"),
            ("z.png", b"first"),
            ("a.png", b"other"),
        ] {
            fs::write(fixture.dir.0.join(path), bytes).unwrap();
        }
        let article = Article::read(&source).unwrap();
        let out = fixture.dir.0.join("out");
        let package = |out: &Path| fixture.package_for(platform, "1", source.as_os_str(), out);
        assert!(!package(&out).status.success());
        assert!(!out.exists());
        fixture.decide(1, true).await;
        let packaged = stdout(package(&out));
        let mut fields = packaged.split_whitespace();
        let attempt_id = fields.next().unwrap();
        let digest = fields.next().unwrap();
        let relative = Path::new(&article.metadata().id).join(platform);
        let bundle = out.join(&relative);
        let second = fixture.dir.0.join("second");
        let repeated = stdout(package(&second));
        assert!(repeated.starts_with(&format!("{attempt_id} {digest} ")));
        if matches!(
            platform,
            "zhihu"
                | "wechat_oa"
                | "juejin"
                | "csdn"
                | "segmentfault"
                | "cnblogs"
                | "jianshu"
                | "oschina"
        ) {
            assert_eq!(
                fs::read(bundle.join("supervised-draft.json")).unwrap(),
                fs::read(second.join(&relative).join("supervised-draft.json")).unwrap()
            );
        }
        if platform == "wechat_oa" {
            assert_eq!(
                fs::read(bundle.join("article.html")).unwrap(),
                fs::read(second.join(&relative).join("article.html")).unwrap()
            );
        }
        for path in [
            "manifest.json",
            "article.md",
            "checklist.md",
            "assets/001-cover.jpg",
            "assets/002-z.png",
            "assets/003-a.png",
        ] {
            assert_eq!(
                fs::read(bundle.join(path)).unwrap(),
                fs::read(second.join(&relative).join(path)).unwrap()
            );
        }
        let body = fs::read_to_string(bundle.join("article.md")).unwrap();
        assert_eq!(
            body,
            format!("\n{CODE}![First](assets/002-z.png)\n![Second](assets/003-a.png)")
        );
        let manifest: Value =
            serde_json::from_slice(&fs::read(bundle.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["platform"], platform);
        assert_eq!(manifest["title"], "发布示例");
        if platform == "v2ex" {
            assert!(manifest["summary"].is_null());
        } else {
            assert_eq!(manifest["summary"], "Synthetic summary");
        }
        assert_eq!(manifest["cover"], "assets/001-cover.jpg");
        if platform == "wechat_oa" {
            let html = fs::read_to_string(bundle.join("article.html")).unwrap();
            assert!(html.starts_with("<!doctype html>"));
            assert!(html.contains("src=\"assets/002-z.png\""));
            assert!(html.contains("src=\"assets/003-a.png\""));
        }
        let tags = serde_json::json!(["Rust", "图文"]);
        if platform == "zhihu" {
            assert_eq!(manifest["topic_suggestions"], tags);
            assert_eq!(manifest["tags"], serde_json::json!([]));
            assert!(manifest["category"].is_null());
        } else if platform == "v2ex" {
            assert_eq!(manifest["tags"], serde_json::json!([]));
            assert_eq!(manifest["category"], "Engineering");
        } else if platform == "jianshu" {
            assert_eq!(manifest["tags"], serde_json::json!([]));
            assert!(manifest["category"].is_null());
        } else if matches!(
            platform,
            "cnblogs" | "juejin" | "csdn" | "oschina" | "wechat_oa"
        ) {
            assert_eq!(manifest["tags"], tags);
            assert_eq!(manifest["category"], "Engineering");
        } else {
            assert!(manifest.get("topic_suggestions").is_none());
            assert_eq!(manifest["tags"], tags);
            assert!(manifest["category"].is_null());
        }
        let checklist = fs::read_to_string(bundle.join("checklist.md")).unwrap();
        assert!(checklist.contains(creator));
        let step = match platform {
            "juejin" => "Select the declared cover",
            "zhihu" => "Choose and attach matching topics manually",
            "csdn" => "Use the CSDN Markdown editor",
            "v2ex" => "V2EX allows one node per launch topic",
            "segmentfault" => "思否",
            "cnblogs" => "博客园",
            "jianshu" => "简书",
            "wechat_oa" => "Draft Box",
            _ => "开源中国",
        };
        assert!(checklist.contains(step));
        if platform == "wechat_oa" {
            assert!(checklist.contains("external image URLs need manual upload"));
        } else {
            assert!(checklist.contains("upload the images in this order"));
            assert!(
                checklist.contains("Replace each relative `assets/...` image link in `article.md`")
            );
        }
        assert!(checklist.contains("`kirzner publish record`"));
        if matches!(
            platform,
            "zhihu"
                | "wechat_oa"
                | "juejin"
                | "csdn"
                | "segmentfault"
                | "cnblogs"
                | "jianshu"
                | "oschina"
        ) {
            let contract: Value =
                serde_json::from_slice(&fs::read(bundle.join("supervised-draft.json")).unwrap())
                    .unwrap();
            assert_eq!(contract["platform"], platform);
            assert_eq!(contract["editor_url"], creator);
            assert_eq!(contract["proposal_version"], 1);
            assert_eq!(contract["expected_title"], "发布示例");
            assert_eq!(contract["package_digest"], digest);
            assert_eq!(contract["overwrite_policy"], "refuse_populated_conflict");
            assert_eq!(
                contract["lifecycle_states"],
                serde_json::json!([
                    "prepared_in_editor",
                    "verified_draft",
                    "unknown",
                    "confirmed_public"
                ])
            );
            assert_eq!(contract["auto_submit"], false);
            assert_eq!(contract["scheduling_supported"], false);
            assert_eq!(contract["confirmed_public_requires_operator"], true);
            assert_eq!(
                contract["browser_boundary"],
                "operator_visible_session_no_stealth"
            );
            let readback_checks = contract["readback_checks"]
                .as_array()
                .expect("readback_checks must be an array");
            assert!(!readback_checks.is_empty());
            assert!(
                readback_checks
                    .iter()
                    .all(|value| { value.as_str().is_some_and(|check| !check.is_empty()) })
            );
            assert!(readback_checks.iter().any(|value| {
                value
                    .as_str()
                    .is_some_and(|check| check.contains("unverified"))
            }));
            if platform == "wechat_oa" {
                assert!(readback_checks.iter().any(|value| {
                    value
                        .as_str()
                        .is_some_and(|check| check.contains("Draft Box"))
                }));
            }
            let required_steps = [
                "populated_conflict",
                "prepared_in_editor",
                "confirmed_public",
                "kirzner publish prepare",
                "kirzner publish verify-draft",
                "kirzner publish unknown",
                "kirzner publish record",
            ];
            for step in required_steps {
                assert!(
                    checklist.contains(step),
                    "Missing {platform} checklist command or identifier: {step}"
                );
            }
            if platform == "wechat_oa" {
                assert!(checklist.contains("article.html"));
            }
        } else {
            assert!(!bundle.join("supervised-draft.json").exists());
        }
        for (index, path, bytes) in [
            (0, "assets/001-cover.jpg", b"cover"),
            (1, "assets/002-z.png", b"first"),
            (2, "assets/003-a.png", b"other"),
        ] {
            assert_eq!(manifest["assets"][index]["path"], path);
            assert_eq!(manifest["assets"][index]["order"], index + 1);
            assert_eq!(fs::read(bundle.join(path)).unwrap(), bytes);
        }
        let workspace = fixture.store.load_workspace("local").await.unwrap();
        assert_eq!(workspace.attempts.len(), 1);
        assert!(workspace.experiments[0].actions.is_empty());
        let reference = workspace.attempts[0].publish_package.as_ref().unwrap();
        assert_eq!(reference.platform, platform);
        assert_eq!(reference.digest, digest);
        let canonical = fs::read(fixture.dir.0.join("files").join(digest)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(canonical)), digest);
        let url = format!("https://example.com/{platform}");
        let recorded = stdout(fixture.record("1", digest, &url));
        assert_eq!(recorded, format!("action-1 {url}\n"));
        let workspace = fixture.store.load_workspace("local").await.unwrap();
        let action = &workspace.experiments[0].actions[0];
        assert_eq!(action.reference, url);
        assert_eq!(action.publish_attempt_id.as_deref(), Some(attempt_id));
    }
}

#[tokio::test]
async fn zhihu_package_prepares_verifies_then_records_publication_separately() {
    let fixture = Fixture::new().await;
    fixture.decide(1, true).await;
    let article = source(&fixture.dir.0, "---\ntitle: Zhihu draft\n---\nDraft body\n");
    let package_output = stdout(fixture.package_for(
        "zhihu",
        "1",
        article.as_os_str(),
        &fixture.dir.0.join("out"),
    ));
    let mut fields = package_output.split_whitespace();
    let attempt_id = fields.next().unwrap();
    let digest = fields.next().unwrap();
    assert!(
        fixture
            .prepare_draft(attempt_id, "1", digest)
            .status
            .success()
    );
    assert!(
        fixture
            .verify_draft(attempt_id, "1", digest)
            .status
            .success()
    );
    let before_publication = fixture.store.load_workspace("local").await.unwrap();
    assert_eq!(before_publication.experiments[0].actions.len(), 0);
    assert_eq!(
        before_publication.attempts[0]
            .supervised_draft_history
            .len(),
        2
    );
    assert_eq!(
        before_publication.attempts[0].supervised_draft_history[1].state,
        kirzner::model::SupervisedDraftState::VerifiedDraft
    );
    let live_url = "https://zhuanlan.zhihu.com/p/synthetic-article";
    assert_eq!(
        stdout(fixture.record("1", digest, live_url)),
        format!("action-1 {live_url}\n")
    );
    let after_publication = fixture.store.load_workspace("local").await.unwrap();
    assert_eq!(after_publication.experiments[0].actions.len(), 1);
    assert_eq!(
        after_publication.experiments[0].actions[0]
            .publish_attempt_id
            .as_deref(),
        Some(attempt_id)
    );
    assert_eq!(
        after_publication.attempts[0].supervised_draft_history.len(),
        2,
        "Public confirmation remains a separate operator action"
    );
}

#[tokio::test]
async fn wechat_oa_package_and_supervised_draft_lifecycle_are_separate_from_publication() {
    let fixture = Fixture::new().await;
    fixture.decide(1, true).await;
    fs::write(fixture.dir.0.join("figure.png"), b"synthetic image").unwrap();
    let article = source(
        &fixture.dir.0,
        concat!(
            "---\ntitle: WeChat draft\nsummary: Short summary\n---\n",
            "# Heading\n\nBold **text** and [outside](https://example.com).\n",
            "![Local image](figure.png)\n"
        ),
    );
    let out = fixture.dir.0.join("out");
    let packaged = stdout(fixture.package_for("wechat_oa", "1", article.as_os_str(), &out));
    let fields = packaged.split_whitespace().collect::<Vec<_>>();
    let (attempt_id, digest) = (fields[0], fields[1]);
    // The article ID is content-addressed and is included in the CLI path.
    let article_id = fixture
        .store
        .load_workspace("local")
        .await
        .unwrap()
        .articles[0]
        .id
        .clone();
    let bundle = out.join(article_id).join("wechat_oa");
    for name in [
        "article.html",
        "article.md",
        "manifest.json",
        "checklist.md",
        "supervised-draft.json",
        "assets/001-figure.png",
    ] {
        assert!(bundle.join(name).is_file(), "missing {name}");
    }
    let html = fs::read_to_string(bundle.join("article.html")).unwrap();
    assert!(html.contains("<h1"));
    assert!(html.contains("outside (https://example.com)"));
    assert!(html.contains("src=\"assets/001-figure.png\""));
    let checklist = fs::read_to_string(bundle.join("checklist.md")).unwrap();
    assert!(checklist.contains("no cover image is packaged"));
    assert!(checklist.contains("external image URLs need manual upload"));

    let contract: Value =
        serde_json::from_slice(&fs::read(bundle.join("supervised-draft.json")).unwrap()).unwrap();
    assert_eq!(contract["platform"], "wechat_oa");
    assert_eq!(contract["editor_url"], "https://mp.weixin.qq.com/");
    assert_eq!(contract["package_digest"], digest);
    assert_eq!(contract["auto_submit"], false);
    assert_eq!(contract["scheduling_supported"], false);
    assert_eq!(contract["confirmed_public_requires_operator"], true);
    let canonical = fs::read(fixture.dir.0.join("files").join(digest)).unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(&canonical)), digest);
    assert_eq!(
        stdout(fixture.package_for("wechat_oa", "1", article.as_os_str(), &out)),
        packaged
    );

    assert!(
        fixture
            .prepare_draft(attempt_id, "1", digest)
            .status
            .success()
    );
    assert!(
        fixture
            .verify_draft(attempt_id, "1", digest)
            .status
            .success()
    );
    let verified = fixture.store.load_workspace("local").await.unwrap();
    assert!(verified.experiments[0].actions.is_empty());
    assert_eq!(verified.attempts[0].supervised_draft_history.len(), 2);
    assert_eq!(
        verified.attempts[0].supervised_draft_history[1].state,
        kirzner::model::SupervisedDraftState::VerifiedDraft
    );
    let live_url = "https://mp.weixin.qq.com/s/synthetic-article";
    assert_eq!(
        stdout(fixture.record("1", digest, live_url)),
        format!("action-1 {live_url}\n")
    );
    let published = fixture.store.load_workspace("local").await.unwrap();
    assert_eq!(published.experiments[0].actions.len(), 1);
    assert_eq!(
        published.experiments[0].actions[0]
            .publish_attempt_id
            .as_deref(),
        Some(attempt_id)
    );
    assert_eq!(published.attempts[0].supervised_draft_history.len(), 2);
}

#[tokio::test]
async fn cli_lists_supported_platforms_for_an_unknown_target() {
    let fixture = Fixture::new().await;
    let out = fixture.dir.0.join("out");
    let output = fixture.package_for("unknown", "1", OsStr::new("missing.md"), &out);
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("Unknown publication platform"));
    assert!(error.contains(
        "Supported platforms: generic, juejin, zhihu, csdn, segmentfault, cnblogs, v2ex, jianshu, oschina, wechat_oa"
    ));
    assert!(!out.exists());
}
