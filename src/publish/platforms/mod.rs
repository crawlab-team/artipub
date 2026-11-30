mod cnblogs;
mod csdn;
mod jianshu;
mod juejin;
mod oschina;
mod segmentfault;
mod v2ex;
mod wechat_oa;
mod zhihu;

use super::{Article, GenericAdapter, PlatformArticle, PublisherAdapter, Result, invalid};
use cnblogs::Cnblogs;
use csdn::Csdn;
use jianshu::Jianshu;
use juejin::Juejin;
use oschina::Oschina;
use segmentfault::Segmentfault;
use serde::Serialize;
use v2ex::V2ex;
use wechat_oa::WechatOa;
use zhihu::Zhihu;

pub(super) use wechat_oa::render_html as render_wechat_oa_html;

pub(super) const WECHAT_CHANNELS: &str = "wechat_channels";

pub(super) fn supervised_draft_editor_url(platform: &str) -> Option<&'static str> {
    match platform {
        "zhihu" => Some("https://zhuanlan.zhihu.com/write"),
        "wechat_oa" => Some("https://mp.weixin.qq.com/"),
        "juejin" => Some("https://juejin.cn/editor/drafts/new"),
        "csdn" => Some("https://editor.csdn.net/md/"),
        "segmentfault" => Some("https://segmentfault.com/write"),
        "cnblogs" => Some("https://i.cnblogs.com/posts/edit"),
        "jianshu" => Some("https://www.jianshu.com/writer"),
        "oschina" => Some("https://my.oschina.net/"),
        WECHAT_CHANNELS => Some("https://channels.weixin.qq.com/platform/post/create"),
        _ => None,
    }
}

pub(crate) fn supports_supervised_draft(platform: &str) -> bool {
    supervised_draft_editor_url(platform).is_some()
}

const MAX_TITLE_CHARS: usize = 100;
const ADAPTERS: [&(dyn PublisherAdapter + Sync); 10] = [
    &GenericAdapter,
    &Juejin,
    &Zhihu,
    &Csdn,
    &Segmentfault,
    &Cnblogs,
    &V2ex,
    &Jianshu,
    &Oschina,
    &WechatOa,
];

#[derive(Clone, Debug, Serialize)]
pub struct PlatformInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub content_kind: &'static str,
    pub editor_url: Option<&'static str>,
    pub supervised_draft: bool,
    pub mode: &'static str,
    pub notes: &'static str,
}

pub fn platform_catalog() -> Vec<PlatformInfo> {
    ADAPTERS
        .into_iter()
        .map(|adapter| adapter.id())
        .chain([WECHAT_CHANNELS])
        .map(|id| {
            let editor_url = supervised_draft_editor_url(id);
            let supervised_draft = editor_url.is_some();
            let name = match id {
                "zhihu" => "Zhihu",
                "wechat_oa" => "WeChat Official Account",
                WECHAT_CHANNELS => "WeChat Channels",
                "juejin" => "Juejin",
                "csdn" => "CSDN",
                "segmentfault" => "SegmentFault",
                "cnblogs" => "CNBlogs",
                "jianshu" => "Jianshu",
                "oschina" => "OSCHINA",
                "v2ex" => "V2EX",
                _ => "Generic Markdown",
            };
            let notes = match id {
                "v2ex" => "Manual-only by policy — never automated, even as a draft.",
                "generic" => "Portable Markdown + assets bundle.",
                "wechat_oa" => "HTML export + Draft Box read-back; live persistence is unverified.",
                WECHAT_CHANNELS => "Video-only supervised drafts; live persistence is unverified.",
                _ => "Supervised draft-first; live persistence is unverified.",
            };
            PlatformInfo {
                id,
                name,
                content_kind: if id == WECHAT_CHANNELS {
                    "video"
                } else {
                    "article"
                },
                editor_url,
                supervised_draft,
                mode: if supervised_draft {
                    "supervised_draft"
                } else {
                    "manual_only"
                },
                notes,
            }
        })
        .collect()
}

pub fn is_valid_platform(id: &str) -> bool {
    id == WECHAT_CHANNELS || is_article_platform(id)
}

pub(crate) fn is_article_platform(id: &str) -> bool {
    ADAPTERS.iter().any(|adapter| adapter.id() == id)
}

pub(super) fn ensure_article_target(platform: &str) -> Result<()> {
    if platform == WECHAT_CHANNELS {
        return Err(invalid(format!(
            "Platform {platform:?} is video-only; use `kirzner publish video-package`"
        )));
    }
    Ok(())
}

pub(super) fn lookup(platform: &str) -> Result<&'static (dyn PublisherAdapter + Sync)> {
    ensure_article_target(platform)?;
    ADAPTERS
        .into_iter()
        .find(|adapter| adapter.id() == platform)
        .ok_or_else(|| {
            let supported = ADAPTERS.map(|adapter| adapter.id()).join(", ");
            invalid(format!(
                "Unknown publication platform {platform:?}. Supported platforms: {supported}"
            ))
        })
}

fn normalize(article: &Article, name: &str, max_tags: Option<usize>) -> Result<PlatformArticle> {
    normalize_with_title_limit(article, name, MAX_TITLE_CHARS, max_tags)
}

fn normalize_with_title_limit(
    article: &Article,
    name: &str,
    max_title_chars: usize,
    max_tags: Option<usize>,
) -> Result<PlatformArticle> {
    let metadata = article.metadata();
    if metadata.title.trim().is_empty() {
        return Err(invalid(format!("{name} requires a non-empty title")));
    }
    if metadata.title.chars().count() > max_title_chars {
        return Err(invalid(format!(
            "{name} titles may have at most {max_title_chars} Unicode characters"
        )));
    }
    if let Some(limit) = max_tags.filter(|&limit| metadata.tags.len() > limit) {
        return Err(invalid(format!("{name} allows at most {limit} tags")));
    }
    let mut normalized = GenericAdapter.normalize(article)?;
    let trimmed_len = normalized.markdown.trim_end().len();
    normalized.markdown.truncate(trimmed_len);
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn article(title: &str, tags: usize) -> Article {
        let tags: Vec<_> = (0..tags).map(|index| format!("tag-{index}")).collect();
        let tags = tags.join(", ");
        let input = format!("---\ntitle: {title}\ntags: [{tags}]\n---\nBody  \n\n");
        Article::parse(input.into_bytes(), |_, _| unreachable!()).unwrap()
    }

    #[test]
    fn validates_unicode_title_limits_and_trims_document_end() {
        assert_eq!(MAX_TITLE_CHARS, 100);
        for id in [
            "juejin",
            "zhihu",
            "csdn",
            "segmentfault",
            "cnblogs",
            "v2ex",
            "jianshu",
            "oschina",
            "wechat_oa",
        ] {
            let adapter = lookup(id).unwrap();
            let limit = if id == "v2ex" { 120 } else { 100 };
            let title = "知".repeat(limit);
            let normalized = adapter.normalize(&article(&title, 0)).unwrap();
            assert_eq!(normalized.title, title);
            assert_eq!(normalized.markdown, "Body");
            let too_long = article(&"知".repeat(limit + 1), 0);
            let error = adapter.normalize(&too_long).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains(&format!("{limit} Unicode characters"))
            );
            let mut invalid = article("Title", 0);
            for title in ["", " \u{3000}\t"] {
                invalid.record.title = title.into();
                let error = adapter.normalize(&invalid).unwrap_err();
                assert!(error.to_string().contains("non-empty title"));
            }
        }
    }

    #[test]
    fn pins_platform_ids_creator_urls_and_tag_limits() {
        for (id, creator, max_tags) in [
            ("juejin", "https://juejin.cn/editor/drafts/new", 5),
            ("csdn", "https://editor.csdn.net/md/", 10),
            ("segmentfault", "https://segmentfault.com/write", 5),
            ("cnblogs", "https://i.cnblogs.com/posts/edit", 10),
            ("oschina", "https://my.oschina.net/", 5),
        ] {
            let adapter = lookup(id).unwrap();
            assert_eq!(adapter.id(), id);
            assert_eq!(adapter.creator_url(), Some(creator));
            let valid = article("Title", max_tags);
            let normalized = adapter.normalize(&valid).unwrap();
            assert_eq!(normalized.tags, valid.record.tags);
            let too_many = article("Title", max_tags + 1);
            let error = adapter.normalize(&too_many).unwrap_err();
            assert!(error.to_string().contains(&format!("{max_tags} tags")));
        }
        let zhihu = lookup("zhihu").unwrap();
        assert_eq!(zhihu.id(), "zhihu");
        assert_eq!(
            zhihu.creator_url(),
            Some("https://zhuanlan.zhihu.com/write")
        );
        assert!(zhihu.tags_are_topic_suggestions());
        let valid = article("Title", 11);
        assert_eq!(zhihu.normalize(&valid).unwrap().tags, valid.record.tags);

        for (id, creator) in [
            ("v2ex", "https://www.v2ex.com/write"),
            ("jianshu", "https://www.jianshu.com/writer"),
            ("wechat_oa", "https://mp.weixin.qq.com/"),
        ] {
            let adapter = lookup(id).unwrap();
            assert_eq!(adapter.creator_url(), Some(creator));
        }
        let v2ex = lookup("v2ex").unwrap();
        let mut article = article("Title", 1);
        article.record.category = Some("分享创造".into());
        let normalized = v2ex.normalize(&article).unwrap();
        assert_eq!(normalized.category.as_deref(), Some("分享创造"));
        assert!(
            v2ex.checklist_steps()
                .iter()
                .any(|step| step.contains("one node"))
        );
        let oschina = lookup("oschina").unwrap();
        let normalized = oschina.normalize(&article).unwrap();
        assert_eq!(normalized.category.as_deref(), Some("分享创造"));
    }
}
