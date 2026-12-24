//! Files inside a container: directory listings and text previews.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileKind {
    File,
    Dir,
    Symlink,
    /// Device, socket, pipe.
    Other,
}

impl FileKind {
    /// From the type bits of a Unix `st_mode`.
    pub fn from_mode(mode: u32) -> Self {
        match mode & 0o170_000 {
            0o100_000 => Self::File,
            0o040_000 => Self::Dir,
            0o120_000 => Self::Symlink,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    pub kind: FileKind,
    pub size: u64,
    /// Unix seconds.
    pub mtime: i64,
    /// Permission bits (`0o7777`).
    pub mode: u32,
    /// Names when the container knows them, else ids.
    pub owner: String,
    pub group: String,
    /// Where a symlink points, as written in it.
    pub link_target: Option<String>,
    /// What a symlink leads to; `None` when broken or not known.
    pub link_kind: Option<FileKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirListing {
    pub path: String,
    /// Directories first, then by name.
    pub entries: Vec<FileEntry>,
    /// Some entries are left out: the directory is too large, or could not
    /// be read to its end (see `via_archive`).
    pub truncated: bool,
    /// Read from an archive of the directory, because the container is not
    /// running or has no shell.
    pub via_archive: bool,
}

/// The start of a file, for the preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileContent {
    /// Path of the file itself, after following symlinks.
    pub path: String,
    pub size: u64,
    /// `None` for a binary file.
    pub text: Option<String>,
    /// Only the first bytes are in `text`.
    pub truncated: bool,
}

/// A plain file name that can be created in a directory.
pub fn is_valid_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.chars().any(char::is_control)
}

/// Puts directories (and links to them) first, then sorts by name.
pub fn sort_entries(entries: &mut [FileEntry]) {
    entries.sort_by_cached_key(|e| {
        let dir = e.kind == FileKind::Dir || e.link_kind == Some(FileKind::Dir);
        (!dir, e.name.to_lowercase(), e.name.clone())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_file_names() {
        for ok in ["a.txt", ".env", "báo cáo.txt", "-x", "..."] {
            assert!(is_valid_file_name(ok), "{ok}");
        }
        for bad in ["", ".", "..", "a/b", "/a", "a\nb", &"x".repeat(256)] {
            assert!(!is_valid_file_name(bad), "{bad:?}");
        }
    }
}
