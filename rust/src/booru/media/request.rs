use crate::api::booru_download::PreparedDownload;
use crate::api::booru_models::{MediaType, MediaVariantKind};
use crate::booru::adapter::PreparedMedia;
use crate::booru::error::{BooruError, BooruResult};
use crate::booru::media::validation::{is_windows_device_name, validate_filename_component};

pub fn prepared_download(
    source_id: &str,
    post_id: &str,
    variant: MediaVariantKind,
    prepared: PreparedMedia,
) -> BooruResult<PreparedDownload> {
    validate_filename_component(source_id, source_id)?;
    validate_filename_component(source_id, post_id)?;
    let extension = prepared
        .media
        .extension
        .as_deref()
        .map(|value| value.trim_start_matches('.').to_ascii_lowercase())
        .filter(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_alphanumeric()))
        .or_else(|| {
            match prepared.media.media_type {
                Some(MediaType::Jpeg) => Some("jpg"),
                Some(MediaType::Png) => Some("png"),
                Some(MediaType::Gif) => Some("gif"),
                Some(MediaType::Webp) => Some("webp"),
                Some(MediaType::Avif) => Some("avif"),
                Some(MediaType::Mp4) => Some("mp4"),
                Some(MediaType::Webm) => Some("webm"),
                _ => None,
            }
            .map(str::to_owned)
        })
        .unwrap_or_else(|| "bin".to_owned());
    let variant_suffix = match variant {
        MediaVariantKind::Original => String::new(),
        MediaVariantKind::Thumbnail => "_thumbnail".to_owned(),
        MediaVariantKind::Preview => "_preview".to_owned(),
        MediaVariantKind::Sample => "_sample".to_owned(),
    };
    let filename = format!("{post_id}{variant_suffix}.{extension}");
    validate_filename_component(source_id, &filename)?;
    // No declared image/video kind means an opaque original file (for example
    // Ugoira ZIP or Flash), not an implicit image. Preserve its real extension.
    let allowed_media_kinds = prepared
        .media
        .media_type
        .map(MediaType::kind)
        .into_iter()
        .collect();
    let Ok(url) = reqwest::Url::parse(&prepared.media.url) else {
        return Err(BooruError::invalid_response(source_id));
    };
    let original_filename = original_filename(&url, &extension);
    Ok(PreparedDownload {
        source_id: source_id.to_owned(),
        post_id: post_id.to_owned(),
        variant,
        url: prepared.media.url,
        headers: prepared.headers,
        expected_bytes_decimal: prepared.media.byte_length.map(|value| value.to_string()),
        allowed_media_kinds,
        checksum: prepared.media.checksum,
        filename,
        original_filename,
    })
}

/// Longest stem kept, in characters and in UTF-8 bytes. Most file systems
/// allow 255 bytes per name; the margin leaves room for the extension, a
/// conflict suffix and the partial-file prefix and suffix.
const MAX_ORIGINAL_STEM_CHARS: usize = 150;
const MAX_ORIGINAL_STEM_BYTES: usize = 200;

/// The last segment of [url], percent-decoded, without its own extension and
/// with [extension] instead. Characters no file system accepts become `_`,
/// whitespace runs one space, and Windows device names get a `_` prefix.
fn original_filename(url: &reqwest::Url, extension: &str) -> Option<String> {
    let segment = url
        .path_segments()?
        .rev()
        .find(|segment| !segment.is_empty())?;
    let decoded = percent_encoding::percent_decode_str(segment).decode_utf8_lossy();
    let stem = match decoded.rsplit_once('.') {
        Some((stem, suffix))
            if !suffix.is_empty()
                && suffix.len() <= 10
                && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric()) =>
        {
            stem
        }
        _ => decoded.as_ref(),
    };
    let mut safe = String::with_capacity(stem.len());
    for character in stem.chars() {
        let character = match character {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            character if character.is_whitespace() => ' ',
            character if character.is_control() => '_',
            character => character,
        };
        if character == ' ' && (safe.is_empty() || safe.ends_with(' ')) {
            continue;
        }
        safe.push(character);
    }
    let mut stem = String::new();
    for character in safe.chars().take(MAX_ORIGINAL_STEM_CHARS) {
        if stem.len() + character.len_utf8() > MAX_ORIGINAL_STEM_BYTES {
            break;
        }
        stem.push(character);
    }
    let stem = stem
        .trim_start_matches(['.', ' '])
        .trim_end_matches(['.', ' ']);
    if stem.is_empty() {
        return None;
    }
    let prefix = if is_windows_device_name(stem) {
        "_"
    } else {
        ""
    };
    Some(format!("{prefix}{stem}.{extension}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::booru_models::MediaVariantKind;
    use crate::booru::model::MediaVariant;

    #[test]
    fn originals_keep_their_real_extension_and_declared_kind() {
        for (extension, media_type) in [
            ("mp4", Some(MediaType::Mp4)),
            ("webm", Some(MediaType::Webm)),
            ("zip", None),
            ("swf", None),
            ("unknown", None),
        ] {
            let prepared = PreparedMedia {
                media: MediaVariant {
                    kind: MediaVariantKind::Original,
                    url: format!("https://cdn.donmai.us/file.{extension}"),
                    width: None,
                    height: None,
                    byte_length: Some(12),
                    media_type,
                    extension: Some(extension.to_owned()),
                    checksum: None,
                },
                headers: Vec::new(),
            };
            let result =
                prepared_download("danbooru", "12408475", MediaVariantKind::Original, prepared)
                    .unwrap();
            assert_eq!(result.filename, format!("12408475.{extension}"));
            assert_eq!(
                result.allowed_media_kinds,
                media_type
                    .map(MediaType::kind)
                    .into_iter()
                    .collect::<Vec<_>>()
            );
            assert_eq!(result.expected_bytes_decimal.as_deref(), Some("12"));
        }
    }

    #[test]
    fn source_aware_filename_uses_variant_suffix() {
        let prepared = PreparedMedia {
            media: MediaVariant {
                kind: MediaVariantKind::Sample,
                url: "https://files.yande.re/a.jpg".to_owned(),
                width: None,
                height: None,
                byte_length: None,
                media_type: Some(MediaType::Jpeg),
                extension: Some("jpg".to_owned()),
                checksum: None,
            },
            headers: Vec::new(),
        };
        assert_eq!(
            prepared_download("yande", "123", MediaVariantKind::Sample, prepared)
                .unwrap()
                .filename,
            "123_sample.jpg"
        );
    }

    fn original(url: &str, extension: &str) -> Option<String> {
        original_filename(&reqwest::Url::parse(url).unwrap(), extension)
    }

    #[test]
    fn original_filename_keeps_the_decoded_tags_of_the_url() {
        assert_eq!(
            original(
                "https://files.yande.re/image/0123abcd/yande.re%20123456%20hatsune_miku%20vocaloid.png",
                "png"
            )
            .as_deref(),
            Some("yande.re 123456 hatsune_miku vocaloid.png")
        );
        assert_eq!(
            original(
                "https://konachan.com/jpeg/0123abcd/Konachan.com%20-%20345678%20aqua_eyes%20%E5%88%9D%E9%9F%B3.jpg",
                "jpg"
            )
            .as_deref(),
            Some("Konachan.com - 345678 aqua_eyes 初音.jpg")
        );
        assert_eq!(
            original("https://cdn.donmai.us/original/ab/cd/abcdef0123.png", "png").as_deref(),
            Some("abcdef0123.png")
        );
    }

    #[test]
    fn original_filename_takes_the_media_extension() {
        assert_eq!(
            original("https://example.com/a/name.jpeg", "jpg").as_deref(),
            Some("name.jpg")
        );
        assert_eq!(
            original("https://example.com/a/name", "webm").as_deref(),
            Some("name.webm")
        );
        // A dot inside the name is not an extension.
        assert_eq!(
            original("https://example.com/a/v1.2%20final%20cut", "mp4").as_deref(),
            Some("v1.2 final cut.mp4")
        );
    }

    #[test]
    fn original_filename_is_safe_on_every_file_system() {
        assert_eq!(
            original(
                "https://example.com/a/%3Ca%3E%3A%22b%5Cc%7Cd%3F*%01e%2Ff.png",
                "png"
            )
            .as_deref(),
            Some("_a___b_c_d___e_f.png")
        );
        assert_eq!(
            original(
                "https://example.com/a/%20%20..hidden%09%20name.%20.png",
                "png"
            )
            .as_deref(),
            Some("hidden name.png")
        );
        assert_eq!(
            original("https://example.com/a/CON.png", "png").as_deref(),
            Some("_CON.png")
        );
        assert_eq!(
            original("https://example.com/a/lpt1.png", "png").as_deref(),
            Some("_lpt1.png")
        );
        // Not UTF-8: replaced, never rejected.
        assert_eq!(
            original("https://example.com/a/%FFname.png", "png").as_deref(),
            Some("\u{FFFD}name.png")
        );
    }

    #[test]
    fn original_filename_is_absent_without_a_usable_name() {
        assert_eq!(original("https://example.com/", "png"), None);
        assert_eq!(original("https://example.com/a/...png", "png"), None);
        assert_eq!(original("https://example.com/a/%20.png", "png"), None);
        // A trailing slash names the segment before it.
        assert_eq!(
            original("https://example.com/a/name/", "png").as_deref(),
            Some("name.png")
        );
    }

    #[test]
    fn original_filename_is_shortened_on_a_character_boundary() {
        let long = "tag_".repeat(100);
        let name = original(&format!("https://example.com/a/{long}.png"), "png").unwrap();
        assert_eq!(name.chars().count(), MAX_ORIGINAL_STEM_CHARS + ".png".len());

        let wide = "%E5%88%9D".repeat(100);
        let name = original(&format!("https://example.com/a/{wide}.png"), "png").unwrap();
        let stem = name.strip_suffix(".png").unwrap();
        assert!(stem.len() <= MAX_ORIGINAL_STEM_BYTES);
        assert!(stem.chars().all(|character| character == '初'));

        // A cut that ends in spaces or dots does not leave them behind.
        let spaced = format!("{}%20bbbb.png", "a".repeat(MAX_ORIGINAL_STEM_CHARS - 1));
        let name = original(&format!("https://example.com/a/{spaced}"), "png").unwrap();
        assert_eq!(
            name,
            format!("{}.png", "a".repeat(MAX_ORIGINAL_STEM_CHARS - 1))
        );
    }

    #[test]
    fn prepared_download_offers_both_names() {
        let prepared = PreparedMedia {
            media: MediaVariant {
                kind: MediaVariantKind::Original,
                url: "https://files.yande.re/image/ab/yande.re%201%20a%20b.png".to_owned(),
                width: None,
                height: None,
                byte_length: None,
                media_type: Some(MediaType::Png),
                extension: Some("png".to_owned()),
                checksum: None,
            },
            headers: Vec::new(),
        };
        let result = prepared_download("yande", "1", MediaVariantKind::Original, prepared).unwrap();
        assert_eq!(result.filename, "1.png");
        assert_eq!(
            result.original_filename.as_deref(),
            Some("yande.re 1 a b.png")
        );
    }
}
