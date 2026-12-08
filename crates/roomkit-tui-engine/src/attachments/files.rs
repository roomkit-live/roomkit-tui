//! Read regular files beneath a room's private directory, within the upload limit.
use roomkit_tui_protocol::MAX_IMAGE_BYTES;
use std::{fs::File, io::Read, path::Path};

pub(super) fn read(root: &Path, room: &Path, digest: &str) -> Option<Vec<u8>> {
    let name = format!("{digest}.png");
    #[cfg(unix)]
    let file: File = {
        use rustix::fs::{Mode, OFlags, open, openat};
        let directory = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let root = open(root.components().as_path(), directory, Mode::empty()).ok()?;
        let room = openat(root, room.file_name()?, directory, Mode::empty()).ok()?;
        openat(
            room,
            name.as_str(),
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .ok()?
        .into()
    };
    #[cfg(not(unix))]
    let file = {
        if !directory_exists(root).ok()? || !directory_exists(room).ok()? {
            return None;
        }
        let path = room.join(name);
        if !std::fs::symlink_metadata(&path).ok()?.is_file() {
            return None;
        }
        File::open(path).ok()?
    };
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_IMAGE_BYTES as u64 {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_IMAGE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_IMAGE_BYTES).then_some(bytes)
}

#[cfg(not(unix))]
pub(super) fn directory_exists(path: &Path) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(std::io::Error::other("Invalid attachment directory")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}
