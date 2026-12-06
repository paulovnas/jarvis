use super::{error, too_large, ArtifactError, MAX_BYTES};
use crate::agent::attachments;
use base64::{engine::general_purpose::STANDARD, Engine};
use regex::{Captures, Regex};
use std::{borrow::Cow, collections::HashMap, path::Path, sync::LazyLock};

static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"jarvis-image:([0-9A-Za-z_-]*)").expect("constant image reference pattern")
});
static EMBEDDED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"data:image/(?:png|jpeg|webp|gif);jarvis-id=([a-f0-9]{32});base64,[A-Za-z0-9+/]+={0,2}",
    )
    .expect("constant embedded image pattern")
});

pub(super) fn has_references(html: &str) -> bool {
    REFERENCE.is_match(html)
}

pub(super) fn source(html: &str) -> Cow<'_, str> {
    EMBEDDED.replace_all(html, |capture: &Captures<'_>| {
        format!("jarvis-image:{}", &capture[1])
    })
}

fn data_url(home: &Path, conversation: &str, id: &str) -> Result<String, ArtifactError> {
    let bytes = attachments::image_source(home, conversation, id).map_err(|_| {
        error("artifact_image", "A imagem não está disponível nesta conversa. Consulte artifact_list_images para escolher o anexo original.")
    })?;
    let mime = match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Png) => "image/png",
        Ok(image::ImageFormat::Jpeg) => "image/jpeg",
        Ok(image::ImageFormat::WebP) => "image/webp",
        Ok(image::ImageFormat::Gif) => "image/gif",
        _ => {
            return Err(error(
                "artifact_image",
                "Use uma imagem PNG, JPEG, WebP ou GIF.",
            ))
        }
    };
    if base64::encoded_len(bytes.len(), true).is_none_or(|len| len > MAX_BYTES) {
        return Err(too_large());
    }
    // Keep the reference recoverable for editing, with the original bytes in the standalone HTML.
    Ok(format!(
        "data:{mime};jarvis-id={id};base64,{}",
        STANDARD.encode(bytes)
    ))
}

pub(super) fn embed(
    home: &Path,
    conversation: &str,
    html: &str,
    prior: &str,
) -> Result<Vec<u8>, ArtifactError> {
    if html.len() > MAX_BYTES {
        return Err(too_large());
    }
    let mut urls: HashMap<&str, Cow<'_, str>> = EMBEDDED
        .captures_iter(prior)
        .map(|capture| {
            (
                capture.get(1).expect("image id capture").as_str(),
                Cow::Borrowed(capture.get(0).expect("image URL capture").as_str()),
            )
        })
        .collect();
    let mut output = Vec::with_capacity(html.len());
    let mut cursor = 0;
    for reference in REFERENCE.captures_iter(html) {
        let token = reference.get(0).expect("image reference capture");
        let id = reference.get(1).expect("image id capture").as_str();
        let url = match urls.entry(id) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(Cow::Owned(data_url(home, conversation, id)?))
            }
        };
        let before = &html.as_bytes()[cursor..token.start()];
        if output.len() + before.len() + url.len() > MAX_BYTES {
            return Err(too_large());
        }
        output.extend_from_slice(before);
        output.extend_from_slice(url.as_bytes());
        cursor = token.end();
    }
    let rest = &html.as_bytes()[cursor..];
    if output.len() + rest.len() > MAX_BYTES {
        return Err(too_large());
    }
    output.extend_from_slice(rest);
    Ok(output)
}
