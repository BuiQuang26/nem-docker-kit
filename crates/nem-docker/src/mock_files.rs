//! Sample files for the containers of the demo servers. Uploads are kept.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use nem_core::{DirListing, FileContent, FileEntry, FileKind, is_valid_file_name, join_path};
use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::files::{
    MAX_PREVIEW, bad_request, check_path, listing, not_found, preview, resolve_link,
};
use crate::tar::{file_header, file_trailer};
use crate::{DockerError, Upload};

const CREATED: i64 = 1_766_000_000;

#[derive(Debug, Clone)]
enum Node {
    Dir,
    File { content: Vec<u8>, mode: u32 },
    Link(String),
}

/// Files by absolute path.
type Tree = BTreeMap<String, Node>;

/// Shared by clones, like the rest of the sample state.
#[derive(Debug, Clone, Default)]
pub(crate) struct MockFiles(Arc<Mutex<BTreeMap<String, Tree>>>);

fn sample() -> Tree {
    let mut tree = Tree::new();
    for dir in [
        "/",
        "/app",
        "/app/config",
        "/etc",
        "/run",
        "/tmp",
        "/usr",
        "/usr/bin",
        "/var",
        "/var/log",
    ] {
        tree.insert(dir.into(), Node::Dir);
    }
    for (path, content, mode) in [
        (
            "/app/server.js",
            "import http from \"node:http\";\n\nhttp.createServer((_, res) => res.end(\"ok\")).listen(8080);\n",
            0o644,
        ),
        (
            "/app/package.json",
            "{\n  \"name\": \"sample\",\n  \"type\": \"module\"\n}\n",
            0o644,
        ),
        ("/app/config/default.yml", "log:\n  level: info\n", 0o640),
        ("/etc/hostname", "sample\n", 0o644),
        ("/etc/hosts", "127.0.0.1 localhost\n", 0o644),
        ("/usr/bin/env", "\u{7f}ELF\0\0", 0o755),
        ("/var/log/app.log", "started\nlistening on :8080\n", 0o644),
    ] {
        let content = content.as_bytes().to_vec();
        tree.insert(path.into(), Node::File { content, mode });
    }
    tree.insert("/bin".into(), Node::Link("usr/bin".into()));
    tree.insert("/var/run".into(), Node::Link("/run".into()));
    tree
}

/// The path with the links on it followed.
fn real(tree: &Tree, path: &str) -> String {
    let mut at = String::from("/");
    for part in path.split('/').filter(|p| !p.is_empty()) {
        at = join_path(&at, part);
        if let Some(Node::Link(to)) = tree.get(&at) {
            at = resolve_link(&at, to);
        }
    }
    at
}

impl MockFiles {
    fn all(&self) -> MutexGuard<'_, BTreeMap<String, Tree>> {
        self.0.lock().unwrap()
    }

    fn with<R>(&self, id: &str, f: impl FnOnce(&mut Tree) -> R) -> R {
        f(self.all().entry(id.to_owned()).or_insert_with(sample))
    }

    pub fn list(&self, id: &str, path: &str, stopped: bool) -> Result<DirListing, DockerError> {
        check_path(path)?;
        self.with(id, |tree| {
            let dir = real(tree, path);
            match tree.get(&dir) {
                Some(Node::Dir) => {}
                Some(_) => return Err(bad_request(format!("{path} is not a directory"))),
                None => return Err(not_found(path)),
            }
            let prefix = join_path(&dir, "");
            let entries = tree
                .iter()
                .filter_map(|(p, node)| Some((p.strip_prefix(&prefix)?, p, node)))
                .filter(|(name, ..)| !name.is_empty() && !name.contains('/'))
                .map(|(name, p, node)| {
                    let (kind, size, mode, link) = match node {
                        Node::Dir => (FileKind::Dir, 4096, 0o755, None),
                        Node::File { content, mode } => {
                            (FileKind::File, content.len() as u64, *mode, None)
                        }
                        Node::Link(to) => (FileKind::Symlink, to.len() as u64, 0o777, Some(to)),
                    };
                    let link_kind = link.and_then(|_| match tree.get(&real(tree, p))? {
                        Node::Dir => Some(FileKind::Dir),
                        Node::File { .. } => Some(FileKind::File),
                        Node::Link(_) => None,
                    });
                    FileEntry {
                        name: name.to_owned(),
                        kind,
                        size,
                        mtime: CREATED,
                        mode,
                        owner: "root".into(),
                        group: "root".into(),
                        link_target: link.cloned(),
                        link_kind,
                    }
                })
                .collect();
            Ok(listing(path, entries, false, stopped))
        })
    }

    fn file(&self, id: &str, path: &str) -> Result<(String, Vec<u8>), DockerError> {
        check_path(path)?;
        self.with(id, |tree| {
            let at = real(tree, path);
            match tree.get(&at) {
                Some(Node::File { content, .. }) => Ok((at, content.clone())),
                Some(_) => Err(bad_request(format!("{path} is a directory"))),
                None => Err(not_found(path)),
            }
        })
    }

    pub fn read(&self, id: &str, path: &str) -> Result<FileContent, DockerError> {
        let (path, mut content) = self.file(id, path)?;
        let size = content.len() as u64;
        content.truncate(MAX_PREVIEW);
        Ok(preview(path, size, content))
    }

    pub async fn download(
        &self,
        id: &str,
        path: &str,
        directory: bool,
        out: &mut (dyn AsyncWrite + Unpin + Send),
    ) -> Result<(), DockerError> {
        let bytes = if directory {
            // The directory's own files are enough for a sample.
            let mut tar = Vec::new();
            for e in self.list(id, path, false)?.entries {
                if e.kind == FileKind::File {
                    let (_, content) = self.file(id, &join_path(path, &e.name))?;
                    tar.extend(file_header(&e.name, e.size, e.mode, (0, 0), e.mtime));
                    tar.extend(&content);
                    let end = tar.len().next_multiple_of(crate::tar::BLOCK);
                    tar.resize(end, 0);
                }
            }
            tar.extend(file_trailer(0));
            tar
        } else {
            self.file(id, path)?.1
        };
        let written = async {
            out.write_all(&bytes).await?;
            out.flush().await
        };
        written.await.map_err(|e| DockerError::Local(e.to_string()))
    }

    pub async fn upload(&self, id: &str, dir: &str, file: Upload<'_>) -> Result<(), DockerError> {
        if !is_valid_file_name(file.name) {
            return Err(bad_request(format!("invalid file name {:?}", file.name)));
        }
        self.list(id, dir, false)?;
        let path = join_path(dir, file.name);
        let old = match self.file(id, &path) {
            Ok(_) if !file.overwrite => return Err(DockerError::FileExists(path)),
            Ok((at, _)) => Some(at),
            Err(DockerError::Api { status: 404, .. }) => None,
            Err(e) => return Err(e),
        };
        let mut content = Vec::new();
        file.content
            .read_to_end(&mut content)
            .await
            .map_err(|e| DockerError::Local(e.to_string()))?;
        self.with(id, |tree| {
            let at = old.unwrap_or_else(|| real(tree, &path));
            let mode = match tree.get(&at) {
                Some(Node::File { mode, .. }) => *mode,
                _ => 0o644,
            };
            tree.insert(at, Node::File { content, mode });
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn lists_reads_and_keeps_uploads() {
        let files = MockFiles::default();
        let root = files.list("c", "/", false).unwrap();
        let names: Vec<_> = root.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["app", "bin", "etc", "run", "tmp", "usr", "var"]);
        assert_eq!(files.read("c", "/bin/env").unwrap().text, None);
        assert!(files.list("c", "/nope", false).is_err());

        let put = async |overwrite| {
            let mut content: &[u8] = b"new";
            let file = Upload {
                name: "hosts",
                size: 3,
                content: &mut content,
                overwrite,
            };
            files.upload("c", "/etc", file).await
        };
        assert!(matches!(put(false).await, Err(DockerError::FileExists(_))));
        put(true).await.unwrap();
        let read = files.read("c", "/etc/hosts").unwrap();
        assert_eq!(read.text.as_deref(), Some("new"));
        let mut out = Vec::new();
        files.download("c", "/etc", true, &mut out).await.unwrap();
        assert!(out.windows(3).any(|w| w == b"new"));
    }
}
