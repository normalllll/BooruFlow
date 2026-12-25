//! Sankaku Complex through the public API its own web app uses, read without
//! an account.
//!
//! Listings are paged by an opaque cursor. Post IDs are opaque strings too.
//! Media addresses are signed for about an hour; see
//! [`crate::booru::media::transport`]. Some posts are listed without any file
//! because the site shows them only to its members.

use crate::api::booru_models::{
    BooruTagSuggestion, ContentRating, MediaVariantKind, SortOrder, TagCategory,
};
use crate::booru::adapter::{BooruAdapter, RequestContext};
use crate::booru::adapters::common::{
    boolean, md5_checksum, media, parse_json, rating, signed32, string, unix_to_iso8601, unsigned,
    unsigned32, username, validate_media_hosts, with_sort_tag,
};
use crate::booru::error::{BooruError, BooruErrorCode, BooruResult};
use crate::booru::model::{MediaVariant, Post, PostFlags, PostId, PostPage, SearchQuery, Tag};
use crate::booru::network::{RequestSpec, ResponseKind};
use crate::booru::source::SourceDefinition;
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashSet;

/// Message key of a search with more tags than the site accepts.
pub const TAG_LIMIT_REACHED: &str = "booru.error.tagLimitReached";

/// Message key of a post the site shows only to its members.
pub const MEMBERS_ONLY: &str = "booru.error.membersOnly";

/// Tags a search without an account may hold. One `rating:` and one `order:`
/// tag are not counted.
const ANONYMOUS_TAG_LIMIT: usize = 4;

const TAG_PAGE_SIZE: u32 = 100;
const MAX_TAG_PAGES: u32 = 10;

pub struct SankakuAdapter {
    definition: SourceDefinition,
}

/// The `order:` meta-tag for a sort; the newest-first default sends none.
/// `order:score` does not sort by the total score, `order:quality` does.
pub fn order_tag(sort: SortOrder) -> BooruResult<Option<&'static str>> {
    Ok(Some(match sort {
        SortOrder::Latest => return Ok(None),
        SortOrder::Oldest => "order:id",
        SortOrder::Score => "order:quality",
        SortOrder::Favorites => "order:favcount",
        SortOrder::Hot => "order:popularity",
        SortOrder::Random => "order:random",
        SortOrder::Resolution => "order:mpixels",
        SortOrder::Landscape => "order:landscape",
        SortOrder::Portrait => "order:portrait",
        _ => return Err(BooruError::invalid_request(Some("sankaku"))),
    }))
}

/// The tags the site is asked for. A choice of ratings is added when it fits
/// the tag limit; posts are checked against it afterwards in any case.
pub fn query_tags(text: &str, sort: SortOrder, ratings: &[ContentRating]) -> BooruResult<String> {
    let mut tags = with_sort_tag(text, order_tag(sort)?, "order:");
    let has = |prefix: &str| {
        text.split_whitespace()
            .any(|tag| tag.to_ascii_lowercase().starts_with(prefix))
    };
    if has("rating:") || has("-rating:") {
        return Ok(tags);
    }
    let counted = text
        .split_whitespace()
        .filter(|tag| !tag.to_ascii_lowercase().starts_with("order:"))
        .count();
    // The site joins several rating tags with "or" and counts all but one.
    let fits = match ratings.len() {
        1 => true,
        2 => counted < ANONYMOUS_TAG_LIMIT,
        _ => false,
    };
    if fits {
        for rating in ratings {
            let tag = match rating {
                ContentRating::General => "rating:s",
                ContentRating::Questionable => "rating:q",
                ContentRating::Explicit => "rating:e",
                _ => return Err(BooruError::invalid_request(Some("sankaku"))),
            };
            if !tags.is_empty() {
                tags.push(' ');
            }
            tags.push_str(tag);
        }
    }
    Ok(tags)
}

impl SankakuAdapter {
    pub fn new(definition: SourceDefinition) -> Self {
        Self { definition }
    }

    fn invalid(&self) -> BooruError {
        BooruError::invalid_response(self.definition.id)
    }

    fn request(&self, path: &str, query: Vec<(&str, String)>) -> BooruResult<RequestSpec> {
        let url = reqwest::Url::parse(&format!("{}{path}", self.definition.api_base))
            .map_err(|_| BooruError::invalid_request(Some(self.definition.id)))?;
        let mut spec = RequestSpec::get(url, ResponseKind::Json);
        spec.headers = vec![
            (
                "accept".to_owned(),
                "application/vnd.sankaku.api+json;v=2".to_owned(),
            ),
            ("origin".to_owned(), self.definition.web_base.to_owned()),
        ];
        spec.query = std::iter::once(("lang", "en".to_owned()))
            .chain(query)
            .map(|(key, value)| (key.to_owned(), value))
            .collect();
        Ok(spec)
    }

    async fn fetch(&self, ctx: &RequestContext, spec: RequestSpec) -> BooruResult<Value> {
        let response = ctx.runtime.execute(&self.definition, spec).await?;
        parse_json(self.definition.id, &response.body)
    }

    fn list_request(&self, query: &SearchQuery) -> BooruResult<RequestSpec> {
        let limit = query.page_size.clamp(1, self.definition.max_page_size);
        let mut parameters = vec![("limit", limit.to_string())];
        let tags = query_tags(&query.text, query.sort, &query.ratings)?;
        if !tags.is_empty() {
            parameters.push(("tags", tags));
        }
        if let Some(cursor) = &query.cursor {
            let token = match query.sort {
                SortOrder::Random => random_cursor(cursor)?.1,
                _ => cursor,
            };
            parameters.push(("next", token.to_owned()));
        }
        self.request("/v2/posts/keyset", parameters)
    }

    fn parse_page(&self, json: &Value, ratings: &[ContentRating]) -> BooruResult<PostPage> {
        let items = json
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| self.invalid())?;
        let mut posts = Vec::with_capacity(items.len());
        for item in items {
            // A post for members only has no file to show.
            let Some(post) = self.parse_post(item)? else {
                continue;
            };
            if ratings.is_empty() || ratings.contains(&post.rating) {
                posts.push(post);
            }
        }
        // The site leaves out posts of its own accord, so a short or empty
        // page is not the last one; only a missing cursor is.
        let next_cursor = json.pointer("/meta/next").and_then(Value::as_str);
        Ok(PostPage {
            items: posts,
            next_cursor: next_cursor.map(str::to_owned),
            exhausted: next_cursor.is_none(),
        })
    }

    /// The post, or None when the site withholds its files.
    fn parse_post(&self, value: &Value) -> BooruResult<Option<Post>> {
        let id = string(value, "id")
            .filter(|id| is_post_id(id))
            .ok_or_else(|| self.invalid())?;
        let width = unsigned32(value, "width");
        let height = unsigned32(value, "height");
        let file_size = unsigned(value, "file_size");
        let extension = string(value, "file_ext");
        let md5 = string(value, "md5");
        let variants = [
            media(
                MediaVariantKind::Preview,
                string(value, "preview_url"),
                unsigned32(value, "preview_width"),
                unsigned32(value, "preview_height"),
                None,
                None,
                None,
                None,
            ),
            media(
                MediaVariantKind::Sample,
                string(value, "sample_url"),
                unsigned32(value, "sample_width"),
                unsigned32(value, "sample_height"),
                None,
                None,
                None,
                None,
            ),
            media(
                MediaVariantKind::Original,
                string(value, "file_url"),
                width,
                height,
                file_size,
                extension.clone(),
                None,
                md5.clone(),
            ),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        if variants.is_empty() {
            return Ok(None);
        }
        validate_media_hosts(&self.definition, &variants)?;
        let tag_names = value
            .get("tag_names")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        Ok(Some(Post {
            source_id: self.definition.id.to_owned(),
            width,
            height,
            original_file_size: file_size,
            original_file_extension: extension,
            original_checksum: md5_checksum(md5),
            author: username(value, "/author/name"),
            web_url: Some(format!("{}/posts/{id}", self.definition.web_base)),
            id: PostId(id),
            rating: rating(string(value, "rating").as_deref()),
            score: signed32(value, "total_score"),
            created_at_iso8601: unix_to_iso8601(
                value
                    .get("created_at")
                    .and_then(|created| unsigned(created, "s")),
            ),
            // The site writes words such as "removed" here as well.
            source_url: string(value, "source").filter(|source| is_web_url(source)),
            // A listing describes only a few tags and names the others.
            tags: merge_tags(parse_tags(value.get("tags")).into_iter().chain(
                tag_names.iter().filter_map(Value::as_str).map(|name| Tag {
                    name: name.to_owned(),
                    category: TagCategory::General,
                }),
            )),
            media: variants,
            flags: PostFlags {
                has_children: boolean(value, "has_children"),
                parent_id: string(value, "parent_id")
                    .filter(|id| is_post_id(id))
                    .map(PostId),
                is_pending: string(value, "status").as_deref() == Some("pending"),
                is_deleted: string(value, "status").as_deref() == Some("deleted"),
                is_ai_generated: false,
            },
        }))
    }

    async fn read_post(&self, ctx: &RequestContext, id: &PostId) -> BooruResult<(Value, Post)> {
        if !is_post_id(&id.0) {
            return Err(BooruError::invalid_request(Some(self.definition.id)));
        }
        let spec = self.request(&format!("/posts/{}", id.0), Vec::new())?;
        let value = self.fetch(ctx, spec).await?;
        let post = self.parse_post(&value)?.ok_or_else(|| {
            BooruError::new(
                BooruErrorCode::PermissionDenied,
                Some(self.definition.id),
                MEMBERS_ONLY,
            )
        })?;
        if post.id != *id {
            return Err(self.invalid());
        }
        Ok((value, post))
    }

    /// Every tag of a post with its category.
    async fn read_tags(&self, ctx: &RequestContext, id: &PostId) -> BooruResult<Vec<Tag>> {
        let mut tags = Vec::new();
        for page in 1..=MAX_TAG_PAGES {
            let spec = self.request(
                &format!("/posts/{}/tags", id.0),
                vec![
                    ("page", page.to_string()),
                    ("limit", TAG_PAGE_SIZE.to_string()),
                ],
            )?;
            let json = self.fetch(ctx, spec).await?;
            let items = parse_tags(json.get("data"));
            let last = items.len() < TAG_PAGE_SIZE as usize;
            tags.extend(items);
            if last {
                break;
            }
        }
        Ok(tags)
    }

    fn parse_suggestions(&self, json: &Value) -> BooruResult<Vec<BooruTagSuggestion>> {
        Ok(json
            .as_array()
            .ok_or_else(|| self.invalid())?
            .iter()
            .filter_map(|item| {
                let name = string(item, "tagName")?;
                Some(BooruTagSuggestion {
                    value: name.clone(),
                    label: name,
                    category: category(unsigned(item, "type")),
                    post_count_decimal: string(item, "post_count"),
                })
            })
            .collect())
    }
}

#[async_trait]
impl BooruAdapter for SankakuAdapter {
    fn definition(&self) -> &SourceDefinition {
        &self.definition
    }

    async fn search(&self, ctx: &RequestContext, query: SearchQuery) -> BooruResult<PostPage> {
        let json = self.fetch(ctx, self.list_request(&query)?).await?;
        let mut page = self.parse_page(&json, &query.ratings)?;
        if query.sort == SortOrder::Random {
            page.next_cursor = next_random_cursor(query.cursor.as_deref(), page.next_cursor)?;
        }
        Ok(page)
    }

    async fn get_post(&self, ctx: &RequestContext, id: &PostId) -> BooruResult<Post> {
        let (value, mut post) = self.read_post(ctx, id).await?;
        let described = parse_tags(value.get("tags")).len() as u64;
        if unsigned(&value, "total_tags").is_some_and(|total| described < total) {
            // The names are already here; without this the categories of some
            // are missing, which is no reason to withhold the post.
            if let Ok(tags) = self.read_tags(ctx, id).await {
                post.tags = merge_tags(tags.into_iter().chain(post.tags));
            }
        }
        Ok(post)
    }

    async fn post_media(
        &self,
        ctx: &RequestContext,
        id: &PostId,
    ) -> BooruResult<Vec<MediaVariant>> {
        Ok(self.read_post(ctx, id).await?.1.media)
    }

    async fn autocomplete(
        &self,
        ctx: &RequestContext,
        text: &str,
    ) -> BooruResult<Vec<BooruTagSuggestion>> {
        let spec = self.request(
            "/tags/autosuggestCreating",
            vec![
                ("tag", text.trim().to_owned()),
                ("target", "post".to_owned()),
                ("show_meta", "1".to_owned()),
            ],
        )?;
        self.parse_suggestions(&self.fetch(ctx, spec).await?)
    }
}

/// The number of a page of random posts and the site's own cursor. The site
/// answers every such page with the same cursor, so the number is what tells
/// one page from the next.
fn random_cursor(cursor: &str) -> BooruResult<(u32, &str)> {
    cursor
        .split_once(':')
        .and_then(|(page, token)| Some((page.parse().ok()?, token)))
        .ok_or_else(|| BooruError::invalid_request(Some("sankaku")))
}

fn next_random_cursor(current: Option<&str>, next: Option<String>) -> BooruResult<Option<String>> {
    let page = current.map_or(Ok(1), |cursor| random_cursor(cursor).map(|(page, _)| page))?;
    Ok(next.map(|token| format!("{}:{token}", page.saturating_add(1))))
}

/// Gives a failed response the meaning its body states. A search with too many
/// tags is answered with HTTP 429 like a request too many.
pub fn refine_error(error: BooruError, body: &[u8]) -> BooruError {
    let code = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|body| string(&body, "code"));
    if code.as_deref() != Some("snackbar__anonymous_tags-limit") {
        return error;
    }
    BooruError {
        http_status: error.http_status,
        ..BooruError::new(
            BooruErrorCode::InvalidRequest,
            error.source_id.as_deref(),
            TAG_LIMIT_REACHED,
        )
    }
}

fn parse_tags(value: Option<&Value>) -> Vec<Tag> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|tag| {
            Some(Tag {
                name: string(tag, "tagName")?,
                category: category(unsigned(tag, "type")),
            })
        })
        .collect()
}

/// Each tag once, as it is described first.
fn merge_tags(tags: impl IntoIterator<Item = Tag>) -> Vec<Tag> {
    let mut seen = HashSet::new();
    tags.into_iter()
        .filter(|tag| seen.insert(tag.name.clone()))
        .collect()
}

fn category(kind: Option<u64>) -> TagCategory {
    match kind {
        // An artist and a studio.
        Some(1 | 2) => TagCategory::Artist,
        Some(3) => TagCategory::Copyright,
        Some(4) => TagCategory::Character,
        // The medium and facts about the file.
        Some(8 | 9) => TagCategory::Meta,
        _ => TagCategory::General,
    }
}

fn is_post_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 32 && value.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn is_web_url(value: &str) -> bool {
    url::Url::parse(value).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::booru::source::builtin_sources;
    use serde_json::json;

    fn adapter() -> SankakuAdapter {
        SankakuAdapter::new(
            builtin_sources()
                .into_iter()
                .find(|source| source.id == "sankaku")
                .unwrap(),
        )
    }

    fn post(id: &str, rating: &str) -> Value {
        json!({
            "id": id, "rating": rating, "status": "active",
            "author": {"id": "YEa7LYD0rmD", "name": "uploader"},
            "sample_url": "https://v.sankakucomplex.com/data/sample/ab/cd/sample-abcd.webp?e=1798201400&expires=1798201399&m=x&token=y",
            "sample_width": 1400, "sample_height": 990,
            "preview_url": "https://v.sankakucomplex.com/data/preview/ab/cd/abcd.avif?e=1798201400&expires=1798201399&m=x&token=y",
            "preview_width": 600, "preview_height": 424,
            "file_url": "https://s.sankakucomplex.com/o/ab/cd/abcd.jpg?e=1798201400&m=x",
            "width": 3508, "height": 2480, "file_size": 3089261,
            "file_ext": "jpg", "file_type": "image/jpeg",
            "created_at": {"json_class": "Time", "s": 1798197797, "n": 0},
            "has_children": false, "parent_id": "26MPbGpxgrK",
            "md5": "d9b7d8a8324533e5b75d0c2e36c39dd2",
            "total_score": 12, "source": "removed", "redirect_to_signup": false,
            "tags": [
                {"tagName": "some_series", "type": 3},
                {"tagName": "some_studio", "type": 2}
            ],
            "tag_names": ["some_series", "some_studio", "sky"],
            "total_tags": 3
        })
    }

    fn withheld(id: &str) -> Value {
        let mut value = post(id, "s");
        for key in ["file_url", "sample_url", "preview_url"] {
            value[key] = Value::Null;
        }
        value["redirect_to_signup"] = json!(true);
        value
    }

    fn query(text: &str, ratings: Vec<ContentRating>, cursor: Option<&str>) -> SearchQuery {
        SearchQuery {
            text: text.into(),
            sort: SortOrder::Latest,
            ratings,
            page_size: 500,
            cursor: cursor.map(str::to_owned),
        }
    }

    #[test]
    fn listings_send_the_cursor_and_the_headers_of_the_web_app() {
        let spec = adapter()
            .list_request(&query("sky", vec![], Some("84603bd2")))
            .unwrap();
        assert_eq!(spec.url.as_str(), "https://sankakuapi.com/v2/posts/keyset");
        let parameters = [
            ("lang", "en"),
            ("limit", "100"),
            ("tags", "sky"),
            ("next", "84603bd2"),
        ];
        assert_eq!(
            spec.query,
            parameters.map(|(key, value)| (key.to_owned(), value.to_owned()))
        );
        assert!(spec
            .headers
            .contains(&("origin".to_owned(), "https://sankaku.app".to_owned())));
    }

    #[test]
    fn random_pages_advance_although_the_site_repeats_its_cursor() {
        let site = || Some("25cb33bb".to_owned());
        let second = next_random_cursor(None, site()).unwrap();
        let third = next_random_cursor(second.as_deref(), site()).unwrap();
        assert_eq!(second.as_deref(), Some("2:25cb33bb"));
        assert_eq!(third.as_deref(), Some("3:25cb33bb"));
        assert_eq!(next_random_cursor(third.as_deref(), None).unwrap(), None);

        let mut query = query("sky", vec![], third.as_deref());
        query.sort = SortOrder::Random;
        let spec = adapter().list_request(&query).unwrap();
        assert!(spec
            .query
            .contains(&("next".to_owned(), "25cb33bb".to_owned())));
        query.cursor = site();
        assert!(adapter().list_request(&query).is_err());
    }

    #[test]
    fn ratings_are_asked_for_only_within_the_tag_limit() {
        use ContentRating::{Explicit, General, Questionable};
        let tags = |text, ratings: &[_]| query_tags(text, SortOrder::Score, ratings).unwrap();
        assert_eq!(
            tags("a b c d", &[General]),
            "a b c d order:quality rating:s"
        );
        assert_eq!(
            tags("a b c", &[General, Questionable]),
            "a b c order:quality rating:s rating:q"
        );
        assert_eq!(
            tags("a b c d", &[General, Questionable]),
            "a b c d order:quality"
        );
        assert_eq!(
            tags("a", &[General, Questionable, Explicit]),
            "a order:quality"
        );
        assert_eq!(tags("a -rating:e", &[General]), "a -rating:e order:quality");
        assert_eq!(tags("order:id rating:q", &[General]), "order:id rating:q");
        assert!(query_tags("a", SortOrder::Views, &[]).is_err());
    }

    #[test]
    fn posts_keep_opaque_ids_and_the_facts_of_the_original() {
        let post = adapter().parse_post(&post("6dMp46K5LMx", "q")).unwrap();
        let post = post.unwrap();
        assert_eq!(post.id.0, "6dMp46K5LMx");
        assert_eq!(post.rating, ContentRating::Questionable);
        assert_eq!(post.flags.parent_id, Some(PostId("26MPbGpxgrK".into())));
        assert_eq!(post.author.as_deref(), Some("uploader"));
        assert_eq!(post.source_url, None);
        assert_eq!(
            post.web_url.as_deref(),
            Some("https://sankaku.app/posts/6dMp46K5LMx")
        );
        let original = post
            .media
            .iter()
            .find(|item| item.kind == MediaVariantKind::Original)
            .unwrap();
        assert_eq!(original.extension.as_deref(), Some("jpg"));
        assert_eq!(original.byte_length, Some(3089261));
        assert!(original.checksum.is_some());
        assert_eq!(
            post.tags
                .iter()
                .map(|tag| (tag.name.as_str(), tag.category))
                .collect::<Vec<_>>(),
            [
                ("some_series", TagCategory::Copyright),
                ("some_studio", TagCategory::Artist),
                ("sky", TagCategory::General),
            ]
        );
    }

    #[test]
    fn a_page_without_usable_posts_is_not_the_last_one() {
        let page = json!({
            "meta": {"next": "87d78fea"},
            "data": [withheld("a1"), post("b2", "e")]
        });
        let page = adapter()
            .parse_page(&page, &[ContentRating::General])
            .unwrap();
        assert!(page.items.is_empty());
        assert_eq!(page.next_cursor.as_deref(), Some("87d78fea"));
        assert!(!page.exhausted);

        let page = json!({"meta": {"next": null}, "data": [post("b2", "e")]});
        let page = adapter().parse_page(&page, &[]).unwrap();
        assert_eq!(page.items.len(), 1);
        assert!(page.exhausted && page.next_cursor.is_none());
    }

    #[test]
    fn media_outside_the_site_is_rejected() {
        let mut value = post("a1", "s");
        value["file_url"] = json!("https://example.com/file.jpg");
        assert!(adapter().parse_post(&value).is_err());
    }

    #[test]
    fn only_the_tag_limit_changes_the_meaning_of_a_429() {
        let limited = || {
            BooruError::new(
                BooruErrorCode::RateLimited,
                Some("sankaku"),
                "booru.error.rateLimited",
            )
            .with_http_status(429)
            .with_retry_after(Some(60))
        };
        let refused = refine_error(
            limited(),
            br#"{"success":false,"code":"snackbar__anonymous_tags-limit","param":"4"}"#,
        );
        assert_eq!(refused.code, BooruErrorCode::InvalidRequest);
        assert_eq!(refused.user_message_key, TAG_LIMIT_REACHED);
        assert_eq!(refused.http_status, Some(429));
        assert_eq!(refused.retry_after_seconds, None);
        for body in [&b"Too Many Requests"[..], br#"{"code":"other"}"#] {
            assert_eq!(
                refine_error(limited(), body).code,
                BooruErrorCode::RateLimited
            );
        }
    }

    #[test]
    fn suggestions_use_the_searchable_name() {
        let json = json!([{"tagName": "landscape", "name_en": "Landscape", "type": 0,
            "post_count": 3798122}]);
        let suggestions = adapter().parse_suggestions(&json).unwrap();
        assert_eq!(suggestions[0].value, "landscape");
        assert_eq!(
            suggestions[0].post_count_decimal.as_deref(),
            Some("3798122")
        );
    }
}
