use crate::api::booru_models::{AuthKind, BooruProtocol, CustomSource};
use crate::booru::capabilities::capabilities;
use crate::booru::error::{BooruError, BooruErrorCode, BooruResult};
use crate::booru::source::{
    all_ratings, builtin_sources, finalize_capabilities, moebooru_ratings, ProtocolFamily,
    SourceDefinition,
};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Mutex, OnceLock, PoisonError};
use url::{Host, Url};

pub const MAX_CUSTOM_SOURCES: usize = 16;
const MAX_NAME_CHARS: usize = 40;
const MAX_EXTRA_HOSTS: usize = 8;
const ID_PREFIX: &str = "custom-";

const KEY_ID: &str = "booru.error.customSourceId";
const KEY_NAME: &str = "booru.error.customSourceName";
const KEY_ADDRESS: &str = "booru.error.customSourceAddress";
const KEY_HOST: &str = "booru.error.customSourceHost";
const KEY_PROTOCOL: &str = "booru.error.customSourceProtocol";
const KEY_LIMIT: &str = "booru.error.customSourceLimit";
const KEY_BUILTIN: &str = "booru.error.customSourceBuiltin";
const KEY_DUPLICATE: &str = "booru.error.duplicateSource";

const LOCAL_SUFFIXES: [&str; 5] = ["localhost", "local", "internal", "lan", "home.arpa"];

pub fn is_custom_id(id: &str) -> bool {
    id.starts_with(ID_PREFIX)
}

impl CustomSource {
    pub fn site_host(&self) -> BooruResult<String> {
        let url = Url::parse(self.address.trim()).map_err(|_| rejected(KEY_ADDRESS, "address"))?;
        if url.scheme() != "https" {
            return Err(rejected(KEY_ADDRESS, "scheme"));
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(rejected(KEY_ADDRESS, "credentials"));
        }
        if url.port().is_some() {
            return Err(rejected(KEY_ADDRESS, "port"));
        }
        if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
            return Err(rejected(KEY_ADDRESS, "path"));
        }
        match url.host() {
            Some(Host::Domain(domain)) if is_public_hostname(domain) => Ok(domain.to_owned()),
            _ => Err(rejected(KEY_ADDRESS, "host")),
        }
    }

    pub fn to_definition(&self) -> BooruResult<SourceDefinition> {
        check_id(&self.id)?;
        let name = clean_name(&self.name)?;
        let family = match self.protocol {
            BooruProtocol::Danbooru => ProtocolFamily::Danbooru,
            BooruProtocol::GelbooruDapi => ProtocolFamily::Gelbooru,
            BooruProtocol::Moebooru => ProtocolFamily::Moebooru,
            _ => return Err(rejected(KEY_PROTOCOL, "protocol")),
        };
        let site = self.site_host()?;
        let extra = self.extra_media_hosts(&site)?;

        let (max_page_size, ratings, autocomplete, related) = match family {
            ProtocolFamily::Danbooru => (200, all_ratings(), true, false),
            ProtocolFamily::Gelbooru => (100, all_ratings(), false, false),
            _ => (100, moebooru_ratings(), true, true),
        };
        let base = format!("https://{site}");
        let hosts = std::iter::once(site).chain(extra).collect::<Vec<_>>();
        let mut definition = SourceDefinition {
            id: intern(&self.id),
            display_name: intern(&name),
            family,
            api_base: intern(&base),
            web_base: intern(&base),
            referer: intern(&format!("{base}/")),
            allowed_hosts: intern_hosts(&hosts),
            allowed_host_suffixes: &[],
            max_page_size,
            requests_per_minute: 30,
            max_concurrency: 2,
            enabled_by_default: true,
            is_ai_source: false,
            signed_media: None,
            capabilities: capabilities(ratings, AuthKind::None, autocomplete, related, false),
        };
        finalize_capabilities(&mut definition);
        Ok(definition)
    }

    fn extra_media_hosts(&self, site: &str) -> BooruResult<Vec<String>> {
        if self.extra_hosts.len() > MAX_EXTRA_HOSTS {
            return Err(rejected(KEY_HOST, "too-many"));
        }
        let mut hosts = BTreeSet::new();
        for raw in &self.extra_hosts {
            let host = match Host::parse(raw.trim()) {
                Ok(Host::Domain(domain)) if is_public_hostname(&domain) => domain,
                _ => return Err(rejected(KEY_HOST, "host")),
            };
            if host != site {
                hosts.insert(host);
            }
        }
        Ok(hosts.into_iter().collect())
    }
}

pub fn definitions(custom: &[CustomSource]) -> BooruResult<Vec<SourceDefinition>> {
    if custom.len() > MAX_CUSTOM_SOURCES {
        return Err(rejected(KEY_LIMIT, "limit"));
    }
    let builtin = builtin_sources();
    let mut ids = HashSet::new();
    let mut sites = HashSet::new();
    let mut definitions = Vec::with_capacity(custom.len());
    for source in custom {
        let definition = source.to_definition()?;
        let site = source.site_host()?;
        if !ids.insert(definition.id) || !sites.insert(site.clone()) {
            return Err(rejected(KEY_DUPLICATE, "duplicate"));
        }
        if builtin.iter().any(|known| known.allows_host(&site)) {
            return Err(rejected(KEY_BUILTIN, "builtin"));
        }
        definitions.push(definition);
    }
    Ok(definitions)
}

fn rejected(key: &str, detail: &str) -> BooruError {
    BooruError::new(BooruErrorCode::InvalidRequest, None, key).with_details(detail.to_owned())
}

fn check_id(id: &str) -> BooruResult<()> {
    let valid = id.strip_prefix(ID_PREFIX).is_some_and(|tail| {
        (6..=24).contains(&tail.len())
            && tail
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    });
    if valid {
        Ok(())
    } else {
        Err(rejected(KEY_ID, "id"))
    }
}

fn clean_name(name: &str) -> BooruResult<String> {
    let name = name.trim();
    let length = name.chars().count();
    if length == 0 || length > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(rejected(KEY_NAME, "name"));
    }
    Ok(name.to_owned())
}

fn is_public_hostname(host: &str) -> bool {
    if host.len() > 253 {
        return false;
    }
    let labels = host.split('.').collect::<Vec<_>>();
    let label_ok = |label: &&str| {
        (1..=63).contains(&label.len())
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    };
    let top_is_number = labels
        .last()
        .is_none_or(|top| top.bytes().all(|byte| byte.is_ascii_digit()));
    labels.len() >= 2
        && labels.iter().all(label_ok)
        && !top_is_number
        && !LOCAL_SUFFIXES
            .iter()
            .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")))
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn intern(value: &str) -> &'static str {
    static POOL: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut pool = lock(POOL.get_or_init(Default::default));
    if let Some(existing) = pool.get(value) {
        return existing;
    }
    let leaked: &'static str = Box::leak(value.to_owned().into_boxed_str());
    pool.insert(leaked);
    leaked
}

fn intern_hosts(hosts: &[String]) -> &'static [&'static str] {
    static POOL: OnceLock<Mutex<HashMap<Vec<&'static str>, &'static [&'static str]>>> =
        OnceLock::new();
    let key = hosts.iter().map(|host| intern(host)).collect::<Vec<_>>();
    let mut pool = lock(POOL.get_or_init(Default::default));
    if let Some(existing) = pool.get(&key) {
        return existing;
    }
    let leaked: &'static [&'static str] = Box::leak(key.clone().into_boxed_slice());
    pool.insert(key, leaked);
    leaked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::booru_models::{CapabilityAvailability, ContentRating};

    fn source(address: &str) -> CustomSource {
        CustomSource {
            id: "custom-abc123".to_owned(),
            name: "My mirror".to_owned(),
            address: address.to_owned(),
            protocol: BooruProtocol::Danbooru,
            extra_hosts: Vec::new(),
        }
    }

    fn rejection(result: BooruResult<SourceDefinition>) -> (String, String) {
        let error = result.unwrap_err();
        assert_eq!(error.code, BooruErrorCode::InvalidRequest);
        (error.user_message_key, error.details.unwrap_or_default())
    }

    #[test]
    fn builds_a_definition_that_reaches_only_its_own_hosts() {
        let mut custom = source("https://Mirror.Example.org/");
        custom.extra_hosts = vec!["CDN.example.org".into(), " cdn.example.org ".into()];
        let definition = custom.to_definition().unwrap();
        assert_eq!(definition.id, "custom-abc123");
        assert_eq!(definition.display_name, "My mirror");
        assert_eq!(definition.api_base, "https://mirror.example.org");
        assert_eq!(definition.web_base, "https://mirror.example.org");
        assert_eq!(definition.referer, "https://mirror.example.org/");
        assert_eq!(
            definition.allowed_hosts,
            ["mirror.example.org", "cdn.example.org"]
        );
        assert!(definition.allowed_host_suffixes.is_empty());
        for allowed in ["mirror.example.org", "cdn.example.org", "CDN.example.org."] {
            assert!(definition.allows_host(allowed), "{allowed}");
        }
        for refused in [
            "example.org",
            "img.mirror.example.org",
            "mirror.example.org.evil.test",
            "evilmirror.example.org",
            "evil.test",
        ] {
            assert!(!definition.allows_host(refused), "{refused}");
        }
    }

    #[test]
    fn custom_sources_are_anonymous_and_follow_their_family() {
        for (protocol, family, ratings) in [
            (BooruProtocol::Danbooru, ProtocolFamily::Danbooru, 4),
            (BooruProtocol::GelbooruDapi, ProtocolFamily::Gelbooru, 4),
            (BooruProtocol::Moebooru, ProtocolFamily::Moebooru, 3),
        ] {
            let mut custom = source("https://mirror.example.org");
            custom.protocol = protocol;
            let definition = custom.to_definition().unwrap();
            assert_eq!(definition.family, family);
            let capabilities = &definition.capabilities;
            assert_eq!(capabilities.auth_kind, AuthKind::None);
            assert_eq!(capabilities.ratings.len(), ratings);
            assert!(!capabilities.sorts.search.is_empty());
            assert_eq!(definition.to_api().source_id, "custom-abc123");
        }
        for protocol in [
            BooruProtocol::Danbooru,
            BooruProtocol::GelbooruDapi,
            BooruProtocol::Moebooru,
        ] {
            let mut other = source("https://mirror.example.org");
            other.protocol = protocol;
            let definition = other.to_definition().unwrap();
            assert!(
                definition.capabilities.supports_autocomplete,
                "{protocol:?}"
            );
            assert_ne!(
                definition.capabilities.discovery.common_tags,
                CapabilityAvailability::Unsupported,
                "{protocol:?}"
            );
            assert!(!definition
                .capabilities
                .ratings
                .contains(&ContentRating::Unknown));
        }
    }

    #[test]
    fn only_the_three_generic_protocols_are_accepted() {
        for protocol in [
            BooruProtocol::WallhavenV1,
            BooruProtocol::AnimePicturesV3,
            BooruProtocol::Zerochan,
        ] {
            let mut custom = source("https://mirror.example.org");
            custom.protocol = protocol;
            assert_eq!(rejection(custom.to_definition()).0, KEY_PROTOCOL);
        }
    }

    #[test]
    fn rejects_addresses_that_are_not_a_plain_https_site() {
        for (address, detail) in [
            ("", "address"),
            ("mirror.example.org", "address"),
            ("http://mirror.example.org", "scheme"),
            ("ftp://mirror.example.org", "scheme"),
            ("https://user:pass@mirror.example.org", "credentials"),
            ("https://user@mirror.example.org", "credentials"),
            ("https://mirror.example.org:8443", "port"),
            ("https://mirror.example.org/booru", "path"),
            ("https://mirror.example.org/?tags=x", "path"),
            ("https://mirror.example.org/#top", "path"),
            ("https://127.0.0.1", "host"),
            ("https://[::1]", "host"),
            ("https://2130706433", "host"),
            ("https://0x7f.1", "host"),
            ("https://localhost", "host"),
            ("https://printer.local", "host"),
            ("https://box.internal", "host"),
            ("https://app.localhost", "host"),
            ("https://nodots", "host"),
            ("https://mirror.example.org.", "host"),
            ("https://-bad.example.org", "host"),
            ("https://under_score.example.org", "host"),
            ("https://*.example.org", "host"),
        ] {
            let (key, found) = rejection(source(address).to_definition());
            assert_eq!(key, KEY_ADDRESS, "{address}");
            assert_eq!(found, detail, "{address}");
        }
    }

    #[test]
    fn an_explicit_default_port_is_the_same_address() {
        let definition = source("https://mirror.example.org:443/").to_definition();
        assert_eq!(definition.unwrap().api_base, "https://mirror.example.org");
    }

    #[test]
    fn internationalized_hosts_are_kept_as_ascii() {
        let definition = source("https://例え.jp").to_definition().unwrap();
        assert_eq!(definition.allowed_hosts, ["xn--r8jz45g.jp"]);
    }

    #[test]
    fn rejects_unsafe_extra_hosts() {
        for raw in [
            "*.example.org",
            "https://cdn.example.org",
            "cdn.example.org/img",
            "cdn.example.org:8443",
            "user@cdn.example.org",
            "10.0.0.1",
            "localhost",
            "cdn",
            "",
            "   ",
        ] {
            let mut custom = source("https://mirror.example.org");
            custom.extra_hosts = vec![raw.to_owned()];
            let (key, _) = rejection(custom.to_definition());
            assert_eq!(key, KEY_HOST, "{raw:?}");
        }
        let mut custom = source("https://mirror.example.org");
        custom.extra_hosts = (0..=MAX_EXTRA_HOSTS)
            .map(|number| format!("cdn{number}.example.org"))
            .collect();
        assert_eq!(rejection(custom.to_definition()).0, KEY_HOST);
    }

    #[test]
    fn the_site_is_not_repeated_among_the_extra_hosts() {
        let mut custom = source("https://mirror.example.org");
        custom.extra_hosts = vec!["mirror.example.org".into()];
        let definition = custom.to_definition().unwrap();
        assert_eq!(definition.allowed_hosts, ["mirror.example.org"]);
    }

    #[test]
    fn checks_ids_and_names() {
        for id in [
            "",
            "yande",
            "custom-",
            "custom-abc",
            "custom-ABCDEF",
            "custom-abc_123",
            "custom-abc/123",
            "custom-../etc12",
            "custom-aaaaaaaaaaaaaaaaaaaaaaaaa",
        ] {
            let mut custom = source("https://mirror.example.org");
            custom.id = id.to_owned();
            assert_eq!(rejection(custom.to_definition()).0, KEY_ID, "{id:?}");
        }
        for name in ["", "   ", "tab\there", &"x".repeat(MAX_NAME_CHARS + 1)] {
            let mut custom = source("https://mirror.example.org");
            custom.name = name.to_owned();
            assert_eq!(rejection(custom.to_definition()).0, KEY_NAME, "{name:?}");
        }
        let mut custom = source("https://mirror.example.org");
        custom.name = "  Ñandú 鏡  ".to_owned();
        assert_eq!(custom.to_definition().unwrap().display_name, "Ñandú 鏡");
    }

    #[test]
    fn equal_definitions_share_one_copy_of_their_strings() {
        let first = source("https://share.example.org").to_definition().unwrap();
        let second = source("https://share.example.org").to_definition().unwrap();
        assert!(std::ptr::eq(first.id, second.id));
        assert!(std::ptr::eq(first.api_base, second.api_base));
        assert!(std::ptr::eq(first.allowed_hosts, second.allowed_hosts));
    }

    #[test]
    fn checks_the_set_of_sources() {
        let make = |id: &str, address: &str| CustomSource {
            id: id.to_owned(),
            ..source(address)
        };
        let ok = definitions(&[
            make("custom-aaaaaa", "https://one.example.org"),
            make("custom-bbbbbb", "https://two.example.org"),
        ])
        .unwrap();
        assert_eq!(ok.len(), 2);

        let same_id = definitions(&[
            make("custom-aaaaaa", "https://one.example.org"),
            make("custom-aaaaaa", "https://two.example.org"),
        ]);
        assert_eq!(same_id.unwrap_err().user_message_key, KEY_DUPLICATE);

        let same_site = definitions(&[
            make("custom-aaaaaa", "https://one.example.org"),
            make("custom-bbbbbb", "https://ONE.example.org"),
        ]);
        assert_eq!(same_site.unwrap_err().user_message_key, KEY_DUPLICATE);

        for built_in in [
            "https://danbooru.donmai.us",
            "https://yande.re",
            "https://www.zerochan.net",
        ] {
            let result = definitions(&[make("custom-aaaaaa", built_in)]);
            assert_eq!(
                result.unwrap_err().user_message_key,
                KEY_BUILTIN,
                "{built_in}"
            );
        }

        let many = (0..=MAX_CUSTOM_SOURCES)
            .map(|number| {
                make(
                    &format!("custom-src{number:03}"),
                    &format!("https://s{number}.example.org"),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(definitions(&many).unwrap_err().user_message_key, KEY_LIMIT);
        assert!(definitions(&many[..MAX_CUSTOM_SOURCES]).is_ok());
    }
}
