//! Zerochan through its public read-only interface: RSS listings, JSON entry
//! details and tag suggestions, without an account.
//!
//! Listings come from the RSS form of a gallery page. Its JSON form answers
//! HTTP 500 with HTML appended after the document, so it is not used. An RSS
//! item carries the original's dimensions, a 240 px AVIF thumbnail and a
//! 600 px JPEG sample, but neither the original's URL nor a rating; the
//! original is read from the entry's JSON when a post is opened or saved.

use crate::api::booru_models::{
    BooruTagSuggestion, ContentRating, MediaVariantKind, SortOrder, TagCategory,
};
use crate::booru::adapter::{BooruAdapter, RequestContext};
use crate::booru::adapters::common::validate_media_hosts;
use crate::booru::adapters::common::{media, parse_json, string, unsigned, unsigned32};
use crate::booru::error::{BooruError, BooruErrorCode, BooruResult};
use crate::booru::model::{Post, PostFlags, PostId, PostPage, SearchQuery, Tag};
use crate::booru::network::{RequestSpec, ResponseKind};
use crate::booru::source::SourceDefinition;
use async_trait::async_trait;
use serde_json::Value;
use std::path::Path;

/// Entries per listing page, the most an RSS page returns.
pub const PAGE_SIZE: u32 = 100;

/// The last page a client without an account may request; the next one is
/// answered with HTTP 403 "Page number too high", whatever the page size.
pub const LAST_ANONYMOUS_PAGE: u32 = 100;

/// Message key of a refusal the site gives to clients it takes for crawlers.
pub const ANONYMOUS_ACCESS_REFUSED: &str = "booru.error.anonymousAccessRefused";

/// Message key of a listing page past the anonymous page limit.
pub const PAGE_LIMIT_REACHED: &str = "booru.error.pageLimitReached";

const MEDIA_NAMESPACE: &str = "http://search.yahoo.com/mrss/";
const ATOM_NAMESPACE: &str = "http://www.w3.org/2005/Atom";
const INSTALLATION_ID_FILE: &str = "zerochan-installation-id";
const PROJECT_URL: &str = "https://github.com/normalllll/BooruFlow";

pub struct ZerochanAdapter {
    definition: SourceDefinition,
}

impl ZerochanAdapter {
    pub fn new(definition: SourceDefinition) -> Self {
        Self { definition }
    }

    fn invalid(&self) -> BooruError {
        BooruError::invalid_response(self.definition.id)
    }

    fn list_request(&self, query: &SearchQuery, page: u32) -> BooruResult<RequestSpec> {
        let tags = query_tags(&query.text);
        let path = gallery_path(&tags);
        let url = reqwest::Url::parse(&format!("{}/{path}", self.definition.api_base))
            .map_err(|_| BooruError::invalid_request(Some(self.definition.id)))?;
        let mut spec = RequestSpec::get(url, ResponseKind::Html);
        spec.query = vec![
            ("p".to_owned(), page.to_string()),
            ("l".to_owned(), PAGE_SIZE.to_string()),
        ];
        // The site-wide gallery is ordered by recency and answers any `s` with
        // an empty page; a tag gallery is ordered by popularity unless told.
        if !tags.is_empty() {
            spec.query
                .push(("s".to_owned(), sort_parameter(query.sort)?.to_owned()));
        }
        spec.query.push(("xml".to_owned(), String::new()));
        Ok(spec)
    }

    /// The posts of an RSS page and whether the page links a next one.
    fn parse_listing(&self, bytes: &[u8]) -> BooruResult<(Vec<Post>, bool)> {
        let text = std::str::from_utf8(bytes).map_err(|_| self.invalid())?;
        let document = roxmltree::Document::parse(text).map_err(|_| self.invalid())?;
        let root = document.root_element();
        if !root.has_tag_name("rss") {
            return Err(self.invalid());
        }
        let channel = child(root, "", "channel").ok_or_else(|| self.invalid())?;
        let has_next = channel.children().any(|node| {
            node.has_tag_name((ATOM_NAMESPACE, "link")) && node.attribute("rel") == Some("next")
        });
        let posts = channel
            .children()
            .filter(|node| node.has_tag_name("item"))
            .map(|item| self.parse_item(item))
            .collect::<BooruResult<Vec<_>>>()?;
        Ok((posts, has_next))
    }

    fn parse_item(&self, item: roxmltree::Node) -> BooruResult<Post> {
        let link = child_text(item, "", "guid").or_else(|| child_text(item, "", "link"));
        let id = link
            .as_deref()
            .and_then(post_id_from_link)
            .ok_or_else(|| self.invalid())?;
        let content = child(item, MEDIA_NAMESPACE, "content");
        let width = content.and_then(|node| dimension(node.attribute("width")));
        let height = content.and_then(|node| dimension(node.attribute("height")));
        let mut variants = Vec::new();
        if let Some(item) = media(
            MediaVariantKind::Preview,
            child(item, MEDIA_NAMESPACE, "thumbnail")
                .and_then(|node| node.attribute("url"))
                .map(str::to_owned),
            None,
            None,
            None,
            None,
            None,
            None,
        ) {
            variants.push(item);
        }
        // `width` and `height` here describe the original, not this sample.
        if let Some(item) = media(
            MediaVariantKind::Sample,
            content
                .and_then(|node| node.attribute("url"))
                .map(str::to_owned),
            None,
            None,
            None,
            None,
            None,
            None,
        ) {
            variants.push(item);
        }
        if variants.is_empty() {
            return Err(self.invalid());
        }
        validate_media_hosts(&self.definition, &variants)?;
        let keywords = child_text(item, MEDIA_NAMESPACE, "keywords").unwrap_or_default();
        let primary = child_text(item, MEDIA_NAMESPACE, "title");
        Ok(Post {
            source_id: self.definition.id.to_owned(),
            width,
            height,
            original_file_size: None,
            original_file_extension: None,
            original_checksum: None,
            author: None,
            web_url: Some(format!("{}/{id}", self.definition.web_base)),
            id: PostId(id),
            rating: ContentRating::Unknown,
            score: None,
            created_at_iso8601: None,
            source_url: None,
            tags: tags(primary.as_deref(), keywords.split(',')),
            media: variants,
            flags: PostFlags::default(),
        })
    }

    fn parse_entry(&self, bytes: &[u8]) -> BooruResult<Post> {
        let value = parse_json(self.definition.id, bytes)?;
        let id = unsigned(&value, "id")
            .filter(|id| *id > 0)
            .ok_or_else(|| self.invalid())?
            .to_string();
        let width = unsigned32(&value, "width");
        let height = unsigned32(&value, "height");
        let mut variants = Vec::new();
        for (kind, key) in [
            (MediaVariantKind::Thumbnail, "small"),
            (MediaVariantKind::Preview, "medium"),
            (MediaVariantKind::Sample, "large"),
        ] {
            if let Some(item) = media(
                kind,
                string(&value, key),
                None,
                None,
                None,
                None,
                None,
                None,
            ) {
                variants.push(item);
            }
        }
        // `size` is rounded and differs from the served file's length, and a
        // known original size is what a download is checked against, so it
        // is left out. `hash` is the MD5 of the file `full` serves.
        if let Some(item) = media(
            MediaVariantKind::Original,
            string(&value, "full"),
            width,
            height,
            None,
            None,
            None,
            string(&value, "hash"),
        ) {
            variants.push(item);
        }
        if variants.is_empty() {
            return Err(self.invalid());
        }
        validate_media_hosts(&self.definition, &variants)?;
        let primary = string(&value, "primary");
        let names = value
            .get("tags")
            .and_then(Value::as_array)
            .map(|tags| tags.iter().filter_map(Value::as_str).collect::<Vec<_>>())
            .unwrap_or_default();
        let original = variants
            .iter()
            .find(|item| item.kind == MediaVariantKind::Original);
        Ok(Post {
            source_id: self.definition.id.to_owned(),
            width,
            height,
            original_file_size: None,
            original_file_extension: original.and_then(|item| item.extension.clone()),
            original_checksum: original.and_then(|item| item.checksum.clone()),
            author: None,
            web_url: Some(format!("{}/{id}", self.definition.web_base)),
            id: PostId(id),
            rating: ContentRating::Unknown,
            score: None,
            created_at_iso8601: None,
            source_url: string(&value, "source").filter(|url| is_web_url(url)),
            tags: tags(primary.as_deref(), names),
            media: variants,
            flags: PostFlags::default(),
        })
    }

    fn parse_suggestions(&self, bytes: &[u8]) -> BooruResult<Vec<BooruTagSuggestion>> {
        let value = parse_json(self.definition.id, bytes)?;
        let suggestions = value
            .get("suggestions")
            .and_then(Value::as_array)
            .ok_or_else(|| self.invalid())?;
        let mut seen = std::collections::HashSet::new();
        Ok(suggestions
            .iter()
            .filter_map(|item| {
                let label = string(item, "value")?.trim().to_owned();
                let value = tag_name(&label)?;
                seen.insert(value.clone()).then(|| BooruTagSuggestion {
                    value,
                    label,
                    category: suggestion_category(string(item, "type").as_deref()),
                    post_count_decimal: unsigned(item, "total").map(|total| total.to_string()),
                })
            })
            .collect())
    }
}

#[async_trait]
impl BooruAdapter for ZerochanAdapter {
    fn definition(&self) -> &SourceDefinition {
        &self.definition
    }

    async fn search(&self, ctx: &RequestContext, query: SearchQuery) -> BooruResult<PostPage> {
        if !query.ratings.is_empty() && !query.ratings.contains(&ContentRating::Unknown) {
            return Err(BooruError::invalid_request(Some(self.definition.id)));
        }
        let page = parse_cursor(query.cursor.as_deref())?;
        let spec = self.list_request(&query, page)?;
        let response = match ctx.runtime.execute(&self.definition, spec).await {
            Ok(response) => response,
            // A tag the site does not know has no gallery, and the page after
            // the anonymous limit cannot be read: both end the results.
            Err(error) if is_end_of_results(&error) => {
                return Ok(PostPage {
                    items: Vec::new(),
                    next_cursor: None,
                    exhausted: true,
                })
            }
            Err(error) => return Err(error),
        };
        let (items, has_next) = self.parse_listing(&response.body)?;
        let exhausted = !has_next || items.is_empty() || page >= LAST_ANONYMOUS_PAGE;
        Ok(PostPage {
            items,
            next_cursor: (!exhausted).then(|| (page + 1).to_string()),
            exhausted,
        })
    }

    async fn get_post(&self, ctx: &RequestContext, id: &PostId) -> BooruResult<Post> {
        if !is_post_id(&id.0) {
            return Err(BooruError::invalid_request(Some(self.definition.id)));
        }
        let url = reqwest::Url::parse(&format!("{}/{}", self.definition.api_base, id.0))
            .map_err(|_| BooruError::invalid_request(Some(self.definition.id)))?;
        let mut spec = RequestSpec::get(url, ResponseKind::Json);
        spec.query = vec![("json".to_owned(), String::new())];
        let response = ctx.runtime.execute(&self.definition, spec).await?;
        let post = self.parse_entry(&response.body)?;
        if post.id != *id {
            return Err(self.invalid());
        }
        Ok(post)
    }

    async fn autocomplete(
        &self,
        ctx: &RequestContext,
        text: &str,
    ) -> BooruResult<Vec<BooruTagSuggestion>> {
        let text = text.trim().replace('_', " ");
        if text.is_empty() {
            return Err(BooruError::invalid_request(Some(self.definition.id)));
        }
        let url = reqwest::Url::parse(&format!("{}/suggest", self.definition.api_base))
            .map_err(|_| BooruError::invalid_request(Some(self.definition.id)))?;
        let mut spec = RequestSpec::get(url, ResponseKind::Json);
        spec.query = vec![("q".to_owned(), text), ("json".to_owned(), String::new())];
        let response = ctx.runtime.execute(&self.definition, spec).await?;
        self.parse_suggestions(&response.body)
    }
}

/// The `s` parameter of a tag gallery for a sort.
pub fn sort_parameter(sort: SortOrder) -> BooruResult<&'static str> {
    match sort {
        SortOrder::Latest => Ok("id"),
        SortOrder::Favorites => Ok("fav"),
        _ => Err(BooruError::invalid_request(Some("zerochan"))),
    }
}

/// The tags of a query. Zerochan tag names hold spaces, which BooruFlow
/// writes as underscores so that a query stays a space-separated tag list.
pub fn query_tags(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|tag| tag.replace('_', " "))
        .collect()
}

/// The gallery path of a tag list: tags joined by commas, each form-encoded,
/// so a space becomes `+` and a slash or comma inside a name stays one tag.
pub fn gallery_path(tags: &[String]) -> String {
    tags.iter()
        .map(|tag| url::form_urlencoded::byte_serialize(tag.as_bytes()).collect::<String>())
        .collect::<Vec<_>>()
        .join(",")
}

/// The name BooruFlow uses for a Zerochan tag.
fn tag_name(name: &str) -> Option<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join("_");
    (!name.is_empty()).then_some(name)
}

/// Post tags, the entry's primary tag first. RSS wraps the keyword list
/// across lines inside names, so whitespace runs are folded first.
fn tags<'a>(primary: Option<&'a str>, names: impl IntoIterator<Item = &'a str>) -> Vec<Tag> {
    let mut seen = std::collections::HashSet::new();
    primary
        .into_iter()
        .chain(names)
        .filter_map(tag_name)
        .filter(|name| seen.insert(name.to_lowercase()))
        .map(|name| Tag {
            name,
            category: TagCategory::General,
        })
        .collect()
}

/// A suggestion's category from its comma-separated `type`, such as
/// `Series,Visual Novel`.
fn suggestion_category(kind: Option<&str>) -> TagCategory {
    let kinds = kind
        .unwrap_or_default()
        .split(',')
        .map(|kind| kind.trim().to_ascii_lowercase())
        .collect::<Vec<_>>();
    let any = |names: &[&str]| kinds.iter().any(|kind| names.contains(&kind.as_str()));
    if any(&["character"]) {
        TagCategory::Character
    } else if any(&["mangaka", "artist", "studio"]) {
        TagCategory::Artist
    } else if any(&[
        "series",
        "game",
        "visual novel",
        "source",
        "artbook",
        "franchise",
        "movie",
        "magazine",
    ]) {
        TagCategory::Copyright
    } else if any(&["meta"]) {
        TagCategory::Meta
    } else {
        TagCategory::General
    }
}

fn is_end_of_results(error: &BooruError) -> bool {
    error.user_message_key == PAGE_LIMIT_REACHED || error.http_status == Some(404)
}

/// Gives a failed Zerochan response the meaning its body states. A refusal
/// of anonymous crawlers comes as HTTP 503 or 403 with a plain-text notice.
pub fn refine_error(mut error: BooruError, body: &[u8]) -> BooruError {
    let text = String::from_utf8_lossy(&body[..body.len().min(4096)]).to_ascii_lowercase();
    if text.contains("crawlers are not permitted") {
        let refused = BooruError::new(
            BooruErrorCode::PermissionDenied,
            error.source_id.as_deref(),
            ANONYMOUS_ACCESS_REFUSED,
        );
        return BooruError {
            http_status: error.http_status,
            retry_after_seconds: error.retry_after_seconds,
            ..refused
        };
    }
    if error.http_status == Some(403) && text.contains("page number too high") {
        error.user_message_key = PAGE_LIMIT_REACHED.to_owned();
    }
    error
}

/// The User-Agent sent to Zerochan, which asks every client to name itself.
/// Without an account there is no username to give, so the client names the
/// project and a random identifier of this installation instead.
pub fn user_agent(product: &str, installation_id: &str) -> String {
    format!("{product} (anonymous installation {installation_id}; +{PROJECT_URL})")
}

/// A random identifier of this installation, kept in the app's support
/// directory so that it outlives restarts, upgrades and cleared caches. It is
/// made only for Zerochan and is derived from nothing on the device.
///
/// An identifier is returned only once it is on disk: one that could not be
/// kept would change at the next start, so the caller gets the error instead.
/// The file appears in one step, and when several engines create it at once
/// they all end up with the one that landed first.
pub fn installation_id(support_directory: &Path) -> std::io::Result<String> {
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let path = support_directory.join(INSTALLATION_ID_FILE);
    if let Some(id) = read_installation_id(&path)? {
        return Ok(id);
    }
    let _writing = WRITING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    read_or_store_installation_id(support_directory)
}

/// Reads the identifier, or stores a new one. Safe against other processes
/// doing the same: the first file to land is kept.
fn read_or_store_installation_id(support_directory: &Path) -> std::io::Result<String> {
    use std::io::{Error, ErrorKind, Write};

    let path = support_directory.join(INSTALLATION_ID_FILE);
    if let Some(id) = read_installation_id(&path)? {
        return Ok(id);
    }
    std::fs::create_dir_all(support_directory)?;
    let id = new_installation_id()?;
    let mut file = tempfile::NamedTempFile::new_in(support_directory)?;
    file.write_all(id.as_bytes())?;
    file.as_file().sync_all()?;
    match file.persist_noclobber(&path) {
        Ok(_) => {}
        Err(error) if error.error.kind() == ErrorKind::AlreadyExists => {
            if let Some(existing) = read_installation_id(&path)? {
                return Ok(existing);
            }
            // The file there holds no identifier; replace it whole.
            error.file.persist(&path).map_err(|error| error.error)?;
        }
        Err(error) => return Err(error.error),
    }
    // What is on disk is what later starts will read.
    read_installation_id(&path)?
        .ok_or_else(|| Error::new(ErrorKind::InvalidData, "installation identifier not kept"))
}

/// The identifier in the file, or `None` when there is no file or it holds
/// no identifier. Other read failures are errors, so that a file that exists
/// but cannot be read is never replaced.
fn read_installation_id(path: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let id = text.trim();
            Ok(is_installation_id(id).then(|| id.to_owned()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn new_installation_id() -> std::io::Result<String> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(std::io::Error::other)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn is_installation_id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn parse_cursor(cursor: Option<&str>) -> BooruResult<u32> {
    match cursor {
        None => Ok(1),
        Some(cursor) => cursor
            .parse::<u32>()
            .ok()
            .filter(|page| (1..=LAST_ANONYMOUS_PAGE).contains(page))
            .ok_or_else(|| BooruError::invalid_request(Some("zerochan"))),
    }
}

fn is_post_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 12
        && !value.starts_with('0')
        && value.bytes().all(|byte| byte.is_ascii_digit())
}

/// The entry ID of an item link such as `http://www.zerochan.net/4743249`.
fn post_id_from_link(link: &str) -> Option<String> {
    let url = url::Url::parse(link.trim()).ok()?;
    if !url
        .host_str()
        .is_some_and(|host| host == "zerochan.net" || host.ends_with(".zerochan.net"))
    {
        return None;
    }
    let id = url.path().trim_start_matches('/');
    is_post_id(id).then(|| id.to_owned())
}

fn is_web_url(value: &str) -> bool {
    url::Url::parse(value).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

fn dimension(value: Option<&str>) -> Option<u32> {
    value?.trim().parse::<u32>().ok().filter(|value| *value > 0)
}

fn child<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    namespace: &str,
    name: &str,
) -> Option<roxmltree::Node<'a, 'input>> {
    node.children().find(|child| {
        child.is_element()
            && child.tag_name().name() == name
            && child.tag_name().namespace().unwrap_or_default() == namespace
    })
}

fn child_text(node: roxmltree::Node, namespace: &str, name: &str) -> Option<String> {
    let text = child(node, namespace, name)?
        .text()?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::booru_models::{ChecksumAlgorithm, MediaType};
    use crate::booru::source::builtin_sources;

    const PAGE: &[u8] = include_bytes!("fixtures/zerochan_scenery_page.xml");
    const ENTRY: &[u8] = include_bytes!("fixtures/zerochan_4740812.json");
    const SUGGESTIONS: &[u8] = include_bytes!("fixtures/zerochan_suggest_scener.json");

    fn adapter() -> ZerochanAdapter {
        ZerochanAdapter::new(
            builtin_sources()
                .into_iter()
                .find(|source| source.id == "zerochan")
                .unwrap(),
        )
    }

    fn query(text: &str, sort: SortOrder) -> SearchQuery {
        SearchQuery {
            text: text.into(),
            sort,
            ratings: vec![],
            page_size: 40,
            cursor: None,
        }
    }

    fn url(spec: RequestSpec) -> String {
        let mut url = spec.url;
        for (key, value) in &spec.query {
            url.query_pairs_mut().append_pair(key, value);
        }
        url.to_string()
    }

    #[test]
    fn listings_read_the_rss_gallery_of_the_tags() {
        let adapter = adapter();
        assert_eq!(
            url(adapter
                .list_request(&query("Scenery", SortOrder::Latest), 2)
                .unwrap()),
            "https://www.zerochan.net/Scenery?p=2&l=100&s=id&xml="
        );
        assert_eq!(
            url(adapter
                .list_request(&query("Fate/stay_night  Blue_Sky", SortOrder::Favorites), 1)
                .unwrap()),
            "https://www.zerochan.net/Fate%2Fstay+night,Blue+Sky?p=1&l=100&s=fav&xml="
        );
        // The site-wide gallery takes no sort parameter.
        assert_eq!(
            url(adapter
                .list_request(&query("", SortOrder::Latest), 1)
                .unwrap()),
            "https://www.zerochan.net/?p=1&l=100&xml="
        );
        assert!(adapter
            .list_request(&query("sky", SortOrder::Random), 1)
            .is_err());
    }

    #[test]
    fn rss_items_carry_original_dimensions_and_preview_files_only() {
        let (posts, has_next) = adapter().parse_listing(PAGE).unwrap();
        assert!(has_next);
        assert_eq!(posts.len(), 3);
        let post = posts[0].clone().into_api();
        assert_eq!(post.post_id, "4743249");
        assert_eq!((post.width, post.height), (Some(3876), Some(3186)));
        assert_eq!(post.rating, ContentRating::Unknown);
        assert_eq!(
            post.web_url.as_deref(),
            Some("https://www.zerochan.net/4743249")
        );
        let kinds = post
            .media
            .iter()
            .map(|media| media.kind)
            .collect::<Vec<_>>();
        assert_eq!(kinds, [MediaVariantKind::Preview, MediaVariantKind::Sample]);
        assert_eq!(
            post.media[0].url,
            "https://s3.zerochan.net/240/49/14/4743249.avif"
        );
        assert_eq!(post.media[0].media_type, Some(MediaType::Avif));
        assert_eq!(
            post.media[1].url,
            "https://s1.zerochan.net/600/49/14/4743249.jpg"
        );
        // The listed size belongs to the original, not to the sample.
        assert_eq!((post.media[1].width, post.media[1].height), (None, None));
        assert!(post.original_checksum.is_none());
        assert!(post.original_file_size_decimal.is_none());
        let names = post
            .tags
            .iter()
            .map(|tag| tag.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names[0], "Granblue_Fantasy");
        // Names the feed wraps across lines are joined again.
        assert!(names.contains(&"No_People"));
        assert!(names.contains(&"Granblue_Fantasy_-_Graphic_Archive"));
        assert_eq!(
            names
                .iter()
                .filter(|name| **name == "Granblue_Fantasy")
                .count(),
            1
        );
    }

    #[test]
    fn last_and_empty_pages_have_no_next_link() {
        let page = br#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:media="http://search.yahoo.com/mrss/" xmlns:atom="http://www.w3.org/2005/Atom">
<channel><title>Page 1 - Zerochan Anime Image Board</title></channel></rss>"#;
        let (posts, has_next) = adapter().parse_listing(page).unwrap();
        assert!(posts.is_empty() && !has_next);
        assert!(adapter()
            .parse_listing(b"<html><body>error</body></html>")
            .is_err());
        assert!(adapter().parse_listing(b"{\"items\":[]}").is_err());
    }

    #[test]
    fn items_outside_the_site_are_rejected() {
        let page = String::from_utf8(PAGE.to_vec())
            .unwrap()
            .replace("https://s1.zerochan.net/600", "https://example.com/600");
        assert!(adapter().parse_listing(page.as_bytes()).is_err());
        let page = String::from_utf8(PAGE.to_vec())
            .unwrap()
            .replace("https://s3.zerochan.net/240", "http://s3.zerochan.net/240");
        assert!(adapter().parse_listing(page.as_bytes()).is_err());
    }

    #[test]
    fn entries_add_the_original_with_its_md5_but_not_its_rounded_size() {
        let post = adapter().parse_entry(ENTRY).unwrap().into_api();
        assert_eq!(post.post_id, "4740812");
        assert_eq!((post.width, post.height), (Some(1051), Some(1600)));
        let original = post
            .media
            .iter()
            .find(|media| media.kind == MediaVariantKind::Original)
            .unwrap();
        assert_eq!(
            original.url,
            "https://static.zerochan.net/Sakimori.full.4740812.jpg"
        );
        assert_eq!((original.width, original.height), (Some(1051), Some(1600)));
        assert_eq!(original.byte_length_decimal, None);
        assert_eq!(original.media_type, Some(MediaType::Jpeg));
        let checksum = original.checksum.clone().unwrap();
        assert_eq!(checksum.algorithm, ChecksumAlgorithm::Md5);
        assert_eq!(checksum.value, "8a773a045842a28091ecf1dc856c8aa0");
        assert_eq!(post.original_file_size_decimal, None);
        assert_eq!(post.original_file_extension.as_deref(), Some("jpg"));
        assert_eq!(
            post.source_url.as_deref(),
            Some("https://www.pixiv.net/en/artworks/152804634")
        );
        assert_eq!(post.rating, ContentRating::Unknown);
        assert_eq!(post.tags[0].name, "Sakimori");
        assert!(post.tags.iter().any(|tag| tag.name == "Long_Hair"));
        let sample = post
            .media
            .iter()
            .find(|media| media.kind == MediaVariantKind::Sample)
            .unwrap();
        assert_eq!(
            sample.url,
            "https://s1.zerochan.net/Sakimori.600.4740812.jpg"
        );
    }

    #[test]
    fn saving_an_opened_post_checks_the_md5_and_not_a_length() {
        let post = adapter().parse_entry(ENTRY).unwrap().into_api();
        let original =
            crate::api::booru_engine::media_from_post(&post, MediaVariantKind::Original).unwrap();
        assert_eq!(original.byte_length, None);
        assert_eq!(
            original.checksum.map(|checksum| checksum.value).as_deref(),
            Some("8a773a045842a28091ecf1dc856c8aa0")
        );
        // A listed post holds no original, so saving it reads the entry first.
        let (posts, _) = adapter().parse_listing(PAGE).unwrap();
        let listed = posts[0].clone().into_api();
        assert!(
            crate::api::booru_engine::media_from_post(&listed, MediaVariantKind::Original)
                .is_none()
        );
    }

    #[test]
    fn entries_without_an_id_or_on_foreign_hosts_are_invalid() {
        assert!(adapter()
            .parse_entry(br#"{"full":"https://static.zerochan.net/a.full.1.jpg"}"#)
            .is_err());
        assert!(adapter()
            .parse_entry(br#"{"id":1,"full":"https://evil.example/a.full.1.jpg"}"#)
            .is_err());
    }

    #[test]
    fn suggestions_use_tag_names_counts_and_categories() {
        let suggestions = adapter().parse_suggestions(SUGGESTIONS).unwrap();
        let values = suggestions
            .iter()
            .map(|item| item.value.as_str())
            .collect::<Vec<_>>();
        // The alias entry repeats "Scenery" and is listed once.
        assert_eq!(
            values,
            [
                "Scenery",
                "Scenery_Focus",
                "Scenery6_-girls_momentaly_romance-",
                "Haikei、Natsu_ni_Oboreru"
            ]
        );
        assert_eq!(suggestions[1].label, "Scenery Focus");
        assert_eq!(suggestions[0].post_count_decimal.as_deref(), Some("18431"));
        assert_eq!(suggestions[0].category, TagCategory::General);
        assert_eq!(suggestions[2].category, TagCategory::Copyright);
        assert_eq!(
            suggestion_category(Some("Character")),
            TagCategory::Character
        );
        assert_eq!(suggestion_category(Some("Mangaka")), TagCategory::Artist);
        assert_eq!(
            suggestion_category(Some("Series,Visual Novel")),
            TagCategory::Copyright
        );
        assert_eq!(suggestion_category(Some("Meta")), TagCategory::Meta);
    }

    #[test]
    fn cursors_stop_at_the_anonymous_page_limit() {
        assert_eq!(parse_cursor(None).unwrap(), 1);
        assert_eq!(parse_cursor(Some("100")).unwrap(), 100);
        for cursor in ["0", "101", "-1", "2:seed", ""] {
            assert!(parse_cursor(Some(cursor)).is_err(), "{cursor}");
        }
    }

    #[test]
    fn refusals_and_the_page_limit_are_told_apart() {
        let status = |code: u16| {
            BooruError::new(
                BooruErrorCode::PermissionDenied,
                Some("zerochan"),
                "booru.error.permissionDenied",
            )
            .with_http_status(u32::from(code))
        };
        let refused = refine_error(
            BooruError::new(
                BooruErrorCode::SourceUnavailable,
                Some("zerochan"),
                "booru.error.sourceUnavailable",
            )
            .with_http_status(503),
            b"Crawlers are not permitted on this site.\nDid not expect to see this message?",
        );
        assert_eq!(refused.code, BooruErrorCode::PermissionDenied);
        assert_eq!(refused.user_message_key, ANONYMOUS_ACCESS_REFUSED);
        assert_eq!(refused.http_status, Some(503));
        let limit = refine_error(status(403), b"{\n<div>Page number too high</div>\n}");
        assert_eq!(limit.user_message_key, PAGE_LIMIT_REACHED);
        assert!(is_end_of_results(&limit));
        let other = refine_error(status(403), b"Forbidden");
        assert_eq!(other.user_message_key, "booru.error.permissionDenied");
        assert!(!is_end_of_results(&other));
        assert!(is_end_of_results(&status(404)));
    }

    #[test]
    fn user_agent_names_the_product_and_an_anonymous_installation() {
        let agent = user_agent("BooruFlow/0.14.0", "0123456789abcdef0123456789abcdef");
        assert_eq!(
            agent,
            "BooruFlow/0.14.0 (anonymous installation 0123456789abcdef0123456789abcdef; \
             +https://github.com/normalllll/BooruFlow)"
        );
        assert!(reqwest::header::HeaderValue::from_str(&agent).is_ok());
    }

    #[test]
    fn installation_id_is_random_and_kept_in_the_support_directory() {
        let first = tempfile::tempdir().unwrap();
        let id = installation_id(first.path()).unwrap();
        assert!(is_installation_id(&id));
        assert_eq!(installation_id(first.path()).unwrap(), id);
        assert_eq!(
            std::fs::read_to_string(first.path().join(INSTALLATION_ID_FILE)).unwrap(),
            id
        );
        let second = tempfile::tempdir().unwrap();
        assert_ne!(installation_id(second.path()).unwrap(), id);
        // A damaged file is replaced by a fresh identifier that then stays.
        std::fs::write(first.path().join(INSTALLATION_ID_FILE), "").unwrap();
        let replaced = installation_id(first.path()).unwrap();
        assert!(is_installation_id(&replaced));
        assert_eq!(installation_id(first.path()).unwrap(), replaced);
        // No temporary files are left behind.
        assert_eq!(std::fs::read_dir(first.path()).unwrap().count(), 1);
    }

    #[test]
    fn an_identifier_that_cannot_be_kept_is_not_handed_out() {
        let parent = tempfile::tempdir().unwrap();
        // The support directory's place is taken by a file, so nothing can be
        // stored under it.
        let blocked = parent.path().join("support");
        std::fs::write(&blocked, "").unwrap();
        assert!(installation_id(&blocked).is_err());
        assert!(installation_id(&blocked).is_err());
        // Once storage works, the identifier made then is the one that stays.
        std::fs::remove_file(&blocked).unwrap();
        let id = installation_id(&blocked).unwrap();
        assert_eq!(installation_id(&blocked).unwrap(), id);
    }

    #[test]
    fn engines_starting_together_share_one_identifier() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().to_path_buf();
        let start = std::sync::Arc::new(std::sync::Barrier::new(8));
        let ids = (0..8)
            .map(|_| {
                let (path, start) = (path.clone(), start.clone());
                // Without the in-process lock, as separate app processes would.
                std::thread::spawn(move || {
                    start.wait();
                    read_or_store_installation_id(&path).unwrap()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(ids.len(), 1);
        assert_eq!(
            std::fs::read_to_string(path.join(INSTALLATION_ID_FILE)).unwrap(),
            *ids.iter().next().unwrap()
        );
    }

    #[tokio::test]
    #[ignore = "requests public Zerochan pages of the Scenery tag; no pictures"]
    async fn live_scenery_pages_details_and_suggestions() {
        use crate::api::booru_models::{BooruEngineConfig, NetworkFallbackMode};
        use crate::booru::auth::SessionStore;
        use crate::booru::network::NetworkRuntime;
        use std::sync::Arc;

        rustls::crypto::ring::default_provider()
            .install_default()
            .ok();
        let support = tempfile::tempdir().unwrap();
        let sources = builtin_sources();
        let runtime = NetworkRuntime::new(
            BooruEngineConfig {
                app_support_directory: support.path().to_string_lossy().into_owned(),
                proxy_url: None,
                fallback_mode: NetworkFallbackMode::Off,
                dns_provider: crate::api::booru_models::RouteProvider::UncensoredDns,
                user_agent: format!("BooruFlow/{}", env!("CARGO_PKG_VERSION")),
                custom_sources: Vec::new(),
            },
            &sources,
            Arc::new(SessionStore::default()),
        )
        .unwrap();
        let ctx = RequestContext {
            runtime: Arc::new(runtime),
        };
        let adapter = adapter();
        let first = adapter
            .search(&ctx, query("Scenery", SortOrder::Latest))
            .await
            .unwrap();
        assert_eq!(first.items.len(), PAGE_SIZE as usize);
        assert_eq!(first.next_cursor.as_deref(), Some("2"));
        let mut next = query("Scenery", SortOrder::Latest);
        next.cursor = first.next_cursor.clone();
        let second = adapter.search(&ctx, next).await.unwrap();
        let first_ids = first.items.iter().map(|post| &post.id).collect::<Vec<_>>();
        assert!(second
            .items
            .iter()
            .all(|post| !first_ids.contains(&&post.id)));
        let popular = adapter
            .search(&ctx, query("Scenery", SortOrder::Favorites))
            .await
            .unwrap();
        assert_ne!(popular.items[0].id, first.items[0].id);
        let mut last = query("Scenery", SortOrder::Latest);
        last.cursor = Some(LAST_ANONYMOUS_PAGE.to_string());
        let last = adapter.search(&ctx, last).await.unwrap();
        assert!(last.exhausted && last.next_cursor.is_none());
        let missing = adapter
            .search(&ctx, query("No_Such_Tag_Qwzx_Booruflow", SortOrder::Latest))
            .await
            .unwrap();
        assert!(missing.items.is_empty() && missing.exhausted);
        let listed = &first.items[0];
        let detail = adapter.get_post(&ctx, &listed.id).await.unwrap();
        assert_eq!((detail.width, detail.height), (listed.width, listed.height));
        let original = detail
            .media
            .iter()
            .find(|media| media.kind == MediaVariantKind::Original)
            .unwrap();
        assert!(original.url.starts_with("https://static.zerochan.net/"));
        assert!(original.checksum.is_some());
        let suggestions = adapter.autocomplete(&ctx, "Scener").await.unwrap();
        assert!(suggestions.iter().any(|item| item.value == "Scenery"));
        eprintln!(
            "zerochan: {} + {} posts, detail {}, {} suggestions",
            first.items.len(),
            second.items.len(),
            detail.id.0,
            suggestions.len()
        );
    }

    #[test]
    fn post_ids_come_from_zerochan_links_only() {
        assert_eq!(
            post_id_from_link("http://www.zerochan.net/4743249").as_deref(),
            Some("4743249")
        );
        assert_eq!(post_id_from_link("https://example.com/4743249"), None);
        assert_eq!(post_id_from_link("http://www.zerochan.net/Scenery"), None);
        assert!(!is_post_id("0123"));
        assert!(!is_post_id("../1"));
    }
}
