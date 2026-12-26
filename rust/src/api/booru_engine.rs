use crate::api::booru_auth::{AuthSchema, AuthState, SourceCredentials, WebCookie};
use crate::api::booru_download::{
    DownloadEvent, DownloadRequest, MediaCancel, MediaFetchEvent, PreparedDownload, UgoiraExport,
};
use crate::api::booru_models::{
    BooruEngineConfig, BooruPost, BooruSource, BooruTagSuggestion, CustomSource, MediaRequest,
    MediaVariantKind, PostPage, RouteCacheState, SearchRequest, SortOrder,
};
use crate::api::web_challenge::{WebChallengeCandidate, WebChallengeOperation, WebChallengeState};
use crate::booru::adapter::{BooruAdapter, PreparedMedia, RequestContext};
use crate::booru::adapters::anime_pictures::AnimePicturesAdapter;
use crate::booru::adapters::danbooru::DanbooruAdapter;
use crate::booru::adapters::gelbooru::GelbooruAdapter;
use crate::booru::adapters::moebooru::MoebooruAdapter;
use crate::booru::adapters::sankaku::SankakuAdapter;
use crate::booru::adapters::wallhaven::WallhavenAdapter;
use crate::booru::adapters::zerochan::ZerochanAdapter;
use crate::booru::auth::credential::auth_schema;
use crate::booru::auth::SessionStore;
use crate::booru::custom_source;
use crate::booru::error::{BooruError, BooruErrorCode, BooruResult};
use crate::booru::media::download_control::{cancelled, DownloadControl};
use crate::booru::media::request::prepared_download;
use crate::booru::media::transcode::avif_to_png;
use crate::booru::media::transport::{canonical_url, MediaTransport, SignedAddresses};
use crate::booru::model::{MediaVariant, Post, PostId, SearchQuery};
use crate::booru::network::NetworkRuntime;
use crate::booru::registry::SourceRegistry;
use crate::booru::source::{builtin_sources, ProtocolFamily, SourceDefinition};
use crate::booru::web_challenge::{self, ChallengeCoordinator};
use crate::frb_generated::StreamSink;
use futures_util::StreamExt;
use std::collections::BTreeMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

pub struct BooruEngine {
    registry: SourceRegistry,
    sessions: Arc<SessionStore>,
    runtime: Arc<NetworkRuntime>,
    challenges: Arc<ChallengeCoordinator>,
    challenge_generation: u64,
    addresses: SignedAddresses,
    active_downloads: Mutex<BTreeMap<String, Arc<DownloadControl>>>,
}

pub fn validate_custom_source(source: CustomSource, others: Vec<CustomSource>) -> BooruResult<()> {
    let mut sources = others
        .into_iter()
        .filter(|known| known.id != source.id)
        .collect::<Vec<_>>();
    sources.push(source);
    custom_source::definitions(&sources).map(|_| ())
}

fn adapter_for(definition: SourceDefinition) -> Arc<dyn BooruAdapter> {
    match definition.family {
        ProtocolFamily::Moebooru => Arc::new(MoebooruAdapter::new(definition)),
        ProtocolFamily::Danbooru => Arc::new(DanbooruAdapter::new(definition)),
        ProtocolFamily::Gelbooru => Arc::new(GelbooruAdapter::new(definition)),
        ProtocolFamily::Wallhaven => Arc::new(WallhavenAdapter::new(definition)),
        ProtocolFamily::AnimePictures => Arc::new(AnimePicturesAdapter::new(definition)),
        ProtocolFamily::Zerochan => Arc::new(ZerochanAdapter::new(definition)),
        ProtocolFamily::Sankaku => Arc::new(SankakuAdapter::new(definition)),
    }
}

impl BooruEngine {
    pub fn new(config: BooruEngineConfig) -> BooruResult<Self> {
        let mut definitions = builtin_sources();
        definitions.extend(custom_source::definitions(&config.custom_sources)?);
        let challenges = ChallengeCoordinator::shared(&config.app_support_directory)?;
        let sessions = challenges.sessions.clone();
        let runtime = Arc::new(NetworkRuntime::new(config, &definitions, sessions.clone())?);
        let challenge_generation = challenges.attach_engine()?;
        let adapters = definitions.into_iter().map(adapter_for).collect();
        Ok(Self {
            registry: SourceRegistry::new(adapters)?,
            sessions,
            runtime,
            challenges,
            challenge_generation,
            addresses: SignedAddresses::default(),
            active_downloads: Mutex::new(BTreeMap::new()),
        })
    }

    fn definitions(&self) -> Vec<SourceDefinition> {
        self.registry
            .all()
            .map(|adapter| adapter.definition().clone())
            .collect()
    }

    pub fn list_sources(&self) -> Vec<BooruSource> {
        self.registry
            .all()
            .map(|adapter| adapter.definition().to_api())
            .collect()
    }

    /// The source website's first search page. App-only rating filters and the
    /// website's own account preferences may differ; credentials and API cursors
    /// are never included in this shareable URL.
    pub fn search_web_url(&self, request: SearchRequest) -> BooruResult<String> {
        let adapter = self.registry.get(&request.source_id)?;
        crate::booru::web_links::search_url(adapter.definition(), &request)
    }

    /// The website equivalent of a discovery feed, including its range/date.
    /// API pagination is deliberately omitted so the link opens at the start.
    pub fn feed_web_url(
        &self,
        request: crate::api::booru_models::FeedRequest,
    ) -> BooruResult<String> {
        let adapter = self.registry.get(&request.source_id)?;
        crate::booru::web_links::feed_url(adapter.definition(), &request)
    }

    pub fn web_challenge_state(&self, source_id: String) -> BooruResult<WebChallengeState> {
        self.registry.get(&source_id)?;
        self.challenges.info(&source_id)
    }

    pub fn begin_web_challenge(&self, source_id: String) -> BooruResult<WebChallengeOperation> {
        let adapter = self.registry.get(&source_id)?;
        let spec = web_challenge::rules::spec(adapter.definition())?;
        let lease = self.challenges.begin(
            &source_id,
            self.challenge_generation,
            std::time::Duration::from_secs(u64::from(spec.timeout_seconds)),
        )?;
        Ok(WebChallengeOperation {
            operation_id: lease.id,
            spec,
        })
    }

    pub fn cancel_web_challenge(&self, operation_id: String) -> BooruResult<()> {
        self.challenges.cancel(&operation_id)
    }

    pub async fn complete_web_challenge(
        &self,
        operation_id: String,
        candidate: WebChallengeCandidate,
    ) -> BooruResult<WebChallengeState> {
        if let Some(result) = self.challenges.committed(&operation_id)? {
            return Ok(result);
        }
        let lease = self
            .challenges
            .start_verifying(&operation_id, self.challenge_generation)?;
        let result = self.verify_and_commit_challenge(&lease, candidate).await;
        self.challenges.end_verifying(&operation_id);
        result
    }

    async fn verify_and_commit_challenge(
        &self,
        lease: &web_challenge::OperationLease,
        candidate: WebChallengeCandidate,
    ) -> BooruResult<WebChallengeState> {
        let material = web_challenge::material::ValidatedChallenge::new(&lease.source, candidate)?;
        let isolated = Arc::new(self.sessions.detached_with_challenge(material.clone())?);
        let context = RequestContext {
            runtime: Arc::new(self.runtime.with_sessions(isolated)),
        };
        let adapter = self.registry.get(&lease.source)?;
        let verification = adapter.search(
            &context,
            SearchQuery {
                text: String::new(),
                sort: SortOrder::Latest,
                ratings: vec![crate::api::booru_models::ContentRating::General],
                page_size: 1,
                cursor: None,
            },
        );
        let remaining = lease
            .deadline
            .saturating_duration_since(std::time::Instant::now())
            .min(std::time::Duration::from_secs(60));
        tokio::select! {
            biased;
            _ = lease.cancellation.cancelled() => return Err(web_challenge::error(&lease.source, BooruErrorCode::Cancelled, "operationSuperseded")),
            result = tokio::time::timeout(remaining, verification) => {
                result.map_err(|_| web_challenge::error(&lease.source, BooruErrorCode::Timeout, "timedOut"))??;
            }
        }
        // A parsed public listing establishes site access; it is not an account login.
        let result = self.challenges.commit(lease, material)?;
        self.runtime.invalidate_source(&lease.source)?;
        Ok(result)
    }

    pub async fn run_windows_web_challenge(
        &self,
        operation_id: String,
        title: String,
        finish_label: String,
        cancel_label: String,
    ) -> BooruResult<WebChallengeState> {
        #[cfg(all(windows, feature = "web-challenge-window"))]
        {
            let lease = self
                .challenges
                .lease(&operation_id, self.challenge_generation)?;
            let adapter = self.registry.get(&lease.source)?;
            let spec = web_challenge::rules::spec(adapter.definition())?;
            let config = self.runtime.config();
            web_challenge::window::validate_proxy(&lease.source, config.proxy_url.as_deref())?;
            // Pin known routes in WebView2 when Rust is using persisted routes.
            // Both transports keep their native TLS implementation; the public
            // API probe below remains the authority on successful replay.
            let browser_args = if config.proxy_url.is_none()
                && config.fallback_mode != crate::api::booru_models::NetworkFallbackMode::Off
            {
                let mut maps = Vec::new();
                for host in &spec.navigation_hosts {
                    if let Ok(addresses) = self
                        .runtime
                        .route_cache
                        .ensure_candidates(adapter.definition(), host)
                        .await
                    {
                        if let Some(address) = addresses.first() {
                            maps.push(format!("MAP {host} {address}"));
                        }
                    }
                }
                (!maps.is_empty()).then(|| format!("--host-resolver-rules=\"{}\"", maps.join(", ")))
            } else {
                None
            };
            let lease = self
                .challenges
                .open_window(&operation_id, self.challenge_generation)?;
            let captured = web_challenge::window::collect(
                self.challenges.support.clone(),
                spec,
                lease,
                config.proxy_url.clone(),
                browser_args,
                title,
                finish_label,
                cancel_label,
            )
            .await;
            self.challenges.did_close_window(&operation_id);
            self.complete_web_challenge(operation_id, captured?).await
        }
        #[cfg(not(all(windows, feature = "web-challenge-window")))]
        {
            let _ = (operation_id, title, finish_label, cancel_label);
            Err(web_challenge::error(
                "network",
                BooruErrorCode::UnsupportedCapability,
                "webViewUnavailable",
            ))
        }
    }

    /// Restore into a detached context and revalidate. Offline failures retain
    /// the disk record for later retry without publishing an unverified session.
    pub async fn restore_web_challenges(&self) -> BooruResult<Vec<WebChallengeState>> {
        let mut restored = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        for adapter in self.registry.all() {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            let source = adapter.definition().id;
            if self.sessions.challenge(source)?.is_some() {
                continue;
            }
            let candidate = match self.challenges.saved_candidate(source) {
                Ok(Some(candidate)) => candidate,
                _ => continue,
            };
            let lease = match self
                .challenges
                .begin(source, self.challenge_generation, remaining)
            {
                Ok(lease) => lease,
                Err(_) => continue,
            };
            match self
                .complete_web_challenge(lease.id.clone(), candidate)
                .await
            {
                Ok(state) => restored.push(state),
                Err(_) => {
                    let _ = self.challenges.cancel(&lease.id);
                }
            }
        }
        Ok(restored)
    }

    pub async fn clear_web_challenge(&self, source_id: String) -> BooruResult<WebChallengeState> {
        self.registry.get(&source_id)?;
        self.challenges.clear(&source_id)?;
        self.challenges.wait_for_window_closed(&source_id).await?;
        #[cfg(all(windows, feature = "web-challenge-window"))]
        web_challenge::window::cleanup_profiles(&self.challenges.support, &source_id)?;
        self.runtime.invalidate_source(&source_id)?;
        self.challenges.info(&source_id)
    }

    pub async fn search(&self, request: SearchRequest) -> BooruResult<PostPage> {
        let adapter = self.registry.get(&request.source_id)?;
        let capabilities = &adapter.definition().capabilities;
        if !capabilities.supports_search
            || request.query_text.trim().is_empty()
            || request.page_size == 0
            || request
                .ratings
                .iter()
                .any(|rating| !capabilities.ratings.contains(rating))
        {
            return Err(BooruError::invalid_request(Some(&request.source_id)));
        }
        crate::booru::discovery::validate_search_sort(adapter.definition(), request.sort)?;
        let query = SearchQuery {
            text: request.query_text,
            sort: request.sort,
            ratings: crate::booru::discovery::resolve_ratings(
                adapter.definition(),
                request.ratings,
                self.context()
                    .runtime
                    .auth_state(&request.source_id)?
                    .status
                    != crate::api::booru_auth::AuthStatus::NotConfigured,
            ),
            page_size: request.page_size,
            cursor: request.cursor,
        };
        let page = adapter.search(&self.context(), query).await?;
        Ok(PostPage {
            items: self.publish_all(adapter.definition(), page.items),
            next_cursor: page.next_cursor,
            exhausted: page.exhausted,
        })
    }

    pub async fn get_post(&self, source_id: String, post_id: String) -> BooruResult<BooruPost> {
        let adapter = self.registry.get(&source_id)?;
        adapter
            .get_post(&self.context(), &PostId(post_id))
            .await
            .map(|post| self.publish(adapter.definition(), post))
    }

    pub async fn autocomplete(
        &self,
        source_id: String,
        text: String,
    ) -> BooruResult<Vec<BooruTagSuggestion>> {
        let adapter = self.registry.get(&source_id)?;
        if text.trim().chars().count()
            < adapter
                .definition()
                .capabilities
                .discovery
                .autocomplete_min_chars as usize
        {
            return Err(BooruError::invalid_request(Some(&source_id)));
        }
        if !adapter.definition().capabilities.supports_autocomplete {
            return Err(unsupported(&source_id));
        }
        if adapter.definition().family == ProtocolFamily::Gelbooru {
            return Ok(crate::booru::discovery::tags(
                &self.context(),
                adapter.definition(),
                Some(text.trim()),
                1,
                20,
            )
            .await?
            .items);
        }
        adapter.autocomplete(&self.context(), text.trim()).await
    }

    pub async fn feed(
        &self,
        mut request: crate::api::booru_models::FeedRequest,
    ) -> BooruResult<PostPage> {
        let adapter = self.registry.get(&request.source_id)?;
        crate::booru::discovery::validate_feed(adapter.definition(), &request)?;
        request.ratings = crate::booru::discovery::resolve_ratings(
            adapter.definition(),
            request.ratings,
            self.context()
                .runtime
                .auth_state(&request.source_id)?
                .status
                != crate::api::booru_auth::AuthStatus::NotConfigured,
        );
        let ratings = request.ratings.clone();
        let mut page = adapter.feed(&self.context(), request).await?;
        page.items.retain(|post| ratings.contains(&post.rating));
        Ok(PostPage {
            items: self.publish_all(adapter.definition(), page.items),
            next_cursor: page.next_cursor,
            exhausted: page.exhausted,
        })
    }

    pub async fn common_tags(
        &self,
        request: crate::api::booru_models::CommonTagsRequest,
    ) -> BooruResult<crate::api::booru_models::CommonTagsPage> {
        let adapter = self.registry.get(&request.source_id)?;
        crate::booru::discovery::tags(
            &self.context(),
            adapter.definition(),
            None,
            request.page,
            request.page_size,
        )
        .await
    }

    pub async fn related_posts(
        &self,
        source_id: String,
        post_id: String,
    ) -> BooruResult<Vec<BooruPost>> {
        let adapter = self.registry.get(&source_id)?;
        if !adapter.definition().capabilities.supports_related_posts {
            return Err(unsupported(&source_id));
        }
        let posts = adapter
            .related_posts(&self.context(), &PostId(post_id))
            .await?;
        Ok(self.publish_all(adapter.definition(), posts))
    }

    // Sync reads let the settings list show account status from its first frame.
    #[flutter_rust_bridge::frb(sync)]
    pub fn auth_schema(&self, source_id: String) -> BooruResult<AuthSchema> {
        let adapter = self.registry.get(&source_id)?;
        Ok(auth_schema(
            &source_id,
            adapter.definition().capabilities.auth_kind,
        ))
    }

    #[flutter_rust_bridge::frb(sync)]
    pub fn auth_state(&self, source_id: String) -> BooruResult<AuthState> {
        self.registry.get(&source_id)?;
        self.sessions.state(&source_id)
    }

    pub async fn set_credentials(
        &self,
        source_id: String,
        credentials: SourceCredentials,
    ) -> BooruResult<AuthState> {
        let adapter = self.registry.get(&source_id)?;
        let state = self.sessions.set_credentials(
            &source_id,
            adapter.definition().capabilities.auth_kind,
            credentials,
        )?;
        self.runtime.invalidate_source(&source_id)?;
        Ok(state)
    }

    pub async fn set_web_session(
        &self,
        source_id: String,
        cookies: Vec<WebCookie>,
        user_agent: String,
    ) -> BooruResult<AuthState> {
        let adapter = self.registry.get(&source_id)?;
        if adapter.definition().capabilities.auth_kind
            != crate::api::booru_models::AuthKind::WebSession
        {
            return Err(unsupported(&source_id));
        }
        if cookies.iter().any(|cookie| {
            !adapter
                .definition()
                .allows_host(cookie.domain.trim().trim_start_matches('.'))
        }) {
            return Err(BooruError::invalid_request(Some(&source_id)));
        }
        let state = self
            .sessions
            .set_web_session(&source_id, cookies, user_agent)?;
        self.runtime.invalidate_source(&source_id)?;
        Ok(state)
    }

    pub async fn verify_auth(&self, source_id: String) -> BooruResult<AuthState> {
        let adapter = self.registry.get(&source_id)?;
        adapter.verify_auth(&self.context()).await
    }

    pub fn clear_auth(&self, source_id: String) -> BooruResult<()> {
        self.registry.get(&source_id)?;
        self.sessions.clear(&source_id)?;
        self.runtime.invalidate_source(&source_id)
    }

    pub fn prepare_media_url(
        &self,
        source_id: String,
        post_id: String,
        variant: MediaVariantKind,
        url: String,
        allow_disk_cache: bool,
    ) -> BooruResult<MediaRequest> {
        let adapter = self.registry.get(&source_id)?;
        let url =
            reqwest::Url::parse(&url).map_err(|_| BooruError::invalid_request(Some(&source_id)))?;
        let url = canonical_url(adapter.definition(), &url);
        let _ = self.runtime.prepared_headers(adapter.definition(), &url)?;
        let headers = Vec::new();
        let auth_revision = self.sessions.revision(&source_id);
        let route_revision = self.runtime.route_revision();
        Ok(MediaRequest {
            source_id: source_id.clone(),
            post_id,
            variant,
            url: url.to_string(),
            headers,
            route_key: format!("{source_id}:{route_revision}"),
            cache_key: format!("{source_id}:{url}:{auth_revision}:{route_revision}"),
            auth_revision,
            route_revision,
            allow_disk_cache,
        })
    }

    pub async fn prepare_download(
        &self,
        source_id: String,
        post_id: String,
        variant: MediaVariantKind,
    ) -> BooruResult<PreparedDownload> {
        let adapter = self.registry.get(&source_id)?;
        let mut prepared = adapter
            .prepare_media(&self.context(), &PostId(post_id.clone()), variant)
            .await?;
        self.publish_media(adapter.definition(), &mut prepared.media);
        let mut prepared = prepared_download(&source_id, &post_id, variant, prepared)?;
        prepared.headers.clear();
        Ok(prepared)
    }

    /// Prepare a download from a post the caller already holds. Only a post
    /// without a usable file for `variant` is fetched again.
    pub async fn prepare_post_download(
        &self,
        post: BooruPost,
        variant: MediaVariantKind,
    ) -> BooruResult<PreparedDownload> {
        let adapter = self.registry.get(&post.source_id)?;
        let Some(media) = media_from_post(&post, variant) else {
            return self
                .prepare_download(post.source_id, post.post_id, variant)
                .await;
        };
        let url = reqwest::Url::parse(&media.url)
            .map_err(|_| BooruError::invalid_response(&post.source_id))?;
        // Validates the allowed hosts exactly like a freshly fetched post would.
        let headers = self.runtime.prepared_headers(adapter.definition(), &url)?;
        let prepared = PreparedMedia { media, headers };
        let mut prepared = prepared_download(&post.source_id, &post.post_id, variant, prepared)?;
        prepared.headers.clear();
        Ok(prepared)
    }

    /// Resolve credentials only for the native video decoder. Image requests keep
    /// their headers private in Rust. Callers must not log or persist this result.
    pub async fn prepare_video_request(
        &self,
        mut request: MediaRequest,
    ) -> BooruResult<MediaRequest> {
        let adapter = self.registry.get(&request.source_id)?;
        if request.auth_revision != self.sessions.revision(&request.source_id)
            || request.route_revision != self.runtime.route_revision()
        {
            return Err(BooruError::new(
                BooruErrorCode::Cancelled,
                Some(&request.source_id),
                "booru.error.cancelled",
            ));
        }
        // The decoder opens the address itself, so it needs the signed one.
        request.url = self
            .transport(&self.context(), adapter.as_ref())
            .address(&request.post_id, &request.url, None)
            .await?;
        let url = reqwest::Url::parse(&request.url)
            .map_err(|_| BooruError::invalid_request(Some(&request.source_id)))?;
        // Discard supplied headers; a serialized request cannot replay old or
        // forged credentials. This also validates the source's allowed hosts.
        request.headers = self.runtime.prepared_headers(adapter.definition(), &url)?;
        request.allow_disk_cache = false;
        Ok(request)
    }

    pub async fn stream_media(
        &self,
        request: MediaRequest,
        cancel: &MediaCancel,
        sink: StreamSink<MediaFetchEvent>,
    ) {
        // FRB exposes the sink as a Dart stream; a returned Result belongs to a
        // separate, unawaited Future. Deliver failures on the same event stream.
        if let Err(error) = self.stream_media_inner(request, &cancel.token, &sink).await {
            let _ = sink.add(MediaFetchEvent::Failed { error });
        }
    }

    async fn stream_media_inner(
        &self,
        request: MediaRequest,
        cancel: &CancellationToken,
        sink: &StreamSink<MediaFetchEvent>,
    ) -> BooruResult<()> {
        let adapter = self.registry.get(&request.source_id)?;
        let prepared = PreparedDownload {
            source_id: request.source_id.clone(),
            post_id: request.post_id,
            variant: request.variant,
            url: request.url,
            // Never replay a serialized credential header from an older revision.
            headers: Vec::new(),
            expected_bytes_decimal: None,
            allowed_media_kinds: vec![crate::api::booru_models::MediaKind::Image],
            checksum: None,
            filename: "media.bin".to_owned(),
            original_filename: None,
        };
        let context = self.context();
        let transport = self.transport(&context, adapter.as_ref());
        let Some(response) = until_cancelled(cancel, transport.open(&prepared, false, None)).await
        else {
            return Ok(());
        };
        let response = response?;
        crate::booru::media::validation::validate_image_preview_content_type(
            &request.source_id,
            response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
        )?;
        let total = response.content_length();
        let transcode_avif = prepared
            .url
            .split('?')
            .next()
            .is_some_and(|url| url.to_ascii_lowercase().ends_with(".avif"))
            || response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.to_ascii_lowercase().contains("image/avif"));
        let mut received = 0_u64;
        let mut avif_bytes = Vec::new();
        let mut chunks = response.bytes_stream();
        loop {
            let Some(next) = until_cancelled(cancel, chunks.next()).await else {
                return Ok(());
            };
            let Some(chunk) = next else {
                break;
            };
            let chunk = chunk.map_err(|_| {
                BooruError::new(
                    BooruErrorCode::Network,
                    Some(&request.source_id),
                    "booru.error.network",
                )
            })?;
            received = received.saturating_add(chunk.len() as u64);
            let bytes = if transcode_avif {
                avif_bytes.extend_from_slice(&chunk);
                Vec::new()
            } else {
                chunk.to_vec()
            };
            sink.add(MediaFetchEvent::Chunk {
                bytes,
                received_bytes_decimal: received.to_string(),
                total_bytes_decimal: total.map(|value| value.to_string()),
            })
            .map_err(|_| {
                BooruError::new(
                    BooruErrorCode::Cancelled,
                    Some(&request.source_id),
                    "booru.error.cancelled",
                )
            })?;
        }
        if received == 0 {
            return Err(BooruError::new(
                BooruErrorCode::MediaValidationFailed,
                Some(&request.source_id),
                "booru.error.emptyDownload",
            ));
        }
        if transcode_avif {
            let source_id = request.source_id.clone();
            let png = tokio::task::spawn_blocking(move || avif_to_png(&source_id, &avif_bytes))
                .await
                .map_err(|_| {
                    BooruError::new(
                        BooruErrorCode::Internal,
                        Some(&request.source_id),
                        "booru.error.imageDecodeFailed",
                    )
                })??;
            let mut delivered = 0;
            for chunk in png.chunks(64 * 1024) {
                delivered += chunk.len();
                sink.add(MediaFetchEvent::Chunk {
                    bytes: chunk.to_vec(),
                    received_bytes_decimal: delivered.to_string(),
                    total_bytes_decimal: Some(png.len().to_string()),
                })
                .map_err(|_| {
                    BooruError::new(
                        BooruErrorCode::Cancelled,
                        Some(&request.source_id),
                        "booru.error.cancelled",
                    )
                })?;
            }
        }
        Ok(())
    }

    /// Stops both the HTTP transfer and frame encoding for this resource.
    pub fn cancel_download(
        &self,
        source_id: String,
        post_id: String,
        variant: MediaVariantKind,
        ugoira_export: Option<UgoiraExport>,
    ) {
        let key = format!("{source_id}:{post_id}:{variant:?}:{ugoira_export:?}");
        if let Ok(active) = self.active_downloads.lock() {
            if let Some(token) = active.get(&key) {
                token.cancel.cancel();
            }
        }
    }

    /// Pause closes the connection, retaining a validated partial for Range.
    pub fn pause_download(
        &self,
        source_id: String,
        post_id: String,
        variant: MediaVariantKind,
        ugoira_export: Option<UgoiraExport>,
    ) {
        let key = format!("{source_id}:{post_id}:{variant:?}:{ugoira_export:?}");
        if let Ok(active) = self.active_downloads.lock() {
            if let Some(control) = active.get(&key) {
                control.pause();
            }
        }
    }
    pub fn resume_download(
        &self,
        source_id: String,
        post_id: String,
        variant: MediaVariantKind,
        ugoira_export: Option<UgoiraExport>,
    ) {
        let key = format!("{source_id}:{post_id}:{variant:?}:{ugoira_export:?}");
        if let Ok(active) = self.active_downloads.lock() {
            if let Some(control) = active.get(&key) {
                control.resume();
            }
        }
    }

    pub async fn download_to_file_stream(
        &self,
        request: DownloadRequest,
        sink: StreamSink<DownloadEvent>,
    ) {
        // FRB's generated Stream wrapper leaves the function Future unawaited.
        // Deliver all errors on the subscribed stream, including cancellation.
        if let Err(error) = self
            .download_to_file(request, |event| sink.add(event).map_err(|_| cancelled()))
            .await
        {
            let _ = sink.add(DownloadEvent::Failed { error });
        }
    }

    pub async fn download_to_file<F>(
        &self,
        request: DownloadRequest,
        mut on_event: F,
    ) -> BooruResult<()>
    where
        F: FnMut(DownloadEvent) -> BooruResult<()>,
    {
        if request.download_root.trim().is_empty() {
            return Err(BooruError::invalid_request(Some(&request.source_id)));
        }
        let job_key = format!(
            "{}:{}:{:?}:{:?}",
            request.source_id, request.post_id, request.variant, request.ugoira_export
        );
        let control = Arc::new(DownloadControl::new());
        let token = control.cancel.clone();
        {
            let mut active = self.active_downloads.lock().map_err(|_| {
                BooruError::new(
                    BooruErrorCode::Internal,
                    Some(&request.source_id),
                    "booru.error.internal",
                )
            })?;
            if active.contains_key(&job_key) {
                return Err(BooruError::new(
                    BooruErrorCode::InvalidRequest,
                    Some(&request.source_id),
                    "booru.error.downloadAlreadyActive",
                ));
            }
            active.insert(job_key.clone(), control.clone());
        }
        let result = async {
            // Acknowledges registration before metadata/network work. The Dart
            // owner waits for the first event before sending an early pause.
            on_event(DownloadEvent::Progress { received_bytes_decimal: "0".into(), total_bytes_decimal: None, progress: 0.0 })?;
            let adapter = self.registry.get(&request.source_id)?;
            let context = self.context();
            let post_id = PostId(request.post_id.clone());
            let mut prepared_media = loop {
                if control.is_paused() {
                    on_event(DownloadEvent::Paused)?;
                    control.running().await?;
                    on_event(DownloadEvent::Resumed { restarted: false })?;
                }
                if token.is_cancelled() { return Err(cancelled()); }
                tokio::select! {
                    biased;
                    _ = control.interrupted() => continue,
                    result = adapter.prepare_media(&context, &post_id, request.variant) => break result?,
                }
            };
            self.publish_media(adapter.definition(), &mut prepared_media.media);
            let prepared = prepared_download(
                &request.source_id,
                &request.post_id,
                request.variant,
                prepared_media,
            )?;
            let destination = PathBuf::from(&request.download_root)
                .join(&request.source_id)
                .join(&prepared.filename);
            let completed_path = crate::booru::media::resumable_download::download(
                &self.transport(&context, adapter.as_ref()), &prepared, &destination, &control, &mut on_event,
            ).await?;
            let completed_path = if request.variant == MediaVariantKind::Original
                && completed_path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
                && request.ugoira_export == Some(UgoiraExport::LosslessWebp)
            {
                crate::booru::media::resumable_download::encode(
                    &completed_path, &control, &mut on_event,
                ).await?
            } else {
                completed_path
            };
            if token.is_cancelled() {
                let _ = tokio::fs::remove_file(&completed_path).await;
                return Err(BooruError::new(
                    BooruErrorCode::Cancelled,
                    None,
                    "booru.error.cancelled",
                ));
            }
            on_event(DownloadEvent::Done {
                path: completed_path.to_string_lossy().into_owned(),
            })?;
            Ok(())
        }
        .await;
        if let Ok(mut active) = self.active_downloads.lock() {
            active.remove(&job_key);
        }
        result
    }

    /// Probe a draft proxy without replacing the engine or saved settings.
    /// A missing proxy override probes the currently applied network settings.
    pub async fn probe_source_connection(
        &self,
        source_id: String,
        proxy_url: Option<String>,
    ) -> BooruResult<crate::api::booru_models::SourceConnectionCheck> {
        let adapter = self.registry.get(&source_id)?;
        let runtime = if proxy_url.is_some() {
            self.runtime_with(proxy_url, &self.definitions())?
        } else {
            self.runtime.clone()
        };
        Self::probe(adapter, runtime, source_id).await
    }

    pub async fn probe_custom_source(
        &self,
        source: CustomSource,
        proxy_url: Option<String>,
    ) -> BooruResult<crate::api::booru_models::SourceConnectionCheck> {
        let definition = custom_source::definitions(std::slice::from_ref(&source))?
            .pop()
            .ok_or_else(|| BooruError::invalid_request(None))?;
        let source_id = definition.id.to_owned();
        let mut definitions = self.definitions();
        definitions.retain(|known| known.id != definition.id);
        definitions.push(definition.clone());
        let runtime = self.runtime_for_probe(proxy_url, &definitions).await?;
        Self::probe(adapter_for(definition), runtime, source_id).await
    }

    async fn runtime_for_probe(
        &self,
        proxy_url: Option<String>,
        definitions: &[SourceDefinition],
    ) -> BooruResult<Arc<NetworkRuntime>> {
        let runtime = self.runtime_with(proxy_url, definitions)?;
        runtime.route_cache.initialize().await?;
        Ok(runtime)
    }

    fn runtime_with(
        &self,
        proxy_url: Option<String>,
        definitions: &[SourceDefinition],
    ) -> BooruResult<Arc<NetworkRuntime>> {
        let mut config = self.runtime.config().clone();
        if proxy_url.is_some() {
            config.proxy_url = proxy_url;
        }
        Ok(Arc::new(NetworkRuntime::new(
            config,
            definitions,
            self.sessions.clone(),
        )?))
    }

    async fn probe(
        adapter: Arc<dyn BooruAdapter>,
        runtime: Arc<NetworkRuntime>,
        source_id: String,
    ) -> BooruResult<crate::api::booru_models::SourceConnectionCheck> {
        use crate::booru::network::{RequestSpec, ResponseKind};
        let context = RequestContext {
            runtime: runtime.clone(),
        };
        let timeout_error = || {
            BooruError::new(
                BooruErrorCode::Timeout,
                Some(&source_id),
                "booru.error.timeout",
            )
        };
        let mut report = crate::api::booru_models::SourceConnectionCheck {
            source_id: source_id.clone(),
            api_available: false,
            media_available: false,
            api_error: None,
            media_error: None,
        };
        let page = match tokio::time::timeout(
            std::time::Duration::from_secs(12),
            adapter.search(
                &context,
                SearchQuery {
                    text: String::new(),
                    sort: SortOrder::Latest,
                    ratings: vec![crate::api::booru_models::ContentRating::General],
                    page_size: 1,
                    cursor: None,
                },
            ),
        )
        .await
        .unwrap_or_else(|_| Err(timeout_error()))
        {
            Ok(page) => page,
            Err(error) => {
                report.api_error = Some(error);
                return Ok(report);
            }
        };
        report.api_available = true;
        let Some(media) = page
            .items
            .iter()
            .flat_map(|post| &post.media)
            .find(|media| {
                matches!(
                    media.kind,
                    MediaVariantKind::Thumbnail | MediaVariantKind::Preview
                )
            })
        else {
            return Ok(report);
        };
        let media_check = async {
            let url = reqwest::Url::parse(&media.url)
                .map_err(|_| BooruError::invalid_response(&source_id))?;
            let mut response = runtime
                .open_media(
                    adapter.definition(),
                    RequestSpec::get(url, ResponseKind::Media),
                )
                .await?;
            let kind = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .unwrap_or("");
            if !kind.starts_with("image/") {
                return Err(BooruError::invalid_response(&source_id));
            }
            let chunk = response
                .chunk()
                .await
                .map_err(|_| BooruError::invalid_response(&source_id))?;
            if chunk.is_none_or(|bytes| bytes.is_empty()) {
                return Err(BooruError::invalid_response(&source_id));
            }
            Ok(()) // Drop the response after the first chunk; never download a whole original for a probe.
        };
        match tokio::time::timeout(std::time::Duration::from_secs(12), media_check)
            .await
            .unwrap_or_else(|_| Err(timeout_error()))
        {
            Ok(()) => report.media_available = true,
            Err(error) => report.media_error = Some(error),
        }
        Ok(report)
    }

    pub async fn initialize_route_cache(&self) -> BooruResult<RouteCacheState> {
        let state = self.runtime.route_cache.initialize().await?;
        self.runtime.invalidate_all_clients()?;
        Ok(state)
    }

    pub fn route_cache_state(&self) -> BooruResult<RouteCacheState> {
        self.runtime.route_cache.snapshot()
    }

    pub async fn refresh_route_cache(&self) -> BooruResult<RouteCacheState> {
        let state = self.runtime.route_cache.refresh().await?;
        self.runtime.invalidate_all_clients()?;
        Ok(state)
    }

    fn context(&self) -> RequestContext {
        RequestContext {
            runtime: self.runtime.clone(),
        }
    }

    fn transport<'a>(
        &'a self,
        context: &'a RequestContext,
        adapter: &'a dyn BooruAdapter,
    ) -> MediaTransport<'a> {
        MediaTransport {
            context,
            adapter,
            addresses: &self.addresses,
        }
    }

    /// Posts leave the engine with canonical media addresses only.
    fn publish(&self, source: &SourceDefinition, mut post: Post) -> BooruPost {
        self.addresses.publish(source, &mut post.media);
        post.into_api()
    }

    fn publish_all(&self, source: &SourceDefinition, posts: Vec<Post>) -> Vec<BooruPost> {
        posts
            .into_iter()
            .map(|post| self.publish(source, post))
            .collect()
    }

    fn publish_media(&self, source: &SourceDefinition, media: &mut MediaVariant) {
        self.addresses.publish(source, std::slice::from_mut(media));
    }
}

/// The file `variant` of a post that already lists it, with the post-level
/// original facts filling what the variant leaves out. None when the post has
/// no usable file of that kind, which means the caller must fetch it again.
pub(crate) fn media_from_post(post: &BooruPost, variant: MediaVariantKind) -> Option<MediaVariant> {
    let media = post.media.iter().find(|item| item.kind == variant)?;
    if reqwest::Url::parse(&media.url).is_err() {
        return None;
    }
    let original = variant == MediaVariantKind::Original;
    let post_size = original
        .then_some(post.original_file_size_decimal.as_deref())
        .flatten();
    Some(MediaVariant {
        kind: media.kind,
        url: media.url.clone(),
        width: media.width,
        height: media.height,
        byte_length: media
            .byte_length_decimal
            .as_deref()
            .or(post_size)
            .and_then(|value| value.parse().ok()),
        media_type: media.media_type,
        extension: media.extension.clone().or_else(|| {
            original
                .then(|| post.original_file_extension.clone())
                .flatten()
        }),
        checksum: media
            .checksum
            .clone()
            .or_else(|| original.then(|| post.original_checksum.clone()).flatten()),
    })
}

fn unsupported(source_id: &str) -> BooruError {
    BooruError::new(
        BooruErrorCode::UnsupportedCapability,
        Some(source_id),
        "booru.error.unsupportedCapability",
    )
}

/// Awaits `work` unless `cancel` fires first, in which case `work` is dropped
/// at once, which closes its request's connection, and `None` is returned.
async fn until_cancelled<T>(
    cancel: &CancellationToken,
    work: impl Future<Output = T>,
) -> Option<T> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => None,
        value = work => Some(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::booru_models::{ContentRating, NetworkFallbackMode};
    use std::collections::BTreeSet;
    use std::time::Duration;
    use tokio::io::AsyncReadExt;

    #[tokio::test]
    async fn a_cancel_before_the_response_ends_the_download_and_closes_its_connection() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        // A server that accepts the connection and never answers it.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let cancel = CancellationToken::new();
        let download = {
            let cancel = cancel.clone();
            tokio::spawn(async move {
                until_cancelled(
                    &cancel,
                    reqwest::get(format!("http://127.0.0.1:{port}/picture.jpg")),
                )
                .await
                .is_none()
            })
        };
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut hello = vec![0; 4096];
        assert!(socket.read(&mut hello).await.unwrap() > 0);

        cancel.cancel();
        let ended = tokio::time::timeout(Duration::from_secs(1), download).await;
        assert!(ended.expect("the download ends").unwrap());
        let closed = tokio::time::timeout(Duration::from_secs(1), socket.read(&mut hello)).await;
        assert!(matches!(
            closed.expect("the connection closes"),
            Ok(0) | Err(_)
        ));
    }

    fn post_with(media: Vec<crate::api::booru_models::MediaVariant>) -> BooruPost {
        BooruPost {
            source_id: "danbooru".to_owned(),
            width: None,
            height: None,
            original_file_size_decimal: Some("2048".to_owned()),
            original_file_extension: Some("png".to_owned()),
            original_checksum: None,
            author: None,
            post_id: "42".to_owned(),
            post_key: "danbooru:42".to_owned(),
            web_url: None,
            rating: ContentRating::General,
            score: None,
            created_at_iso8601: None,
            source_url: None,
            tags: vec![],
            media,
            flags: Default::default(),
        }
    }

    fn api_media(kind: MediaVariantKind, url: &str) -> crate::api::booru_models::MediaVariant {
        crate::api::booru_models::MediaVariant {
            kind,
            url: url.to_owned(),
            width: None,
            height: None,
            byte_length_decimal: None,
            media_type: None,
            extension: None,
            checksum: None,
        }
    }

    #[tokio::test]
    async fn post_with_original_media_prepares_without_a_request() {
        // The engine has no network access in tests: success proves no fetch.
        let engine = engine();
        let post = post_with(vec![api_media(
            MediaVariantKind::Original,
            "https://cdn.donmai.us/original/ab/cd/file.png",
        )]);
        let prepared = engine
            .prepare_post_download(post, MediaVariantKind::Original)
            .await
            .unwrap();
        assert_eq!(
            prepared.url,
            "https://cdn.donmai.us/original/ab/cd/file.png"
        );
        assert_eq!(prepared.filename, "42.png");
        assert_eq!(prepared.expected_bytes_decimal.as_deref(), Some("2048"));
        assert!(prepared.headers.is_empty());
    }

    #[test]
    fn post_without_a_usable_original_needs_a_fetch() {
        let post = post_with(vec![api_media(
            MediaVariantKind::Sample,
            "https://cdn.donmai.us/sample/a.jpg",
        )]);
        assert!(media_from_post(&post, MediaVariantKind::Original).is_none());
        let broken = post_with(vec![api_media(MediaVariantKind::Original, "not a url")]);
        assert!(media_from_post(&broken, MediaVariantKind::Original).is_none());
        assert!(media_from_post(&post, MediaVariantKind::Sample).is_some());
    }

    #[tokio::test]
    async fn empty_search_and_autocomplete_do_not_reach_network() {
        let engine = engine();
        for source in engine.list_sources() {
            let error = engine
                .autocomplete(source.source_id.clone(), "  ".into())
                .await
                .unwrap_err();
            assert_eq!(error.code, BooruErrorCode::InvalidRequest);
            let error = engine
                .search(SearchRequest {
                    source_id: source.source_id,
                    query_text: " ".into(),
                    sort: SortOrder::Latest,
                    ratings: vec![ContentRating::General],
                    page_size: 40,
                    cursor: None,
                })
                .await
                .unwrap_err();
            assert_eq!(error.code, BooruErrorCode::InvalidRequest);
        }
    }

    #[tokio::test]
    #[ignore = "manual default home acceptance, no media downloads"]
    async fn live_default_home_all_sources() {
        use crate::api::booru_models::{FeedKind, FeedRequest};
        let engine = engine();
        let mut failures = vec![];
        for source in engine.list_sources() {
            let result = tokio::time::timeout(
                std::time::Duration::from_secs(30),
                engine.feed(FeedRequest {
                    source_id: source.source_id.clone(),
                    kind: FeedKind::All,
                    range: None,
                    date: None,
                    sort: Some(SortOrder::Latest),
                    ratings: vec![],
                    page_size: 40,
                    cursor: None,
                }),
            )
            .await;
            match result {
                Ok(Ok(page)) if !page.items.is_empty() => {
                    println!("HOME {}: {} items", source.source_id, page.items.len())
                }
                other => failures.push(format!(
                    "{}: {:?}",
                    source.source_id,
                    other.map(|r| r.map(|p| (p.items.len(), p.exhausted)).map_err(|e| e.code))
                )),
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[tokio::test]
    #[ignore = "manual discovery API smoke, no media downloads"]
    async fn live_discovery_smoke() {
        use crate::api::booru_models::{
            CapabilityAvailability, CommonTagsRequest, FeedKind, FeedRequest,
        };
        let engine = engine();
        let source_filter = std::env::var("BOORUFLOW_LIVE_SOURCE").ok();
        for source in engine.list_sources() {
            if source_filter
                .as_deref()
                .is_some_and(|id| id != source.source_id)
            {
                continue;
            }
            let mut modes = vec![(FeedKind::All, None)];
            modes.extend(
                source
                    .capabilities
                    .discovery
                    .popular_ranges
                    .iter()
                    .take(3)
                    .map(|range| (FeedKind::RecentPopular, Some(*range))),
            );
            modes.extend(
                source
                    .capabilities
                    .discovery
                    .historical_ranges
                    .iter()
                    .map(|range| (FeedKind::HistoricalPopular, Some(*range))),
            );
            for (kind, range) in modes {
                let request = FeedRequest {
                    source_id: source.source_id.clone(),
                    kind,
                    range,
                    date: (kind == FeedKind::HistoricalPopular).then(|| "2026-08-01".into()),
                    sort: (kind == FeedKind::All).then_some(SortOrder::Latest),
                    ratings: vec![ContentRating::General],
                    page_size: 12,
                    cursor: None,
                };
                let result =
                    tokio::time::timeout(std::time::Duration::from_secs(25), engine.feed(request))
                        .await;
                match result {
                    Ok(Ok(page)) => println!(
                        "DISCOVERY {} {kind:?} {range:?}: OK items={} exhausted={}",
                        source.source_id,
                        page.items.len(),
                        page.exhausted
                    ),
                    Ok(Err(error)) => println!(
                        "DISCOVERY {} {kind:?} {range:?}: {:?} HTTP={:?}",
                        source.source_id, error.code, error.http_status
                    ),
                    Err(_) => {
                        println!("DISCOVERY {} {kind:?} {range:?}: TIMEOUT", source.source_id)
                    }
                }
            }
            if source.capabilities.discovery.common_tags != CapabilityAvailability::Unsupported {
                match tokio::time::timeout(
                    std::time::Duration::from_secs(25),
                    engine.common_tags(CommonTagsRequest {
                        source_id: source.source_id.clone(),
                        page: 1,
                        page_size: 12,
                    }),
                )
                .await
                {
                    Ok(Ok(page)) => {
                        println!("TAGS {}: OK count={}", source.source_id, page.items.len())
                    }
                    Ok(Err(error)) => println!(
                        "TAGS {}: {:?} HTTP={:?}",
                        source.source_id, error.code, error.http_status
                    ),
                    Err(_) => println!("TAGS {}: TIMEOUT", source.source_id),
                }
                match tokio::time::timeout(
                    std::time::Duration::from_secs(25),
                    engine.autocomplete(source.source_id.clone(), "sky".into()),
                )
                .await
                {
                    Ok(Ok(items)) => println!(
                        "AUTOCOMPLETE {}: OK count={}",
                        source.source_id,
                        items.len()
                    ),
                    Ok(Err(error)) => println!(
                        "AUTOCOMPLETE {}: {:?} HTTP={:?}",
                        source.source_id, error.code, error.http_status
                    ),
                    Err(_) => println!("AUTOCOMPLETE {}: TIMEOUT", source.source_id),
                }
            }
        }
    }

    #[tokio::test]
    #[ignore = "requests public Sankaku Complex posts and saves one original to a temporary directory"]
    async fn live_sankaku_media_outlives_its_signatures() {
        use std::time::{Duration, Instant};
        let engine = engine();
        let id = || "sankaku".to_owned();
        let search = |text: &str, cursor| SearchRequest {
            source_id: id(),
            query_text: text.into(),
            sort: SortOrder::Latest,
            ratings: vec![ContentRating::General],
            page_size: 20,
            cursor,
        };

        // Refused for its tags, not for its rate: the next search still runs.
        let refused = engine
            .search(search("1girl solo smile dress hat", None))
            .await
            .unwrap_err();
        assert_eq!(refused.user_message_key, "booru.error.tagLimitReached");
        let first = engine.search(search("landscape", None)).await.unwrap();
        let second = engine
            .search(search("landscape", first.next_cursor.clone()))
            .await
            .unwrap();
        let posts = first.items.iter().chain(&second.items).collect::<Vec<_>>();
        println!("posts={} next={:?}", posts.len(), second.next_cursor);
        let distinct = posts
            .iter()
            .map(|post| &post.post_id)
            .collect::<BTreeSet<_>>();
        assert_eq!(distinct.len(), posts.len());
        assert!(posts
            .iter()
            .all(|post| post.rating == ContentRating::General));
        assert!(posts
            .iter()
            .flat_map(|post| &post.media)
            .all(|media| !media.url.contains('?')));

        let post = posts
            .iter()
            .filter(|post| post.original_file_extension.as_deref() != Some("mp4"))
            .min_by_key(|post| {
                post.original_file_size_decimal
                    .as_deref()
                    .and_then(|size| size.parse::<u64>().ok())
                    .unwrap_or(u64::MAX)
            })
            .unwrap();
        let detail = engine.get_post(id(), post.post_id.clone()).await.unwrap();
        println!("tags list={} detail={}", post.tags.len(), detail.tags.len());
        assert_eq!(detail.media.len(), post.media.len());
        assert!(detail.tags.len() >= post.tags.len());

        let adapter = engine.registry.get("sankaku").unwrap();
        let context = engine.context();
        let transport = engine.transport(&context, adapter.as_ref());
        for media in &detail.media {
            let prepared = prepared_download(
                "sankaku",
                &detail.post_id,
                media.kind,
                PreparedMedia {
                    media: media_from_post(&detail, media.kind).unwrap(),
                    headers: Vec::new(),
                },
            )
            .unwrap();
            let known = transport
                .address(&detail.post_id, &media.url, None)
                .await
                .unwrap();
            let query = |end: i64| format!("{}?e={end}&expires={end}&m=x&token=y", media.url);
            // Expired by its own date, refused by the site, and never seen.
            for (case, signed) in [
                ("known", Some(known.clone())),
                ("expired", Some(query(1))),
                ("refused", Some(query(4_000_000_000))),
            ] {
                if let Some(signed) = signed {
                    engine.addresses.replace(&media.url, &signed);
                }
                let started = Instant::now();
                let response = transport.open(&prepared, false, None).await.unwrap();
                println!(
                    "{:?} {case}: {} {:?} in {:?}",
                    media.kind,
                    response.status(),
                    response.headers().get("content-type"),
                    started.elapsed()
                );
                assert!(response.status().is_success());
            }
        }

        let directory = tempfile::tempdir().unwrap();
        // What a restart leaves of a download: IDs and a canonical address.
        let restarted = self::engine();
        let original = detail
            .media
            .iter()
            .find(|media| media.kind == MediaVariantKind::Original)
            .unwrap();
        let request = restarted
            .prepare_media_url(
                id(),
                detail.post_id.clone(),
                original.kind,
                original.url.clone(),
                true,
            )
            .unwrap();
        assert!(!request.cache_key.contains('?') && !request.url.contains('?'));
        let video = restarted.prepare_video_request(request).await.unwrap();
        assert!(video.url.contains("?e="));
        let mut saved = None;
        tokio::time::timeout(
            Duration::from_secs(40),
            restarted.download_to_file(
                DownloadRequest {
                    source_id: id(),
                    post_id: detail.post_id.clone(),
                    variant: MediaVariantKind::Original,
                    download_root: directory.path().to_string_lossy().into_owned(),
                    ugoira_export: None,
                },
                |event| {
                    if let DownloadEvent::Done { path } = event {
                        saved = Some(path);
                    }
                    Ok(())
                },
            ),
        )
        .await
        .unwrap()
        .unwrap();
        // The transfer itself checks the length and the MD5 of the post.
        assert!(detail.original_checksum.is_some());
        println!("saved {}", saved.unwrap());

        let suggestions = engine.autocomplete(id(), "landsc".into()).await.unwrap();
        assert!(suggestions.iter().any(|tag| tag.value == "landscape"));
    }

    #[tokio::test]
    #[ignore = "manual live sort acceptance; set BOORUFLOW_LIVE_SOURCE to limit it"]
    async fn live_sort_orders() {
        let engine = engine();
        let source_filter = std::env::var("BOORUFLOW_LIVE_SOURCE").ok();
        let tag = std::env::var("BOORUFLOW_LIVE_TAG").unwrap_or_else(|_| "landscape".into());
        // `search` (default): a tag with the General rating; `search_all`: the
        // same without a rating condition; `feed`: the all-posts feed.
        let mode = std::env::var("BOORUFLOW_LIVE_MODE").unwrap_or_else(|_| "search".into());
        for source in engine.list_sources() {
            if source_filter
                .as_deref()
                .is_some_and(|id| id != source.source_id)
            {
                continue;
            }
            let options = if mode == "feed" {
                &source.capabilities.sorts.feed
            } else {
                &source.capabilities.sorts.search
            };
            for option in options {
                let mut cursor = None;
                let mut ids = BTreeSet::new();
                for page in 1..=2 {
                    let result = if mode == "feed" {
                        engine
                            .feed(crate::api::booru_models::FeedRequest {
                                source_id: source.source_id.clone(),
                                kind: crate::api::booru_models::FeedKind::All,
                                range: None,
                                date: None,
                                sort: Some(option.order),
                                ratings: vec![],
                                page_size: 20,
                                cursor,
                            })
                            .await
                    } else {
                        engine
                            .search(SearchRequest {
                                source_id: source.source_id.clone(),
                                query_text: tag.clone(),
                                sort: option.order,
                                ratings: if mode == "search" {
                                    vec![ContentRating::General]
                                } else {
                                    vec![]
                                },
                                page_size: 20,
                                cursor,
                            })
                            .await
                    };
                    let result = match result {
                        Ok(result) => result,
                        Err(error) => {
                            println!(
                                "SORT {} {:?} page={page}: ERROR {:?} HTTP={:?}",
                                source.source_id, option.order, error.code, error.http_status
                            );
                            break;
                        }
                    };
                    let duplicates = result
                        .items
                        .iter()
                        .filter(|post| !ids.insert(post.post_key.clone()))
                        .count();
                    let sample = result
                        .items
                        .iter()
                        .map(|post| {
                            format!(
                                "{}|s={:?}|{}x{}|{}B|{}|t={}",
                                post.post_id,
                                post.score,
                                post.width.unwrap_or(0),
                                post.height.unwrap_or(0),
                                post.original_file_size_decimal.as_deref().unwrap_or("-"),
                                post.created_at_iso8601.as_deref().unwrap_or("-"),
                                post.tags.len()
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(" ; ");
                    println!(
                        "SORT {} {:?} page={page} items={} dup={duplicates} cursor={:?} :: {sample}",
                        source.source_id,
                        option.order,
                        result.items.len(),
                        result.next_cursor
                    );
                    cursor = result.next_cursor;
                    if result.exhausted || cursor.is_none() {
                        break;
                    }
                }
            }
        }
    }

    #[tokio::test]
    async fn search_with_an_undeclared_sort_is_rejected_without_network() {
        let engine = engine();
        for source in engine.list_sources() {
            for order in [
                SortOrder::Relevance,
                SortOrder::Updated,
                SortOrder::FileSize,
            ] {
                if source
                    .capabilities
                    .sorts
                    .search
                    .iter()
                    .any(|option| option.order == order)
                {
                    continue;
                }
                let error = engine
                    .search(SearchRequest {
                        source_id: source.source_id.clone(),
                        query_text: "sky".into(),
                        sort: order,
                        ratings: vec![ContentRating::General],
                        page_size: 20,
                        cursor: None,
                    })
                    .await
                    .unwrap_err();
                assert_eq!(error.code, BooruErrorCode::InvalidRequest);
            }
        }
    }

    fn engine() -> BooruEngine {
        let directory = tempfile::tempdir().unwrap().keep();
        BooruEngine::new(test_config(&directory)).unwrap()
    }

    fn test_config(directory: &std::path::Path) -> BooruEngineConfig {
        BooruEngineConfig {
            app_support_directory: directory.to_string_lossy().to_string(),
            proxy_url: None,
            fallback_mode: NetworkFallbackMode::Off,
            dns_provider: crate::api::booru_models::RouteProvider::UncensoredDns,
            user_agent: "booruflow-test".to_owned(),
            custom_sources: Vec::new(),
        }
    }

    fn engine_with(custom: &[CustomSource]) -> BooruEngine {
        let directory = tempfile::tempdir().unwrap().keep();
        let mut config = test_config(&directory);
        config.custom_sources = custom.to_vec();
        BooruEngine::new(config).unwrap()
    }

    fn custom(id: &str, address: &str) -> CustomSource {
        CustomSource {
            id: id.to_owned(),
            name: "My mirror".to_owned(),
            address: address.to_owned(),
            protocol: crate::api::booru_models::BooruProtocol::Danbooru,
            extra_hosts: Vec::new(),
        }
    }

    #[cfg(all(windows, feature = "web-challenge-window"))]
    #[tokio::test]
    #[ignore = "manual Cloudflare completion in visible Windows browser"]
    async fn live_challenge_capture_restore_clear() {
        let directory = tempfile::tempdir().unwrap();
        let config = || BooruEngineConfig {
            app_support_directory: directory.path().to_string_lossy().into(),
            proxy_url: None,
            fallback_mode: NetworkFallbackMode::Off,
            dns_provider: crate::api::booru_models::RouteProvider::UncensoredDns,
            user_agent: "booruflow-test".into(),
            custom_sources: Vec::new(),
        };
        let engine = BooruEngine::new(config()).unwrap();
        let operation = engine.begin_web_challenge("konachan_com".into()).unwrap();
        let state = engine
            .run_windows_web_challenge(
                operation.operation_id,
                "Konachan.com — 完成验证后关闭窗口".into(),
                "完成验证".into(),
                "取消".into(),
            )
            .await
            .unwrap();
        assert!(state.verified && state.has_saved_data);
        println!("PASS capture_verify_persist");
        drop(engine);
        let engine = BooruEngine::new(config()).unwrap();
        let before = engine.web_challenge_state("konachan_com".into()).unwrap();
        assert!(before.has_saved_data && !before.verified);
        let restored = engine.restore_web_challenges().await.unwrap();
        assert!(restored
            .iter()
            .any(|state| state.source_id == "konachan_com" && state.verified));
        println!("PASS restart_revalidate");
        let state = engine
            .clear_web_challenge("konachan_com".into())
            .await
            .unwrap();
        assert!(!state.has_saved_data && !state.verified);
        let material = engine.sessions.challenge("konachan_com").unwrap();
        assert!(material.is_none());
        drop(engine);
        let engine = BooruEngine::new(config()).unwrap();
        assert!(engine.restore_web_challenges().await.unwrap().is_empty());
        println!("PASS clear_and_restart");
    }

    #[test]
    fn exposes_all_sources_in_priority_order() {
        let ids = engine()
            .list_sources()
            .into_iter()
            .map(|source| source.source_id)
            .collect::<Vec<_>>();
        assert_eq!(
            ids,
            [
                "yande",
                "konachan_net",
                "konachan_com",
                "danbooru",
                "aibooru",
                "gelbooru",
                "wallhaven",
                "anime_pictures",
                "zerochan",
                "sankaku"
            ]
        );
    }

    #[test]
    fn serves_custom_sources_after_the_built_in_ones() {
        let engine = engine_with(&[
            custom("custom-aaaaaa", "https://one.example.org"),
            custom("custom-bbbbbb", "https://two.example.org"),
        ]);
        let sources = engine.list_sources();
        let ids = sources
            .iter()
            .map(|source| source.source_id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            ids[ids.len() - 3..],
            ["sankaku", "custom-aaaaaa", "custom-bbbbbb"]
        );
        assert!(sources[sources.len() - 2..]
            .iter()
            .all(|source| source.is_custom));
        assert!(sources[..sources.len() - 2]
            .iter()
            .all(|source| !source.is_custom));
        let mirror = &sources[sources.len() - 2];
        assert_eq!(mirror.display_name, "My mirror");
        assert_eq!(
            mirror.protocol,
            crate::api::booru_models::BooruProtocol::Danbooru
        );
        assert_eq!(
            mirror.capabilities.auth_kind,
            crate::api::booru_models::AuthKind::None
        );
    }

    #[test]
    fn refuses_invalid_custom_sources_before_building_an_engine() {
        for address in ["http://one.example.org", "https://127.0.0.1", "https://one"] {
            let directory = tempfile::tempdir().unwrap().keep();
            let mut config = test_config(&directory);
            config.custom_sources = vec![custom("custom-aaaaaa", address)];
            let result = BooruEngine::new(config);
            assert_eq!(result.err().unwrap().code, BooruErrorCode::InvalidRequest);
        }
    }

    #[test]
    fn links_custom_sources_to_their_own_site() {
        let engine = engine_with(&[custom("custom-aaaaaa", "https://one.example.org")]);
        let url = engine
            .search_web_url(SearchRequest {
                source_id: "custom-aaaaaa".to_owned(),
                query_text: "blue_sky".to_owned(),
                sort: SortOrder::Latest,
                ratings: vec![],
                page_size: 20,
                cursor: None,
            })
            .unwrap();
        assert!(url.starts_with("https://one.example.org/"), "{url}");
        assert!(url.contains("blue_sky"), "{url}");
    }

    #[tokio::test]
    async fn custom_sources_have_no_web_verification() {
        let engine = engine_with(&[custom("custom-aaaaaa", "https://one.example.org")]);
        assert!(engine.restore_web_challenges().await.unwrap().is_empty());
        assert!(engine
            .begin_web_challenge("custom-aaaaaa".to_owned())
            .is_err());
    }

    #[tokio::test]
    async fn probes_a_custom_source_through_a_draft_proxy() {
        let engine = engine_with(&[custom("custom-aaaaaa", "https://one.example.org")]);
        let report = engine
            .probe_source_connection(
                "custom-aaaaaa".to_owned(),
                Some("socks5h://127.0.0.1:9".to_owned()),
            )
            .await
            .unwrap();
        assert!(!report.api_available);
        let error = report.api_error.unwrap();
        assert_ne!(error.code, BooruErrorCode::Internal);
    }

    #[test]
    fn validates_a_custom_source_without_an_engine() {
        let draft = custom("custom-aaaaaa", "https://one.example.org");
        assert!(validate_custom_source(draft, Vec::new()).is_ok());
        for address in [
            "http://one.example.org",
            "https://127.0.0.1",
            "https://yande.re",
        ] {
            let error =
                validate_custom_source(custom("custom-aaaaaa", address), Vec::new()).unwrap_err();
            assert_eq!(error.code, BooruErrorCode::InvalidRequest, "{address}");
        }
        let saved = custom("custom-bbbbbb", "https://one.example.org");
        let clash = validate_custom_source(
            custom("custom-aaaaaa", "https://one.example.org"),
            vec![saved.clone()],
        );
        assert_eq!(
            clash.unwrap_err().user_message_key,
            "booru.error.duplicateSource"
        );
        let edited = custom("custom-bbbbbb", "https://two.example.org");
        assert!(validate_custom_source(edited, vec![saved]).is_ok());
    }

    #[tokio::test]
    async fn probes_a_draft_source_without_registering_it() {
        let engine = engine();
        let report = engine
            .probe_custom_source(
                custom("custom-aaaaaa", "https://one.example.org"),
                Some("socks5h://127.0.0.1:9".to_owned()),
            )
            .await
            .unwrap();
        assert_eq!(report.source_id, "custom-aaaaaa");
        assert!(!report.api_available);
        assert_ne!(report.api_error.unwrap().code, BooruErrorCode::Internal);
        assert!(engine
            .list_sources()
            .iter()
            .all(|source| source.source_id != "custom-aaaaaa"));
        let invalid = engine
            .probe_custom_source(custom("custom-aaaaaa", "http://one.example.org"), None)
            .await;
        assert_eq!(invalid.err().unwrap().code, BooruErrorCode::InvalidRequest);
    }

    #[tokio::test]
    async fn probes_an_edited_draft_in_place_of_the_saved_source() {
        let engine = engine_with(&[custom("custom-aaaaaa", "https://one.example.org")]);
        let report = engine
            .probe_custom_source(
                custom("custom-aaaaaa", "https://two.example.org"),
                Some("socks5h://127.0.0.1:9".to_owned()),
            )
            .await
            .unwrap();
        assert_ne!(report.api_error.unwrap().code, BooruErrorCode::Internal);
    }

    fn routed_config(directory: &std::path::Path) -> BooruEngineConfig {
        let mut config = test_config(directory);
        config.fallback_mode = NetworkFallbackMode::PersistedIpOverride;
        config
    }

    #[tokio::test]
    async fn the_probe_runtime_reads_the_saved_routes() {
        let directory = tempfile::tempdir().unwrap().keep();
        let mut config = routed_config(&directory);
        config.custom_sources = vec![custom("custom-aaaaaa", "https://one.example.org")];
        let engine = BooruEngine::new(config).unwrap();
        engine.runtime.route_cache.seed("8.8.8.8").await.unwrap();

        let draft = custom("custom-aaaaaa", "https://one.example.org");
        let definition = custom_source::definitions(std::slice::from_ref(&draft))
            .unwrap()
            .pop()
            .unwrap();
        let mut definitions = engine.definitions();
        definitions.retain(|known| known.id != definition.id);
        definitions.push(definition);
        let runtime = engine.runtime_for_probe(None, &definitions).await.unwrap();
        assert!(!runtime.route_cache.candidates("one.example.org").is_empty());
        assert!(!runtime.route_cache.candidates("yande.re").is_empty());
    }

    #[tokio::test]
    async fn a_draft_on_a_new_host_asks_for_a_route_refresh() {
        let directory = tempfile::tempdir().unwrap().keep();
        let engine = BooruEngine::new(routed_config(&directory)).unwrap();
        engine.runtime.route_cache.seed("8.8.8.8").await.unwrap();
        let report = engine
            .probe_custom_source(custom("custom-aaaaaa", "https://new.example.org"), None)
            .await
            .unwrap();
        assert!(!report.api_available);
        assert_eq!(
            report.api_error.unwrap().user_message_key,
            "booru.error.routeUnavailable"
        );
    }

    #[tokio::test]
    async fn rejects_unknown_source_without_network() {
        let error = engine()
            .get_post("unknown".to_owned(), "1".to_owned())
            .await
            .unwrap_err();
        assert_eq!(error.code, BooruErrorCode::InvalidRequest);
    }

    #[tokio::test]
    async fn rejects_unsupported_rating_and_capability_without_network() {
        let engine = engine();
        let error = engine
            .search(SearchRequest {
                source_id: "yande".to_owned(),
                query_text: String::new(),
                sort: SortOrder::Latest,
                ratings: vec![ContentRating::Sensitive],
                page_size: 20,
                cursor: None,
            })
            .await
            .unwrap_err();
        assert_eq!(error.code, BooruErrorCode::InvalidRequest);

        let error = engine
            .autocomplete("wallhaven".to_owned(), "sky".to_owned())
            .await
            .unwrap_err();
        assert_eq!(error.code, BooruErrorCode::UnsupportedCapability);
    }

    #[tokio::test]
    async fn video_request_resolves_current_headers_without_exposing_them_to_images() {
        let engine = engine();
        let mut request = engine
            .prepare_media_url(
                "danbooru".into(),
                "1".into(),
                MediaVariantKind::Original,
                "https://cdn.donmai.us/original/test.mp4".into(),
                true,
            )
            .unwrap();
        assert!(request.headers.is_empty());
        request.headers.push(crate::api::booru_models::HttpHeader {
            name: "authorization".into(),
            value: "forged-value".into(),
        });
        let video = engine.prepare_video_request(request.clone()).await.unwrap();
        assert!(!video.allow_disk_cache);
        assert!(video
            .headers
            .iter()
            .any(|h| h.name == "user-agent" && h.value == "booruflow-test"));
        assert!(!video.headers.iter().any(|h| h.value == "forged-value"));
        request.auth_revision += 1;
        assert_eq!(
            engine
                .prepare_video_request(request.clone())
                .await
                .err()
                .unwrap()
                .code,
            BooruErrorCode::Cancelled
        );
        request.auth_revision -= 1;
        request.route_revision.push_str("-stale");
        assert_eq!(
            engine
                .prepare_video_request(request.clone())
                .await
                .err()
                .unwrap()
                .code,
            BooruErrorCode::Cancelled
        );
        request.route_revision = engine.runtime.route_revision();
        request.url = "https://not-a-source.invalid/video.mp4".into();
        assert!(engine.prepare_video_request(request).await.is_err());
    }

    #[tokio::test]
    async fn video_request_uses_current_cookie_and_rejects_a_replaced_session() {
        let engine = engine();
        let set_cookie = |value: &str| {
            engine
                .sessions
                .set_web_session(
                    "anime_pictures",
                    vec![WebCookie {
                        name: "session".into(),
                        value: value.into(),
                        domain: ".anime-pictures.net".into(),
                        path: "/".into(),
                        secure: true,
                        expires_at_iso8601: None,
                    }],
                    "test-browser".into(),
                )
                .unwrap();
        };
        set_cookie("first");
        let request = engine
            .prepare_media_url(
                "anime_pictures".into(),
                "1".into(),
                MediaVariantKind::Original,
                "https://anime-pictures.net/video.mp4".into(),
                false,
            )
            .unwrap();
        assert!(request.headers.is_empty());
        let first = engine.prepare_video_request(request.clone()).await.unwrap();
        assert!(first
            .headers
            .iter()
            .any(|h| h.name == "cookie" && h.value.contains("session=first")));
        assert!(first
            .headers
            .iter()
            .any(|h| h.name == "referer" && h.value == "https://anime-pictures.net/"));
        set_cookie("second");
        assert!(matches!(
            engine.prepare_video_request(request).await,
            Err(BooruError {
                code: BooruErrorCode::Cancelled,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn auth_replace_and_clear_change_revision() {
        let engine = engine();
        let first = engine
            .set_credentials(
                "wallhaven".to_owned(),
                SourceCredentials {
                    username: None,
                    user_id: None,
                    api_key: Some("first".to_owned()),
                },
            )
            .await
            .unwrap();
        let second = engine
            .set_credentials(
                "wallhaven".to_owned(),
                SourceCredentials {
                    username: None,
                    user_id: None,
                    api_key: Some("second".to_owned()),
                },
            )
            .await
            .unwrap();
        assert!(second.auth_revision > first.auth_revision);
        engine.clear_auth("wallhaven".to_owned()).unwrap();
        assert_eq!(
            engine.auth_state("wallhaven".to_owned()).unwrap().status,
            crate::api::booru_auth::AuthStatus::NotConfigured
        );
    }

    #[tokio::test]
    async fn web_session_rejects_cookie_domains_outside_source() {
        let error = engine()
            .set_web_session(
                "anime_pictures".to_owned(),
                vec![WebCookie {
                    name: "session".to_owned(),
                    value: "secret".to_owned(),
                    domain: "example.com".to_owned(),
                    path: "/".to_owned(),
                    secure: true,
                    expires_at_iso8601: None,
                }],
                "test-agent".to_owned(),
            )
            .await
            .unwrap_err();
        assert_eq!(error.code, BooruErrorCode::InvalidRequest);
    }

    #[tokio::test]
    async fn duplicate_download_job_is_rejected_before_network() {
        let engine = engine();
        engine.active_downloads.lock().unwrap().insert(
            "yande:1:Original:None".to_owned(),
            Arc::new(DownloadControl::new()),
        );
        let error = engine
            .download_to_file(
                DownloadRequest {
                    source_id: "yande".to_owned(),
                    post_id: "1".to_owned(),
                    variant: MediaVariantKind::Original,
                    download_root: "downloads".to_owned(),
                    ugoira_export: None,
                },
                |_| Ok(()),
            )
            .await
            .unwrap_err();
        assert_eq!(error.user_message_key, "booru.error.downloadAlreadyActive");
    }

    #[tokio::test]
    #[ignore = "checks actual APIs with selected DNS and bypass; no media downloads"]
    async fn live_network_settings_checks_all_sources() {
        let directory = tempfile::tempdir().unwrap();
        let engine = BooruEngine::new(BooruEngineConfig {
            app_support_directory: directory.path().to_string_lossy().into_owned(),
            proxy_url: None,
            fallback_mode: NetworkFallbackMode::PersistedIpOverride,
            dns_provider: crate::api::booru_models::RouteProvider::UncensoredDns,
            user_agent: "BooruFlow/0.10.0".into(),
            custom_sources: Vec::new(),
        })
        .unwrap();
        engine.refresh_route_cache().await.unwrap();
        let results =
            futures_util::future::join_all(engine.list_sources().into_iter().map(|source| {
                let engine = &engine;
                async move {
                    (
                        source.source_id.clone(),
                        engine.probe_source_connection(source.source_id, None).await,
                    )
                }
            }))
            .await;
        for (source, result) in &results {
            println!("{source}: {result:?}");
        }
        assert!(results
            .iter()
            .any(|(source, result)| source == "yande" && result.is_ok()));
    }

    #[tokio::test]
    #[ignore = "live anonymous network test; writes media under rust/test-downloads"]
    async fn live_anonymous_downloads_five_from_every_source() {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let output_root = manifest.join("test-downloads");
        let support = manifest.join("target").join("live-test-support");
        let bypass = std::env::var("BOORUFLOW_LIVE_BYPASS").as_deref() == Ok("1");
        let variant = match std::env::var("BOORUFLOW_LIVE_VARIANT").as_deref() {
            Ok("thumbnail") => MediaVariantKind::Thumbnail,
            Ok("preview") => MediaVariantKind::Preview,
            Ok("sample") => MediaVariantKind::Sample,
            _ => MediaVariantKind::Original,
        };
        let engine = BooruEngine::new(BooruEngineConfig {
            app_support_directory: support.to_string_lossy().into_owned(),
            proxy_url: None,
            fallback_mode: if bypass {
                NetworkFallbackMode::PersistedIpOverride
            } else {
                NetworkFallbackMode::Off
            },
            dns_provider: crate::api::booru_models::RouteProvider::UncensoredDns,
            user_agent: "BooruFlow/1.0".to_owned(),
            custom_sources: Vec::new(),
        })
        .unwrap();
        if bypass {
            engine.refresh_route_cache().await.unwrap();
        }
        let mut failures = Vec::new();
        let source_filter = std::env::var("BOORUFLOW_LIVE_SOURCE").ok();
        let post_filter = std::env::var("BOORUFLOW_LIVE_POST_ID").ok();
        assert!(
            post_filter.is_none() || source_filter.is_some(),
            "BOORUFLOW_LIVE_POST_ID requires BOORUFLOW_LIVE_SOURCE"
        );
        for source in engine.list_sources() {
            if source_filter
                .as_deref()
                .is_some_and(|filter| filter != source.source_id)
            {
                continue;
            }
            assert_eq!(
                engine.auth_state(source.source_id.clone()).unwrap().status,
                crate::api::booru_auth::AuthStatus::NotConfigured
            );
            let expected_posts = if post_filter.is_some() { 1 } else { 5 };
            let posts = if let Some(post_id) = post_filter.as_ref() {
                match engine
                    .get_post(source.source_id.clone(), post_id.clone())
                    .await
                {
                    Ok(post) => vec![post],
                    Err(error) => {
                        failures.push(format!(
                            "post lookup failed for {} post {}: {}",
                            source.source_id, post_id, error,
                        ));
                        continue;
                    }
                }
            } else {
                match engine
                    .feed(crate::api::booru_models::FeedRequest {
                        source_id: source.source_id.clone(),
                        kind: crate::api::booru_models::FeedKind::All,
                        range: None,
                        date: None,
                        sort: Some(SortOrder::Latest),
                        ratings: source.capabilities.ratings.clone(),
                        page_size: 5,
                        cursor: None,
                    })
                    .await
                {
                    Ok(page) => page.items,
                    Err(error) => {
                        failures.push(format!(
                            "anonymous search failed for {}: {}",
                            source.source_id, error
                        ));
                        continue;
                    }
                }
            };
            if posts.len() < expected_posts {
                failures.push(format!(
                    "anonymous lookup returned {} posts for {} (expected {})",
                    posts.len(),
                    source.source_id,
                    expected_posts,
                ));
                continue;
            }

            for post in posts.into_iter().take(expected_posts) {
                let post_id = post.post_id.clone();
                let prepared = post
                    .media
                    .iter()
                    .find(|media| media.kind == variant)
                    .ok_or_else(|| BooruError::invalid_request(Some(&source.source_id)))
                    .and_then(|media| {
                        engine.prepare_media_url(
                            source.source_id.clone(),
                            post_id.clone(),
                            variant,
                            media.url.clone(),
                            true,
                        )
                    });
                match prepared {
                    Ok(prepared)
                        if variant == MediaVariantKind::Original
                            && prepared.variant != MediaVariantKind::Original =>
                    {
                        failures.push(format!(
                            "original request silently downgraded for {} post {}",
                            source.source_id, post_id,
                        ));
                        continue;
                    }
                    Ok(prepared) => {
                        println!(
                            "fetching {:?} as {:?}: {}",
                            variant, prepared.variant, prepared.url,
                        );
                    }
                    Err(error) => {
                        failures.push(format!(
                            "{variant:?} preparation failed for {} post {}: {}",
                            source.source_id, post_id, error,
                        ));
                        continue;
                    }
                }
                let mut completed_path = None;
                let result = engine
                    .download_to_file(
                        DownloadRequest {
                            source_id: post.source_id,
                            post_id: post.post_id,
                            variant,
                            download_root: output_root.to_string_lossy().into_owned(),
                            ugoira_export: None,
                        },
                        |event| {
                            if let DownloadEvent::Done { path } = event {
                                completed_path = Some(path);
                            }
                            Ok(())
                        },
                    )
                    .await;
                if let Err(error) = result {
                    failures.push(format!(
                        "{variant:?} download failed for {} post {}: {}",
                        source.source_id, post_id, error,
                    ));
                    continue;
                }
                let Some(completed_path) = completed_path else {
                    failures.push(format!(
                        "{variant:?} download emitted no Done event for {} post {}",
                        source.source_id, post_id,
                    ));
                    continue;
                };
                let completed_path = PathBuf::from(completed_path);
                assert!(completed_path.starts_with(output_root.join(&source.source_id)));
                assert!(tokio::fs::try_exists(&completed_path).await.unwrap());
                assert!(tokio::fs::metadata(&completed_path).await.unwrap().len() > 0);
                if source.source_id == "anime_pictures" && variant != MediaVariantKind::Original {
                    let avif = tokio::fs::read(&completed_path).await.unwrap();
                    let png = avif_to_png(&source.source_id, &avif).unwrap();
                    assert!(png.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));
                }
                println!("downloaded {}", completed_path.display());
            }
        }
        assert!(
            failures.is_empty(),
            "live source failures:\n{}",
            failures.join("\n")
        );
    }
}
