//! Private, room-scoped author attachments. No workspace paths enter the protocol.
mod files;
mod removal;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use roomkit::model::{CompositeContent, EventContent, MediaContent, RoomId, TextContent};
use roomkit_ai::ImageResolver;
use roomkit_core::rules::transcript::Image;
use roomkit_tui_protocol::{
    ImageReference, ImageUpload, MAX_IMAGE_BYTES, MAX_IMAGE_PIXELS, MAX_IMAGES, MessageImages,
};
use std::{
    future::Future,
    io::{Cursor, Write},
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
};

/// Private PNG attachments stored by content digest and scoped to their conversation.
#[derive(Debug)]
pub struct ImageAttachments {
    root: PathBuf,
}
impl ImageAttachments {
    /// Open a store backed by the given directory. Files are created on first submission.
    pub fn new(root: PathBuf) -> Arc<Self> {
        Arc::new(Self { root })
    }
    fn directory(&self, room: &RoomId) -> PathBuf {
        self.root.join(digest(room.as_str().as_bytes()))
    }
    /// Validate and persist a complete batch and return opaque RoomKit media references.
    pub async fn prepare(
        self: &Arc<Self>,
        room: &RoomId,
        text: &str,
        images: &[ImageUpload],
    ) -> Result<EventContent, String> {
        if images.is_empty() || images.len() > MAX_IMAGES || text.len() > 65_536 {
            return Err("Attach between one and four images with at most 64 KiB of text".into());
        }
        let store = self.clone();
        let room = room.clone();
        let text = text.to_owned();
        let images = images.to_vec();
        tokio::task::spawn_blocking(move || store.save(&room, &text, &images))
            .await
            .map_err(|_| "Attachment worker stopped")?
    }
    fn save(
        &self,
        room: &RoomId,
        text: &str,
        images: &[ImageUpload],
    ) -> Result<EventContent, String> {
        // Validate the complete batch before writing any attachment.
        let decoded = images.iter().map(validate).collect::<Result<Vec<_>, _>>()?;
        private_directory(&self.root).map_err(|_| "Cannot open private attachment storage")?;
        let directory = self.directory(room);
        private_directory(&directory)
            .map_err(|_| "Cannot open this session's attachment storage")?;
        // Two digests make this path longer than the 259 characters Windows
        // accepts in its usual form. The canonical form has no such limit.
        #[cfg(windows)]
        let directory = directory
            .canonicalize()
            .map_err(|_| "Cannot open this session's attachment storage")?;
        let mut parts = Vec::new();
        if !text.is_empty() {
            parts.push(TextContent::new(text).into());
        }
        for (index, (image, bytes)) in images.iter().zip(decoded).enumerate() {
            let digest = digest(&bytes);
            let path = directory.join(format!("{digest}.png"));
            match std::fs::symlink_metadata(&path) {
                Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    let mut file = tempfile::NamedTempFile::new_in(&directory)
                        .map_err(|_| "Cannot create private image file")?;
                    file.write_all(&bytes)
                        .map_err(|_| "Cannot save attachment")?;
                    file.as_file()
                        .sync_all()
                        .map_err(|_| "Cannot flush attachment")?;
                    match file.persist_noclobber(&path) {
                        Ok(_) => {}
                        Err(e)
                            if e.error.kind() == std::io::ErrorKind::AlreadyExists
                                && std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) => {}
                        Err(_) => return Err("Cannot finish saving attachment".into()),
                    }
                }
                _ => return Err("Attachment storage contains an invalid file".into()),
            }
            let mut media = MediaContent::new(format!("attachment://{digest}"), "image/png")
                .map_err(|_| "Cannot compose image attachment")?;
            media.filename = Some(image.name.clone());
            media.caption = Some(format!(
                "Image {} · {}×{}",
                index + 1,
                image.width,
                image.height
            ));
            media.size_bytes = Some(bytes.len() as u64);
            parts.push(EventContent::Media(media));
        }
        CompositeContent::new(parts)
            .map(EventContent::Composite)
            .map_err(|_| "Cannot compose image message".into())
    }
    /// Read a verified PNG from its owning room. Call this from a blocking I/O worker.
    pub fn read_png(&self, room: &RoomId, reference: &str) -> Option<Vec<u8>> {
        let hash = attachment_digest(reference)?;
        let bytes = files::read(&self.root, &self.directory(room), hash)?;
        (digest(&bytes) == hash).then_some(bytes)
    }

    fn load(&self, image: &Image, room: &RoomId) -> Option<Image> {
        let bytes = self.read_png(room, image.url())?;
        Image::new(
            &format!("data:image/png;base64,{}", STANDARD.encode(bytes)),
            "image/png",
        )
    }
}
impl roomkit_tui_transport::ImageReader for ImageAttachments {
    fn read(&self, conversation: &str, reference: &str) -> Option<Vec<u8>> {
        self.read_png(&RoomId::new(conversation).ok()?, reference)
    }
}

impl ImageResolver for ImageAttachments {
    fn resolve<'a>(
        &'a self,
        image: &'a Image,
        room: &'a RoomId,
    ) -> Pin<Box<dyn Future<Output = Option<Image>> + Send + 'a>> {
        let store = Self {
            root: self.root.clone(),
        };
        let image = image.clone();
        let room = room.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || store.load(&image, &room))
                .await
                .ok()
                .flatten()
        })
    }
}
fn attachment_digest(reference: &str) -> Option<&str> {
    let hash = reference.strip_prefix("attachment://")?;
    (hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
    .then_some(hash)
}

/// Recognize the stored attachment layout, including events saved before thumbnail support.
pub(crate) fn project_images(content: &EventContent) -> Option<MessageImages> {
    let parts = match content {
        EventContent::Composite(group) => group.parts(),
        EventContent::Media(_) => std::slice::from_ref(content),
        _ => return None,
    };
    let (text_end, parts) = match parts.split_first()? {
        (EventContent::Text(text), rest) => (text.body.len(), rest),
        _ => (0, parts),
    };
    if !(1..=MAX_IMAGES).contains(&parts.len()) {
        return None;
    }
    let files = parts
        .iter()
        .map(|part| {
            let EventContent::Media(media) = part else {
                return None;
            };
            if media.mime_type != "image/png" {
                return None;
            }
            attachment_digest(&media.url)?;
            Some(ImageReference {
                reference: media.url.clone(),
                name: media.filename.clone().unwrap_or_else(|| "Image".into()),
            })
        })
        .collect::<Option<_>>()?;
    Some(MessageImages { text_end, files })
}

fn private_directory(path: &Path) -> std::io::Result<()> {
    #[cfg_attr(not(unix), expect(unused_mut))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let metadata = std::fs::symlink_metadata(path)?;
            if !metadata.is_dir() || metadata.file_type().is_symlink() {
                return Err(std::io::Error::other("Invalid attachment directory"));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if metadata.permissions().mode() & 0o077 != 0 {
                    return Err(std::io::Error::other("Attachment directory is not private"));
                }
            }
            Ok(())
        }
        Err(error) => Err(error),
    }
}
fn validate(image: &ImageUpload) -> Result<Vec<u8>, String> {
    if image.mime_type != "image/png"
        || image.data.len() > MAX_IMAGE_BYTES.div_ceil(3) * 4
        || image.name.is_empty()
        || image.name.len() > 128
        || image.name.contains(['/', '\\'])
        || image.name.chars().any(char::is_control)
        || image.width == 0
        || image.height == 0
        || u64::from(image.width) * u64::from(image.height) > MAX_IMAGE_PIXELS
    {
        return Err("Invalid attachment: use a PNG up to 4 MiB and 16 million pixels".into());
    }
    let bytes = STANDARD
        .decode(&image.data)
        .map_err(|_| "Invalid image encoding")?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err("Image exceeds 4 MiB".into());
    }
    let mut decoder = png::Decoder::new(Cursor::new(&bytes));
    decoder.set_limits(png::Limits {
        bytes: 128 * 1024 * 1024,
    });
    let mut reader = decoder.read_info().map_err(|_| "Invalid PNG image")?;
    if reader.info().width != image.width
        || reader.info().height != image.height
        || reader.info().animation_control.is_some()
    {
        return Err("Image dimensions differ or the PNG is animated".into());
    }
    let size = reader
        .output_buffer_size()
        .filter(|size| *size <= 128 * 1024 * 1024)
        .ok_or("Decoded image is too large")?;
    reader
        .next_frame(&mut vec![0; size])
        .map_err(|_| "Incomplete or damaged PNG image")?;
    Ok(bytes)
}

#[cfg(test)]
pub(crate) mod tests;

fn digest(bytes: impl AsRef<[u8]>) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    let mut text = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        let _ = write!(text, "{byte:02x}");
    }
    text
}
