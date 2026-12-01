use super::{Article, PlatformArticle, PublisherAdapter, Result, normalize};

pub(super) struct WechatOa;

impl PublisherAdapter for WechatOa {
    fn id(&self) -> &str {
        "wechat_oa"
    }

    fn creator_url(&self) -> Option<&str> {
        Some("https://mp.weixin.qq.com/")
    }

    fn normalize(&self, article: &Article) -> Result<PlatformArticle> {
        normalize(article, "WeChat Official Account", None)
    }

    fn checklist_steps(&self) -> &[&str] {
        &[
            concat!(
                "Open the visible, logged-in WeChat Official Account browser session. ",
                "The operator handles QR login and account verification; Kirzner does not ",
                "access the live editor."
            ),
            concat!(
                "Inspect the target draft slot. Continue only if it is empty or already ",
                "matches this package; record `unknown` with reason `populated_conflict` ",
                "and stop if it contains other content."
            ),
            concat!(
                "Prepare the title and summary shown above, paste or prepare `article.html`, ",
                "and upload the cover and inline files from `assets/` through the WeChat editor."
            ),
            concat!(
                "Run `kirzner publish prepare ...` after the visible editor contains the ",
                "package. WeChat editor autosave persistence is unverified until an ",
                "owner-approved live check."
            ),
            concat!(
                "Explicitly save the draft, then read it back in Draft Box. Confirm title, ",
                "content, uploaded images, and unpublished status. Only then run ",
                "`kirzner publish verify-draft ...`; if ambiguous, run ",
                "`kirzner publish unknown ...` and stop."
            ),
            concat!(
                "The operator completes admin QR verification and the final Publish action remains fully ",
                "operator-controlled. Only after manually publishing, run ",
                "`kirzner publish record ...` to record `confirmed_public`."
            ),
        ]
    }
}

pub(in crate::publish) fn render_html(markdown: &str) -> String {
    let mut html = String::from(concat!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\"></head>",
        "<body style=\"font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',sans-serif;",
        "color:#222;line-height:1.75;\">\n"
    ));
    let lines: Vec<_> = markdown.lines().collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        if line.trim().is_empty() {
            index += 1;
        } else if let Some((marker, language)) = fence(line) {
            index += 1;
            let mut code = String::new();
            while index < lines.len() && !lines[index].trim_start().starts_with(marker) {
                if !code.is_empty() {
                    code.push('\n');
                }
                code.push_str(lines[index]);
                index += 1;
            }
            if index < lines.len() {
                index += 1;
            }
            html.push_str(concat!(
                "<pre style=\"overflow-x:auto;padding:12px;background:#f5f5f5;",
                "white-space:pre-wrap;\"><code"
            ));
            if !language.is_empty() {
                html.push_str(" data-language=\"");
                html.push_str(&escape(language));
                html.push('"');
            }
            html.push('>');
            html.push_str(&escape(&code));
            html.push_str("</code></pre>\n");
        } else if let Some((level, text)) = heading(line) {
            let size = ["", "24px", "22px", "20px", "18px", "16px", "15px"][level];
            html.push_str(&format!(
                concat!(
                    "<h{level} style=\"font-size:{size};line-height:1.5;",
                    "margin:1.2em 0 .6em;\">{text}</h{level}>\n"
                ),
                level = level,
                size = size,
                text = inline(text)
            ));
            index += 1;
        } else if let Some(text) = line.strip_prefix("> ").or_else(|| line.strip_prefix('>')) {
            html.push_str(concat!(
                "<blockquote style=\"margin:1em 0;padding:0 1em;",
                "border-left:4px solid #ddd;color:#666;\">"
            ));
            html.push_str(&inline(text.trim_start()));
            html.push_str("</blockquote>\n");
            index += 1;
        } else if let Some((ordered, _)) = list_item(line) {
            let tag = if ordered { "ol" } else { "ul" };
            html.push_str(&format!(
                "<{tag} style=\"padding-left:1.5em;margin:1em 0;\">\n"
            ));
            while index < lines.len() {
                let Some((item_ordered, text)) = list_item(lines[index]) else {
                    break;
                };
                if item_ordered != ordered {
                    break;
                }
                html.push_str("<li style=\"margin:.3em 0;\">");
                html.push_str(&inline(text));
                html.push_str("</li>\n");
                index += 1;
            }
            html.push_str(&format!("</{tag}>\n"));
        } else {
            let mut paragraph = line.to_owned();
            index += 1;
            while index < lines.len()
                && !lines[index].trim().is_empty()
                && heading(lines[index]).is_none()
                && list_item(lines[index]).is_none()
                && fence(lines[index]).is_none()
                && !lines[index].starts_with('>')
            {
                paragraph.push('\n');
                paragraph.push_str(lines[index]);
                index += 1;
            }
            html.push_str("<p style=\"margin:0 0 1em;\">");
            html.push_str(&inline(&paragraph));
            html.push_str("</p>\n");
        }
    }
    html.push_str("</body></html>\n");
    html
}

fn fence(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim_start();
    let marker = trimmed
        .chars()
        .take_while(|ch| *ch == '`' || *ch == '~')
        .collect::<String>();
    (marker.len() >= 3).then(|| {
        (
            if marker.starts_with('`') {
                "```"
            } else {
                "~~~"
            },
            trimmed[marker.len()..].trim(),
        )
    })
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|ch| *ch == '#').count();
    (1..=6)
        .contains(&hashes)
        .then(|| {
            trimmed[hashes..]
                .strip_prefix(' ')
                .map(|text| (hashes, text))
        })
        .flatten()
}

fn list_item(line: &str) -> Option<(bool, &str)> {
    let trimmed = line.trim_start();
    if let Some(text) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
    {
        return Some((false, text));
    }
    let (number, text) = trimmed.split_once(". ")?;
    number.parse::<u32>().ok().map(|_| (true, text))
}

fn inline(text: &str) -> String {
    let mut output = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("**")
            && let Some((value, tail)) = after.split_once("**")
        {
            output.push_str("<strong>");
            output.push_str(&escape(value));
            output.push_str("</strong>");
            rest = tail;
        } else if let Some(after) = rest.strip_prefix('*')
            && let Some((value, tail)) = after.split_once('*')
        {
            output.push_str("<em>");
            output.push_str(&escape(value));
            output.push_str("</em>");
            rest = tail;
        } else if let Some(after) = rest.strip_prefix('`')
            && let Some((value, tail)) = after.split_once('`')
        {
            output.push_str("<code style=\"padding:2px 4px;background:#f5f5f5;\">");
            output.push_str(&escape(value));
            output.push_str("</code>");
            rest = tail;
        } else if let Some(after) = rest.strip_prefix("![")
            && let Some((alt, after_alt)) = after.split_once("](")
            && let Some((destination, tail)) = after_alt.split_once(')')
        {
            let destination = markdown_destination(destination);
            if destination.starts_with("assets/")
                && !destination
                    .chars()
                    .any(|ch| matches!(ch, '<' | '>' | '"' | '\''))
            {
                output.push_str("<img style=\"max-width:100%;height:auto;\" src=\"");
                output.push_str(&escape(destination));
                output.push_str("\" alt=\"");
                output.push_str(&escape(alt));
                output.push_str("\" />");
            } else {
                output.push_str(&escape(alt));
            }
            rest = tail;
        } else if let Some(after) = rest.strip_prefix('[')
            && let Some((label, after_label)) = after.split_once("](")
            && !label.contains(['[', ']'])
            && let Some((destination, tail)) = after_label.split_once(')')
        {
            let destination = markdown_destination(destination);
            if wechat_article_url(destination) {
                output.push_str("<a href=\"");
                output.push_str(&escape(destination));
                output.push_str("\">");
                output.push_str(&escape(label));
                output.push_str("</a>");
            } else if destination.starts_with("https://") || destination.starts_with("http://") {
                output.push_str(&escape(label));
                output.push_str(" (");
                output.push_str(&escape(destination));
                output.push(')');
            } else {
                output.push_str(&escape(label));
                output.push_str(" [unsafe link removed]");
            }
            rest = tail;
        } else {
            let ch = rest.chars().next().expect("non-empty remainder");
            output.push_str(&escape(&ch.to_string()));
            rest = &rest[ch.len_utf8()..];
        }
    }
    output
}

fn wechat_article_url(destination: &str) -> bool {
    // Match the literal authority so even an explicit default port is excluded.
    let Some(path) = destination.strip_prefix("https://mp.weixin.qq.com/") else {
        return false;
    };
    url::Url::parse(destination).is_ok_and(|url| {
        if path.starts_with("s?") {
            url.path() == "/s" && url.query().is_some_and(|query| !query.is_empty())
        } else {
            path.starts_with("s/")
                && url
                    .path()
                    .strip_prefix("/s/")
                    .is_some_and(|slug| !slug.is_empty())
        }
    })
}

fn markdown_destination(destination: &str) -> &str {
    let first = destination.split_whitespace().next().unwrap_or_default();
    first
        .strip_prefix('<')
        .and_then(|value| value.strip_suffix('>'))
        .unwrap_or(first)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_wechat_safe_html_and_neutralizes_unsafe_markup_and_links() {
        let html = render_html(concat!(
            "# Heading\n\n",
            "**bold** and *italic* with `code`\n\n",
            "- one\n- two\n\n",
            "> quoted\n\n",
            "```rust\nlet x = 1;\n```\n\n",
            "![local](assets/001-photo.png)\n\n",
            "![titled](<assets/002-photo.png> \"photo\")\n\n",
            "[site](https://example.com/a?b=1)\n\n",
            "[Earlier issue](https://mp.weixin.qq.com/s/example?x=1&y=2)\n\n",
            "[Query article](https://mp.weixin.qq.com/s?__biz=example&mid=123)\n\n",
            "[Lookalike](https://mp.weixin.qq.com.example/s/example)\n\n",
            "[Plain HTTP](http://mp.weixin.qq.com/s/example)\n\n",
            "[Explicit port](https://mp.weixin.qq.com:443/s/example)\n\n",
            "[Credentials](https://name@mp.weixin.qq.com/s/example)\n\n",
            "[Empty slug](https://mp.weixin.qq.com/s/)\n\n",
            "[Empty query](https://mp.weixin.qq.com/s?)\n\n",
            "[Other WeChat page](https://mp.weixin.qq.com/cgi-bin/home)\n\n",
            "<script>alert('x')</script> [bad](javascript:alert(1)) & text\n"
        ));
        for expected in [
            "<h1",
            "<strong>bold</strong>",
            "<em>italic</em>",
            "<ul",
            "<blockquote",
            "<pre",
            "src=\"assets/001-photo.png\"",
            "src=\"assets/002-photo.png\"",
            "site (https://example.com/a?b=1)",
            "<a href=\"https://mp.weixin.qq.com/s/example?x=1&amp;y=2\">Earlier issue</a>",
            "<a href=\"https://mp.weixin.qq.com/s?__biz=example&amp;mid=123\">Query article</a>",
            "Lookalike (https://mp.weixin.qq.com.example/s/example)",
            "Plain HTTP (http://mp.weixin.qq.com/s/example)",
            "Explicit port (https://mp.weixin.qq.com:443/s/example)",
            "Credentials (https://name@mp.weixin.qq.com/s/example)",
            "Empty slug (https://mp.weixin.qq.com/s/)",
            "Empty query (https://mp.weixin.qq.com/s?)",
            "Other WeChat page (https://mp.weixin.qq.com/cgi-bin/home)",
            "&lt;script&gt;",
            "[unsafe link removed]",
            "&amp; text",
        ] {
            assert!(html.contains(expected), "Missing {expected} in {html}");
        }
        assert!(!html.contains("<script>"));
        assert!(!html.contains("href=\"javascript:"));
        assert_eq!(html.matches("<a href=").count(), 2);
    }
}
