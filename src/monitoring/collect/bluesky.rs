use super::{Collection, Endpoint, MonitoringStore, count, read};
use crate::{
    campaign::valid_bluesky_handle,
    credentials::Error,
    monitoring::store::{Account, Post},
};
use regex::Regex;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, sync::LazyLock};
use time::{Date, OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};

const POST_COLLECTION: &str = "app.bsky.feed.post";

impl Endpoint {
    pub(super) async fn collect_bluesky(
        &self,
        monitoring: &MonitoringStore,
        verified_handle: &str,
        password: &str,
        day: Date,
        total: &mut Collection,
    ) -> Result<(), Error> {
        let profile: Profile = read(
            self.get("/xrpc/app.bsky.actor.getProfile")
                .query(&[("actor", verified_handle)]),
        )
        .await?;
        let actor = profile.actor;
        if actor.handle != verified_handle
            || !valid_bluesky_handle(&actor.handle)
            || !valid_did(&actor.did)
        {
            return Err(Error::Target);
        }

        let feed: Feed = read(self.get("/xrpc/app.bsky.feed.getAuthorFeed").query(&[
            ("actor", actor.did.as_str()),
            ("filter", "posts_no_replies"),
            ("limit", "50"),
        ]))
        .await?;
        let snapshot_date = day.to_string();
        let collected_at = total.collected_at.clone();
        let account = Account {
            platform: "bluesky".into(),
            actor_id: actor.did.clone(),
            handle: actor.handle.clone(),
            label: actor.handle.clone(),
            followers: count(profile.followers_count),
            posts_count: count(profile.posts_count),
            snapshot_date: snapshot_date.clone(),
            collected_at: collected_at.clone(),
        };
        let mut posts = Vec::new();
        let mut seen = BTreeSet::new();
        for FeedEntry { post } in feed.feed {
            if post.author.did != actor.did {
                continue;
            }
            let Some(key) = post_key(&post.uri, &actor) else {
                continue;
            };
            let uri = format!("at://{}/{POST_COLLECTION}/{key}", actor.did);
            if !seen.insert(uri.clone()) {
                continue;
            }
            let url = format!("https://bsky.app/profile/{}/post/{key}", actor.did);
            let thread: Result<ThreadResponse, _> =
                read(self.get("/xrpc/app.bsky.feed.getPostThread").query(&[
                    ("uri", uri.as_str()),
                    ("depth", "2"),
                    ("parentHeight", "0"),
                ]))
                .await;
            let comments = thread
                .ok()
                .and_then(|result| result.unreplied(key, &actor, count(post.reply_count)));
            let id = format!("bluesky:{:x}", Sha256::digest(uri.as_bytes()));
            posts.push((
                Post {
                    id,
                    platform: "bluesky".into(),
                    uri,
                    actor_id: actor.did.clone(),
                    handle: actor.handle.clone(),
                    product_slug: None,
                    label: None,
                    title: None,
                    text_excerpt: post
                        .record
                        .text
                        .as_deref()
                        .and_then(|text| sanitize(text, password)),
                    url,
                    published_at: post.record.created_at.as_deref().and_then(public_time),
                    snapshot_date: snapshot_date.clone(),
                    collected_at: collected_at.clone(),
                    views: None,
                    likes: count(post.like_count),
                    reposts: count(post.repost_count),
                    replies: count(post.reply_count),
                    quotes: count(post.quote_count),
                    unreplied_comments_count: comments.as_ref().map(|items| items.len() as i64),
                },
                comments,
            ));
        }
        monitoring.save_bluesky(&account, &posts).await?;
        total.accounts += 1;
        total.posts += posts.len();
        total.attention += posts
            .iter()
            .filter_map(|(_, comments)| comments.as_ref())
            .map(Vec::len)
            .sum::<usize>();
        Ok(())
    }
}

fn public_time(value: &str) -> Option<String> {
    OffsetDateTime::parse(value, &Rfc3339)
        .ok()?
        .to_offset(UtcOffset::UTC)
        .format(&Rfc3339)
        .ok()
}

fn sanitize(text: &str, secret: &str) -> Option<String> {
    static MARKUP_OR_ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)<[^<>]*>|[\p{L}\p{N}._%+!#$&'*/=?^{}|~-]+@[\p{L}\p{N}.-]+|@[a-z0-9.-]+|kz_(?:owner|agent|mon)_[a-z0-9_-]+")
            .expect("fixed excerpt pattern")
    });
    let redacted = text.replace(secret, "[redacted]");
    let plain: String = redacted.chars().filter(|&ch| {
        !matches!(ch, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}')
    }).map(|ch| if ch.is_control() { ' ' } else { ch }).collect();
    let redacted = MARKUP_OR_ADDRESS.replace_all(&plain, "[redacted]");
    let plain = redacted.replace(['<', '>'], " ");
    let excerpt: String = plain
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(140)
        .collect();
    let excerpt = excerpt.trim_end();
    (!excerpt.is_empty()).then(|| excerpt.to_owned())
}

#[derive(Deserialize)]
struct Profile {
    #[serde(flatten)]
    actor: BlueskyActor,
    #[serde(rename = "followersCount")]
    followers_count: Option<i64>,
    #[serde(rename = "postsCount")]
    posts_count: Option<i64>,
}

#[derive(Deserialize)]
struct BlueskyActor {
    did: String,
    handle: String,
}

#[derive(Deserialize)]
struct Feed {
    feed: Vec<FeedEntry>,
}

#[derive(Deserialize)]
struct FeedEntry {
    post: FeedPost,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FeedPost {
    uri: String,
    author: BlueskyActor,
    #[serde(default)]
    record: Record,
    like_count: Option<i64>,
    repost_count: Option<i64>,
    reply_count: Option<i64>,
    quote_count: Option<i64>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    text: Option<String>,
    created_at: Option<String>,
}

#[derive(Deserialize)]
struct ThreadResponse {
    thread: Thread,
}

#[derive(Deserialize)]
struct Thread {
    post: Option<ThreadPost>,
    #[serde(default)]
    replies: Vec<Thread>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadPost {
    uri: String,
    author: BlueskyActor,
    reply_count: Option<i64>,
}

impl ThreadResponse {
    fn unreplied(
        self,
        key: &str,
        actor: &BlueskyActor,
        feed_replies: Option<i64>,
    ) -> Option<Vec<String>> {
        let root = self.thread.post?;
        if root.author.did != actor.did || post_key(&root.uri, actor)? != key {
            return None;
        }
        if !complete(
            count(root.reply_count).or(feed_replies),
            &self.thread.replies,
        ) {
            return None;
        }
        let mut comments = BTreeSet::new();
        for reply in self.thread.replies {
            let post = reply.post?;
            if post.author.did == actor.did {
                continue;
            }
            if reply
                .replies
                .iter()
                .filter_map(|child| child.post.as_ref())
                .any(|child| child.author.did == actor.did)
            {
                continue;
            }
            if !complete(count(post.reply_count), &reply.replies)
                || reply.replies.iter().any(|child| child.post.is_none())
            {
                return None;
            }
            let key = post_key(&post.uri, &post.author)?;
            let comment_uri = format!("at://{}/{POST_COLLECTION}/{key}", post.author.did);
            comments.insert(format!(
                "bluesky:unreplied:{:x}",
                Sha256::digest(comment_uri.as_bytes())
            ));
        }
        Some(comments.into_iter().collect())
    }
}

fn complete(expected: Option<i64>, replies: &[Thread]) -> bool {
    expected.is_some_and(|count| count <= replies.len() as i64)
}

fn valid_did(did: &str) -> bool {
    let Some((method, id)) = did.strip_prefix("did:").and_then(|did| did.split_once(':')) else {
        return false;
    };
    matches!(method, "plc" | "web")
        && !id.is_empty()
        && id.len() <= 253
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".:-_".contains(&b))
}

fn post_key<'a>(uri: &'a str, actor: &BlueskyActor) -> Option<&'a str> {
    let (authority, remainder) = uri.strip_prefix("at://")?.split_once('/')?;
    let (collection, key) = remainder.split_once('/')?;
    (valid_did(&actor.did)
        && (authority == actor.did
            || (valid_bluesky_handle(&actor.handle) && authority == actor.handle))
        && collection == POST_COLLECTION
        && !matches!(key, "" | "." | "..")
        && key.len() <= 512
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".:-_~".contains(&b)))
    .then_some(key)
}
