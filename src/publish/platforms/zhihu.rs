use super::{Article, PlatformArticle, PublisherAdapter, Result, normalize};

pub(super) struct Zhihu;

impl PublisherAdapter for Zhihu {
    fn id(&self) -> &str {
        "zhihu"
    }

    fn creator_url(&self) -> Option<&str> {
        Some("https://zhuanlan.zhihu.com/write")
    }

    fn normalize(&self, article: &Article) -> Result<PlatformArticle> {
        let mut normalized = normalize(article, "Zhihu", None)?;
        normalized.category = None;
        Ok(normalized)
    }

    fn tags_are_topic_suggestions(&self) -> bool {
        true
    }

    fn checklist_steps(&self) -> &[&str] {
        &[
            "Before editing, inspect Zhihu’s editor for an existing populated draft. If it is unrelated, do not overwrite it; stop and record `unknown` with reason `populated_conflict` using `kirzner publish unknown ...`.",
            "Prepare this package in your own visible, logged-in browser session. Do not automate the browser or submit the article. Record `prepared_in_editor` with `kirzner publish prepare --attempt <attempt-id> --version <proposal-version> --package-digest <package-digest> --overwrite-check <empty|matching_digest> --evidence-kind <synthetic|operator_live> --evidence <note>`.",
            "Read the saved draft back. Check its saved draft URL or ID when present, exact title, normalized content digest, and that it is still a draft and is not published. Record `verified_draft` with `kirzner publish verify-draft ...`; if persistence or state is ambiguous, record `unknown` with `kirzner publish unknown ...` and stop for reconciliation.",
            "Only after you manually publish in Zhihu, record its live HTTPS URL separately with `kirzner publish record --experiment <experiment-id> --version <proposal-version> --package-digest <package-digest> --url <live-https-url>`. This operator action records `confirmed_public`.",
            "Verify that code blocks render with the original indentation and language tags.",
            "Choose the declared cover if provided.",
            "Choose and attach matching topics manually in Zhihu’s UI. Availability may vary.",
        ]
    }
}
