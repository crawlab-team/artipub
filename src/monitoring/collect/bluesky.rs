use super::{Collection, Endpoint, MonitoringStore, count, read};
use crate::{
    campaign::valid_bluesky_handle,
    credentials::Error,
    monitoring::store::{Account, Post},
};
use percent_encoding::percent_decode_str;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use time::{Date, OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};
use url::Url;

const POST_COLLECTION: &str = "app.bsky.feed.post";

impl Endpoint {
    pub(super) async fn collect_bluesky(
        &self,
        monitoring: &MonitoringStore,
        verified_handle: &str,
        confirmed_posts: &BTreeMap<String, Option<String>>,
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

        let snapshot_date = day.to_string();
        let known = monitoring.bluesky_uris(&actor.did, &snapshot_date).await?;
        let confirmed: BTreeMap<_, _> = confirmed_posts
            .iter()
            .filter_map(|(reference, title)| {
                reference_uri(reference, &actor).map(|uri| (uri, title))
            })
            .collect();
        let tracked = known
            .iter()
            .filter_map(|reference| reference_uri(reference, &actor))
            .chain(confirmed.keys().cloned());
        let candidates = self.bluesky_posts(&actor, tracked).await?;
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
        for (uri, post) in candidates {
            let key = uri.rsplit('/').next().expect("canonical post URI");
            let replies = count(post.as_ref().and_then(|post| post.reply_count));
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
                .and_then(|result| result.unreplied(key, &actor, replies));
            let id = format!("bluesky:{:x}", Sha256::digest(uri.as_bytes()));
            let record = post.as_ref().map(|post| &post.record);
            let title = confirmed
                .get(&uri)
                .and_then(|title| title.as_ref())
                .cloned();
            posts.push((
                Post {
                    id,
                    platform: "bluesky".into(),
                    uri,
                    actor_id: actor.did.clone(),
                    handle: actor.handle.clone(),
                    product_slug: None,
                    label: None,
                    title,
                    text_excerpt: None,
                    url,
                    published_at: record
                        .and_then(|record| record.created_at.as_deref())
                        .and_then(public_time),
                    snapshot_date: snapshot_date.clone(),
                    collected_at: collected_at.clone(),
                    views: None,
                    likes: count(post.as_ref().and_then(|post| post.like_count)),
                    reposts: count(post.as_ref().and_then(|post| post.repost_count)),
                    replies,
                    quotes: count(post.as_ref().and_then(|post| post.quote_count)),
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

    async fn bluesky_posts(
        &self,
        actor: &BlueskyActor,
        tracked: impl Iterator<Item = String>,
    ) -> Result<BTreeMap<String, Option<FeedPost>>, Error> {
        let feed: Feed = read(self.get("/xrpc/app.bsky.feed.getAuthorFeed").query(&[
            ("actor", actor.did.as_str()),
            ("filter", "posts_no_replies"),
            ("limit", "50"),
        ]))
        .await?;
        let mut posts = BTreeMap::new();
        for FeedEntry { post } in feed.feed {
            if post.author.did == actor.did
                && let Some(uri) = canonical_uri(&post.uri, actor)
            {
                posts.entry(uri).or_insert(Some(post));
            }
        }
        for uri in tracked {
            posts.entry(uri).or_insert(None);
        }
        let missing: Vec<_> = posts
            .iter()
            .filter(|(_, post)| post.is_none())
            .map(|(uri, _)| uri.clone())
            .collect();
        for batch in missing.chunks(25) {
            let query: Vec<_> = batch.iter().map(|uri| ("uris", uri)).collect();
            let fetched: Posts =
                read(self.get("/xrpc/app.bsky.feed.getPosts").query(&query)).await?;
            for post in fetched.posts {
                if post.author.did == actor.did
                    && let Some(uri) = canonical_uri(&post.uri, actor)
                    && batch.contains(&uri)
                {
                    posts.insert(uri, Some(post));
                }
            }
        }
        Ok(posts)
    }
}

fn public_time(value: &str) -> Option<String> {
    OffsetDateTime::parse(value, &Rfc3339)
        .ok()?
        .to_offset(UtcOffset::UTC)
        .format(&Rfc3339)
        .ok()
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
struct Posts {
    posts: Vec<FeedPost>,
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
                .any(|child| {
                    child.author.did == actor.did && canonical_uri(&child.uri, actor).is_some()
                })
            {
                continue;
            }
            if !complete(count(post.reply_count), &reply.replies)
                || reply.replies.iter().any(|child| child.post.is_none())
            {
                return None;
            }
            let comment_uri = canonical_uri(&post.uri, &post.author)?;
            comments.insert(format!(
                "bluesky:unreplied:{:x}",
                Sha256::digest(comment_uri.as_bytes())
            ));
        }
        Some(comments.into_iter().collect())
    }
}

fn complete(expected: Option<i64>, replies: &[Thread]) -> bool {
    let distinct: BTreeSet<_> = replies
        .iter()
        .filter_map(|reply| reply.post.as_ref())
        .filter_map(|post| canonical_uri(&post.uri, &post.author))
        .collect();
    expected.is_some_and(|count| count <= distinct.len() as i64)
}

fn canonical_uri(uri: &str, actor: &BlueskyActor) -> Option<String> {
    let key = post_key(uri, actor)?;
    Some(format!("at://{}/{POST_COLLECTION}/{key}", actor.did))
}

fn reference_uri(reference: &str, actor: &BlueskyActor) -> Option<String> {
    if reference.starts_with("at://") {
        return canonical_uri(reference, actor);
    }
    let url = Url::parse(reference).ok()?;
    if url.scheme() != "https"
        || url.host_str() != Some("bsky.app")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let mut segments = url.path_segments()?;
    let ["profile", authority, "post", key] = [
        segments.next()?,
        segments.next()?,
        segments.next()?,
        segments.next()?,
    ] else {
        return None;
    };
    if segments.next().is_some() {
        return None;
    }
    let authority = percent_decode_str(authority).decode_utf8().ok()?;
    let key = percent_decode_str(key).decode_utf8().ok()?;
    canonical_uri(&format!("at://{authority}/{POST_COLLECTION}/{key}"), actor)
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
            || (valid_bluesky_handle(&actor.handle)
                && authority.eq_ignore_ascii_case(&actor.handle)))
        && collection == POST_COLLECTION
        && !matches!(key, "" | "." | "..")
        && key.len() <= 512
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".:-_~".contains(&b)))
    .then_some(key)
}
