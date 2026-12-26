//! Opens the media files of a source, including those whose addresses are
//! signed and stop working after a while.
//!
//! Outside this layer a file is known by its canonical address: its URL
//! without the signature. It stays the same whenever the source signs the file
//! again, so caches, saved downloads and comparisons can rely on it, and a
//! signature is never stored. The signed address is looked up when the file is
//! opened, and the post is read again once the signature is missing, expired
//! or refused.

use super::download::{open_prepared, Range};
use crate::api::booru_download::PreparedDownload;
use crate::booru::adapter::{BooruAdapter, RequestContext};
use crate::booru::error::{BooruError, BooruErrorCode, BooruResult};
use crate::booru::model::{MediaVariant, PostId};
use crate::booru::source::{SignedMedia, SourceDefinition};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use url::Url;

/// Message key of a signed address the source no longer serves.
pub const MEDIA_EXPIRED: &str = "booru.error.mediaExpired";

/// Signed addresses kept in memory: a few dozen listing pages.
const CAPACITY: usize = 8192;

/// A signature this close to its end is replaced before it is used, so that a
/// transfer or a video does not start on one about to stop working.
const EXPIRY_MARGIN_SECONDS: i64 = 300;

impl SignedMedia {
    fn canonical(&self, url: &Url) -> Url {
        let mut canonical = url.clone();
        let kept = url
            .query_pairs()
            .filter(|(name, _)| !self.parameters.contains(&name.as_ref()))
            .map(|(name, value)| (name.into_owned(), value.into_owned()))
            .collect::<Vec<_>>();
        canonical.set_query(None);
        if !kept.is_empty() {
            canonical.query_pairs_mut().extend_pairs(kept);
        }
        canonical
    }

    fn is_signed(&self, url: &Url) -> bool {
        url.query_pairs()
            .any(|(name, _)| self.parameters.contains(&name.as_ref()))
    }

    fn expires_soon(&self, url: &Url, now: i64) -> bool {
        url.query_pairs()
            .find(|(name, _)| name == self.expiry_parameter)
            .and_then(|(_, value)| value.parse::<i64>().ok())
            .is_some_and(|expiry| expiry <= now.saturating_add(EXPIRY_MARGIN_SECONDS))
    }
}

/// The address of `url` that outlives its signature.
pub fn canonical_url(source: &SourceDefinition, url: &Url) -> Url {
    match &source.signed_media {
        Some(signing) => signing.canonical(url),
        None => url.clone(),
    }
}

/// Whether a redirect leads to the file the source serves instead of one whose
/// signature is no longer valid.
pub fn is_expired_redirect(source: &SourceDefinition, target: &Url) -> bool {
    source
        .signed_media
        .as_ref()
        .is_some_and(|signing| target.path() == signing.expired_path)
}

pub fn expired_error(source_id: &str) -> BooruError {
    BooruError::new(
        BooruErrorCode::MediaValidationFailed,
        Some(source_id),
        MEDIA_EXPIRED,
    )
}

/// The signed addresses last seen for canonical ones, oldest dropped first.
#[derive(Default)]
pub struct SignedAddresses {
    entries: Mutex<Entries>,
}

#[derive(Default)]
struct Entries {
    signed: HashMap<String, String>,
    order: VecDeque<String>,
}

impl SignedAddresses {
    /// Remembers the signatures of `media` and leaves canonical addresses.
    pub fn publish(&self, source: &SourceDefinition, media: &mut [MediaVariant]) {
        let Some(signing) = &source.signed_media else {
            return;
        };
        for item in media {
            let Ok(url) = Url::parse(&item.url) else {
                continue;
            };
            if !signing.is_signed(&url) {
                continue;
            }
            let canonical = signing.canonical(&url).to_string();
            let signed = std::mem::replace(&mut item.url, canonical.clone());
            self.remember(canonical, signed);
        }
    }

    fn remember(&self, canonical: String, signed: String) {
        let Ok(mut entries) = self.entries.lock() else {
            return;
        };
        if entries.signed.insert(canonical.clone(), signed).is_some() {
            return;
        }
        entries.order.push_back(canonical);
        if entries.order.len() > CAPACITY {
            if let Some(oldest) = entries.order.pop_front() {
                entries.signed.remove(&oldest);
            }
        }
    }

    #[cfg(test)]
    pub fn replace(&self, canonical: &str, signed: &str) {
        self.remember(canonical.to_owned(), signed.to_owned());
    }

    fn signed(&self, canonical: &str) -> Option<String> {
        self.entries.lock().ok()?.signed.get(canonical).cloned()
    }
}

/// One source's media, opened by canonical address.
pub struct MediaTransport<'a> {
    pub context: &'a RequestContext,
    pub adapter: &'a dyn BooruAdapter,
    pub addresses: &'a SignedAddresses,
}

impl MediaTransport<'_> {
    pub fn source(&self) -> &SourceDefinition {
        self.adapter.definition()
    }

    /// The address to request `url` of a post at. `refused` is a signed
    /// address the source has just turned down.
    pub async fn address(
        &self,
        post_id: &str,
        url: &str,
        refused: Option<&str>,
    ) -> BooruResult<String> {
        let source = self.source();
        let Some(signing) = &source.signed_media else {
            return Ok(url.to_owned());
        };
        let parsed = Url::parse(url).map_err(|_| BooruError::invalid_request(Some(source.id)))?;
        let canonical = signing.canonical(&parsed).to_string();
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        if let Some(signed) = self.addresses.signed(&canonical) {
            let usable = Url::parse(&signed).is_ok_and(|url| !signing.expires_soon(&url, now));
            if usable && refused != Some(signed.as_str()) {
                return Ok(signed);
            }
        }
        let mut media = self
            .adapter
            .post_media(self.context, &PostId(post_id.to_owned()))
            .await?;
        // Taken from this answer, whatever its expiry says: a device clock that
        // runs ahead must not make every address look expired.
        let signed = media.iter().find_map(|item| {
            let url = Url::parse(&item.url).ok()?;
            (signing.canonical(&url).as_str() == canonical).then(|| item.url.clone())
        });
        self.addresses.publish(source, &mut media);
        signed.ok_or_else(|| expired_error(source.id))
    }

    /// Opens a prepared file, once more with a new signature when the source
    /// refuses the one at hand.
    pub async fn open(
        &self,
        prepared: &PreparedDownload,
        throttle: bool,
        range: Option<Range<'_>>,
    ) -> BooruResult<reqwest::Response> {
        let runtime = &self.context.runtime;
        let source = self.source();
        if source.signed_media.is_none() {
            return open_prepared(runtime, source, prepared, throttle, range).await;
        }
        let mut signed = prepared.clone();
        signed.url = self.address(&prepared.post_id, &prepared.url, None).await?;
        match open_prepared(runtime, source, &signed, throttle, range).await {
            Err(error) if is_signature_refusal(&error) => {
                signed.url = self
                    .address(&prepared.post_id, &prepared.url, Some(&signed.url))
                    .await?;
                open_prepared(runtime, source, &signed, throttle, range).await
            }
            result => result,
        }
    }
}

fn is_signature_refusal(error: &BooruError) -> bool {
    error.user_message_key == MEDIA_EXPIRED || error.code == BooruErrorCode::PermissionDenied
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::booru_models::{
        BooruEngineConfig, MediaVariantKind, NetworkFallbackMode, RouteProvider,
    };
    use crate::booru::auth::SessionStore;
    use crate::booru::model::{Post, PostPage, SearchQuery};
    use crate::booru::network::NetworkRuntime;
    use crate::booru::source::builtin_sources;
    use async_trait::async_trait;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    const FILE: &str = "https://s.sankakucomplex.com/o/ab/cd/file.png";

    fn source(id: &str) -> SourceDefinition {
        builtin_sources().into_iter().find(|s| s.id == id).unwrap()
    }

    fn now() -> i64 {
        time::OffsetDateTime::now_utc().unix_timestamp()
    }

    fn media(url: String) -> MediaVariant {
        MediaVariant {
            kind: MediaVariantKind::Original,
            url,
            width: None,
            height: None,
            byte_length: None,
            media_type: None,
            extension: None,
            checksum: None,
        }
    }

    /// Signs the same file anew each time the post is read.
    struct Signing {
        definition: SourceDefinition,
        lifetime: i64,
        reads: AtomicUsize,
    }

    #[async_trait]
    impl BooruAdapter for Signing {
        fn definition(&self) -> &SourceDefinition {
            &self.definition
        }
        async fn search(&self, _: &RequestContext, _: SearchQuery) -> BooruResult<PostPage> {
            Err(self.unsupported())
        }
        async fn get_post(&self, _: &RequestContext, _: &PostId) -> BooruResult<Post> {
            Err(self.unsupported())
        }
        async fn post_media(
            &self,
            _: &RequestContext,
            _: &PostId,
        ) -> BooruResult<Vec<MediaVariant>> {
            let read = self.reads.fetch_add(1, Ordering::SeqCst) + 1;
            let expiry = now() + self.lifetime;
            Ok(vec![media(format!("{FILE}?e={expiry}&m=read{read}"))])
        }
    }

    struct Fixture {
        context: RequestContext,
        adapter: Signing,
        addresses: SignedAddresses,
        _directory: tempfile::TempDir,
    }

    impl Fixture {
        fn new(lifetime: i64) -> Self {
            let directory = tempfile::tempdir().unwrap();
            let runtime = NetworkRuntime::new(
                BooruEngineConfig {
                    app_support_directory: directory.path().to_string_lossy().into(),
                    proxy_url: None,
                    fallback_mode: NetworkFallbackMode::Off,
                    dns_provider: RouteProvider::UncensoredDns,
                    user_agent: "test-app".into(),
                    custom_sources: Vec::new(),
                },
                &builtin_sources(),
                Arc::new(SessionStore::default()),
            )
            .unwrap();
            Self {
                context: RequestContext {
                    runtime: Arc::new(runtime),
                },
                adapter: Signing {
                    definition: source("sankaku"),
                    lifetime,
                    reads: AtomicUsize::new(0),
                },
                addresses: SignedAddresses::default(),
                _directory: directory,
            }
        }
        fn transport(&self) -> MediaTransport<'_> {
            MediaTransport {
                context: &self.context,
                adapter: &self.adapter,
                addresses: &self.addresses,
            }
        }
        fn reads(&self) -> usize {
            self.adapter.reads.load(Ordering::SeqCst)
        }
    }

    #[test]
    fn canonical_addresses_drop_only_the_signature_of_signing_sources() {
        let url = Url::parse(&format!("{FILE}?e=1&expires=2&m=a&token=b&size=3")).unwrap();
        assert_eq!(
            canonical_url(&source("sankaku"), &url).as_str(),
            format!("{FILE}?size=3")
        );
        assert_eq!(canonical_url(&source("yande"), &url), url);
    }

    #[test]
    fn published_media_carries_no_signature() {
        let addresses = SignedAddresses::default();
        let signed = format!("{FILE}?e=1&m=a");
        let mut items = [media(signed.clone())];
        addresses.publish(&source("sankaku"), &mut items);
        assert_eq!(items[0].url, FILE);
        assert_eq!(addresses.signed(FILE), Some(signed.clone()));

        let mut items = [media(signed.clone())];
        addresses.publish(&source("yande"), &mut items);
        assert_eq!(items[0].url, signed);
    }

    #[test]
    fn the_oldest_addresses_are_dropped_first() {
        let addresses = SignedAddresses::default();
        for index in 0..=CAPACITY {
            addresses.remember(index.to_string(), "signed".into());
        }
        assert_eq!(addresses.signed("0"), None);
        assert!(addresses.signed("1").is_some());
        assert!(addresses.signed(&CAPACITY.to_string()).is_some());
    }

    #[test]
    fn only_the_expired_file_of_a_signing_source_is_an_expired_redirect() {
        let target = Url::parse("https://chan.sankakucomplex.com/expired.png?e=1&m=a").unwrap();
        assert!(is_expired_redirect(&source("sankaku"), &target));
        assert!(!is_expired_redirect(&source("yande"), &target));
        let other = Url::parse(FILE).unwrap();
        assert!(!is_expired_redirect(&source("sankaku"), &other));
    }

    #[tokio::test]
    async fn a_known_signature_is_used_until_it_expires_or_is_refused() {
        let fixture = Fixture::new(3600);
        let transport = fixture.transport();
        // Nothing is known after a restart, so the post is read.
        let first = transport.address("1", FILE, None).await.unwrap();
        assert!(first.ends_with("m=read1"));
        assert_eq!(transport.address("1", FILE, None).await.unwrap(), first);
        assert_eq!(fixture.reads(), 1);

        let second = transport.address("1", FILE, Some(&first)).await.unwrap();
        assert!(second.ends_with("m=read2"));
        // Another request refused with the old signature takes the new one.
        assert_eq!(
            transport.address("1", FILE, Some(&first)).await.unwrap(),
            second
        );
        assert_eq!(fixture.reads(), 2);

        let old = format!("{FILE}?e={}&m=old", now() + EXPIRY_MARGIN_SECONDS - 1);
        fixture.addresses.remember(FILE.into(), old);
        let third = transport.address("1", FILE, None).await.unwrap();
        assert!(third.ends_with("m=read3"));
    }

    #[tokio::test]
    async fn a_new_signature_is_used_even_when_the_clock_says_it_expired() {
        let fixture = Fixture::new(-3600);
        let address = fixture.transport().address("1", FILE, None).await.unwrap();
        assert!(address.ends_with("m=read1"));
    }

    #[tokio::test]
    async fn a_file_the_post_no_longer_lists_has_no_address() {
        let fixture = Fixture::new(3600);
        let error = fixture
            .transport()
            .address("1", "https://s.sankakucomplex.com/o/other.png", None)
            .await
            .unwrap_err();
        assert_eq!(error.user_message_key, MEDIA_EXPIRED);
    }
}
