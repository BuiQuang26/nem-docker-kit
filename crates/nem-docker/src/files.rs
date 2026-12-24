//! Files inside a container.
//!
//! Reading and writing go through the archive API
//! (`/containers/{id}/archive`, what `docker cp` uses), which also works on
//! stopped containers. It cannot list one directory without sending
//! everything below it, so listing runs `stat` in the container, and only
//! falls back to an archive when that is not possible.

use std::ops::ControlFlow;
use std::time::Duration;

use http_body_util::{BodyExt, channel::Channel};
use hyper::body::{Bytes, Incoming};
use hyper::client::conn::http1;
use hyper::{Method, Response};
use hyper_util::rt::TokioIo;
use nem_core::{
    DirListing, FileContent, FileEntry, FileKind, is_clean_absolute_path, is_valid_file_name,
    join_path, sort_entries,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::Instant;

use crate::http::{build_request, percent_encode, read_response};
use crate::tar::{TarEntry, TarEvent, TarReader, file_header, file_trailer};
use crate::{Connector, DockerError, HttpDocker, check_container_ref};

/// Most entries one listing returns.
pub const MAX_ENTRIES: usize = 5000;

/// Most of a file the preview reads.
pub const MAX_PREVIEW: usize = 1024 * 1024;

/// Listing from an archive stops here: it holds the whole directory tree.
const MAX_ARCHIVE_SCAN: usize = 48 * 1024 * 1024;
const MAX_ARCHIVE_TIME: Duration = Duration::from_secs(20);

const MAX_LIST_OUTPUT: usize = 8 * 1024 * 1024;

/// A transfer fails when nothing moves for this long.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

const MAX_LINKS: usize = 16;

/// Lists `$1`. First line: a status. Then one `stat` record per entry; a
/// name cannot hold a `/`, so a line starting with one starts a record.
/// After a NUL, for each symlink: kind of its target, name, target.
const LIST: &str = r#"
[ -d "$1" ] || { if [ -e "$1" ]; then echo NOTDIR; else echo NOENT; fi; exit; }
cd -- "$1" 2>/dev/null && [ -r . ] || { echo NOTOOLS; exit; }
stat -c %f / >/dev/null 2>&1 || { echo NOTOOLS; exit; }
echo OK
set -- * .[!.]* ..?*
f='/%f/%s/%Y/%u/%U/%g/%G/%n'
if command -v xargs >/dev/null 2>&1
then printf '%s\0' "$@" | xargs -0 stat -c "$f" -- 2>/dev/null
else stat -c "$f" -- "$@" 2>/dev/null
fi
printf '\0'
n=0
for f in "$@"; do
  [ -L "$f" ] || continue
  if [ -d "$f" ]; then k=d; elif [ -f "$f" ]; then k=f; elif [ -e "$f" ]; then k=o; else k=x; fi
  t=
  [ "$n" -lt 2000 ] && t=$(readlink -- "$f" 2>/dev/null)
  n=$((n+1))
  printf '%s\0%s\0%s\0' "$k" "$f" "$t"
done
"#;

/// Prints at most `$2` bytes of the file `$1`, or all of it.
const CAT: &str = r#"
[ -d "$1" ] && { echo ISDIR; exit; }
[ -r "$1" ] || { echo NOENT; exit; }
echo OK
if [ "$2" = all ]; then exec cat -- "$1"; else exec head -c "$2" -- "$1"; fi
"#;

/// Size and time of the file `$1`, to see that an upload arrived.
const STAT: &str = r#"stat -c 'OK %s %Y' -- "$1" 2>/dev/null || { [ -e "$1" ] || echo NOENT; }"#;

impl<C: Connector> HttpDocker<C> {
    pub(crate) async fn files_list(&self, id: &str, path: &str) -> Result<DirListing, DockerError> {
        check_container_ref(id)?;
        check_path(path)?;
        match self.list_by_exec(id, path).await {
            Ok(Some(listing)) => return Ok(listing),
            // Not running, no shell, no `stat`.
            Ok(None) | Err(DockerError::Api { .. }) => {}
            Err(e) => return Err(e),
        }
        self.list_by_archive(id, path).await
    }

    async fn list_by_exec(&self, id: &str, path: &str) -> Result<Option<DirListing>, DockerError> {
        let mut exec = self.exec_script(id, LIST, &[path]).await?;
        let out = exec.collect(MAX_LIST_OUTPUT).await?;
        let Some((status, rest)) = split_once(&out, b'\n') else {
            return Ok(None);
        };
        match status {
            b"OK" => {}
            b"NOENT" => return Err(not_found(path)),
            b"NOTDIR" => return Err(bad_request(format!("{path} is not a directory"))),
            _ => return Ok(None),
        }
        let (records, links) = split_once(rest, 0).unwrap_or((rest, b""));
        let mut entries = stat_records(&String::from_utf8_lossy(records));
        add_links(&mut entries, links);
        Ok(Some(listing(
            path,
            entries,
            out.len() >= MAX_LIST_OUTPUT,
            false,
        )))
    }

    async fn list_by_archive(&self, id: &str, path: &str) -> Result<DirListing, DockerError> {
        // The slash follows a symlink to the directory.
        let mut body = self
            .archive(id, &format!("{}/", path.trim_end_matches('/')))
            .await?
            .into_body();
        let deadline = Instant::now() + MAX_ARCHIVE_TIME;
        let mut reader = TarReader::new();
        let mut entries: Vec<FileEntry> = Vec::new();
        let mut root: Option<(String, FileKind)> = None;
        let mut read = 0;
        let mut truncated = false;
        while let Some(data) = match tokio::time::timeout_at(deadline, next_data(&mut body)).await {
            Ok(data) => data?,
            Err(_) => {
                truncated = true;
                None
            }
        } {
            read += data.len();
            let _ = reader
                .feed(&data, &mut |event| {
                    let TarEvent::Entry(e) = event else {
                        return ControlFlow::Continue(());
                    };
                    let path = e.path.clone();
                    let name = clean_name(&path);
                    let Some((root, _)) = &root else {
                        root = Some((name.to_owned(), e.kind));
                        return ControlFlow::Continue(());
                    };
                    let child = if root.is_empty() {
                        Some(name)
                    } else {
                        name.strip_prefix(root.as_str())
                            .and_then(|n| n.strip_prefix('/'))
                    };
                    if let Some(name) = child.filter(|n| !n.is_empty() && !n.contains('/')) {
                        entries.push(entry_from_tar(name, e));
                    }
                    ControlFlow::Continue(())
                })
                .map_err(DockerError::Transport)?;
            if read > MAX_ARCHIVE_SCAN || entries.len() > MAX_ENTRIES {
                truncated = true;
                break;
            }
        }
        match root {
            Some((_, FileKind::Dir)) => Ok(listing(path, entries, truncated, true)),
            _ => Err(bad_request(format!("{path} is not a directory"))),
        }
    }

    pub(crate) async fn files_read(
        &self,
        id: &str,
        path: &str,
    ) -> Result<FileContent, DockerError> {
        check_container_ref(id)?;
        check_path(path)?;
        let missing = match self.open_file(id, path).await {
            Ok(mut file) => {
                let mut start = Vec::new();
                while start.len() < MAX_PREVIEW
                    && let Some(data) = file.next().await?
                {
                    start.extend_from_slice(&data);
                }
                start.truncate(MAX_PREVIEW);
                return Ok(preview(file.path, file.entry.size, start));
            }
            Err(e @ DockerError::Api { status: 404, .. }) => e,
            Err(e) => return Err(e),
        };
        // `/proc`, `/sys` and tmpfs are not in the archive.
        let limit = MAX_PREVIEW + 1;
        let mut cat = self.cat(id, path, &limit.to_string(), missing).await?;
        let mut start = cat.collect(limit).await?;
        cat.check()?;
        let size = start.len() as u64;
        start.truncate(MAX_PREVIEW);
        Ok(preview(path.to_owned(), size, start))
    }

    pub(crate) async fn files_download(
        &self,
        id: &str,
        path: &str,
        directory: bool,
        out: &mut (dyn AsyncWrite + Unpin + Send),
    ) -> Result<(), DockerError> {
        check_container_ref(id)?;
        check_path(path)?;
        if directory {
            let mut body = self
                .archive(id, &format!("{}/", path.trim_end_matches('/')))
                .await?
                .into_body();
            while let Some(data) = next_data(&mut body).await? {
                out.write_all(&data).await.map_err(local)?;
            }
            return out.flush().await.map_err(local);
        }
        let missing = match self.open_file(id, path).await {
            Ok(mut file) => {
                while let Some(data) = file.next().await? {
                    out.write_all(&data).await.map_err(local)?;
                }
                return out.flush().await.map_err(local);
            }
            Err(e @ DockerError::Api { status: 404, .. }) => e,
            Err(e) => return Err(e),
        };
        let mut cat = self.cat(id, path, "all", missing).await?;
        while let Some(data) = cat.next().await? {
            out.write_all(&data).await.map_err(local)?;
        }
        cat.check()?;
        out.flush().await.map_err(local)
    }

    pub(crate) async fn files_upload(
        &self,
        id: &str,
        dir: &str,
        file: Upload<'_>,
    ) -> Result<(), DockerError> {
        check_container_ref(id)?;
        check_path(dir)?;
        if !is_valid_file_name(file.name) {
            return Err(bad_request(format!("invalid file name {:?}", file.name)));
        }
        // An existing file keeps its mode and owner, and a symlink stays:
        // the file it leads to is replaced.
        let target = join_path(dir, file.name);
        let (target, mode, owner) = match self.open_file(id, &target).await {
            Ok(_) if !file.overwrite => return Err(DockerError::FileExists(target)),
            Ok(old) => (old.path, old.entry.mode, (old.entry.uid, old.entry.gid)),
            Err(DockerError::Api { status: 404, .. }) => (target, 0o644, (0, 0)),
            Err(e) => return Err(e),
        };
        let (dir, name) = target.rsplit_once('/').unwrap_or(("", &target));
        let dir = if dir.is_empty() { "/" } else { dir };
        let mtime = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let header = file_header(name, file.size, mode, owner, mtime);
        self.put_archive(id, dir, header, file.size, file.content)
            .await?;

        // A tmpfs of a running container is not reachable this way: the
        // daemon writes below it and reports success.
        let seen = async {
            let mut exec = self.exec_script(id, STAT, &[&target]).await?;
            exec.collect(4096).await
        };
        // Not running or no `stat`: nothing to compare.
        let seen = seen.await.unwrap_or_default();
        let seen = String::from_utf8_lossy(&seen);
        let seen = seen.trim();
        if seen == "NOENT"
            || (seen.starts_with("OK ") && seen != format!("OK {} {mtime}", file.size))
        {
            return Err(DockerError::NotVisible(target));
        }
        Ok(())
    }

    async fn put_archive(
        &self,
        id: &str,
        dir: &str,
        header: Vec<u8>,
        size: u64,
        content: &mut (dyn AsyncRead + Unpin + Send),
    ) -> Result<(), DockerError> {
        let path = self
            .versioned(&format!(
                "/containers/{id}/archive?noOverwriteDirNonDir=true&path={}",
                percent_encode(dir)
            ))
            .await?;
        let (mut tx, body) = Channel::<Bytes, std::io::Error>::new(4);
        let feed = async move {
            let mut left = size;
            if tx.send_data(header.into()).await.is_err() {
                return Ok(());
            }
            let mut buf = vec![0u8; 64 * 1024];
            while left > 0 {
                let want = usize::try_from(left).unwrap_or(usize::MAX).min(buf.len());
                let n = match content.read(&mut buf[..want]).await {
                    Ok(0) => Err(std::io::Error::other(
                        "the file became shorter while it was being sent",
                    )),
                    other => other,
                };
                match n {
                    Ok(n) => {
                        left -= n as u64;
                        let data = Bytes::copy_from_slice(&buf[..n]);
                        match tokio::time::timeout(IDLE_TIMEOUT, tx.send_data(data)).await {
                            Ok(Ok(())) => {}
                            // The daemon stopped reading: its answer says why.
                            Ok(Err(_)) => return Ok(()),
                            Err(_) => return Err(DockerError::Transport("upload stalled".into())),
                        }
                    }
                    Err(e) => {
                        tx.abort(std::io::Error::other(e.to_string()));
                        return Err(local(e));
                    }
                }
            }
            let _ = tx.send_data(file_trailer(size).into()).await;
            Ok(())
        };
        let send = async {
            let failed = |e: hyper::Error| DockerError::Transport(format!("{path}: {e}"));
            let stream = self.connector().connect().await?;
            let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
                .await
                .map_err(failed)?;
            tokio::spawn(async move {
                if let Err(e) = connection.await {
                    tracing::debug!("upload connection ended: {e}");
                }
            });
            let mut req = build_request(&Method::PUT, &path, Bytes::new())?.map(|_| body);
            req.headers_mut().insert(
                hyper::header::CONTENT_TYPE,
                hyper::header::HeaderValue::from_static("application/x-tar"),
            );
            read_response(&path, sender.send_request(req).await.map_err(failed)?).await
        };
        tokio::pin!(feed, send);
        // The answer may come before all is sent (refused), or after.
        let mut fed = false;
        loop {
            tokio::select! {
                done = &mut feed, if !fed => {
                    fed = true;
                    done?;
                }
                answer = &mut send => return answer.map(drop),
                () = tokio::time::sleep(2 * IDLE_TIMEOUT), if fed => {
                    return Err(DockerError::Transport(format!("{path}: timed out")));
                }
            }
        }
    }

    /// `GET /containers/{id}/archive`, before its body.
    async fn archive(&self, id: &str, path: &str) -> Result<Response<Incoming>, DockerError> {
        let path = self
            .versioned(&format!(
                "/containers/{id}/archive?path={}",
                percent_encode(path)
            ))
            .await?;
        self.stream(Method::GET, &path, Bytes::new()).await
    }

    /// Opens the file at `path`, following symlinks as the container would.
    async fn open_file(&self, id: &str, path: &str) -> Result<OpenFile, DockerError> {
        let mut path = path.to_owned();
        for _ in 0..MAX_LINKS {
            let resp = self.archive(id, &path).await?;
            let resolved = resp
                .headers()
                .get("X-Docker-Container-Path-Stat")
                .and_then(|h| link_target(h.as_bytes()));
            let mut body = resp.into_body();
            let mut reader = TarReader::new();
            let mut entry = None;
            let mut start = Vec::new();
            while entry.is_none()
                && let Some(data) = next_data(&mut body).await?
            {
                feed_one(&mut reader, &data, &mut entry, &mut start)?;
            }
            let entry =
                entry.ok_or_else(|| DockerError::Transport(format!("{path}: empty archive")))?;
            match entry.kind {
                FileKind::File => {
                    return Ok(OpenFile {
                        left: entry.size - (start.len() as u64).min(entry.size),
                        path,
                        entry,
                        body,
                        reader,
                        start: Some(start),
                    });
                }
                FileKind::Symlink => {
                    let link = entry.link.unwrap_or_default();
                    path = resolved.unwrap_or_else(|| resolve_link(&path, &link));
                    check_path(&path)?;
                }
                FileKind::Dir => return Err(bad_request(format!("{path} is a directory"))),
                FileKind::Other => return Err(bad_request(format!("{path} is not a file"))),
            }
        }
        Err(bad_request(format!("{path}: too many symbolic links")))
    }

    /// Runs [`CAT`]; `missing` is the error when the container cannot.
    async fn cat(
        &self,
        id: &str,
        path: &str,
        limit: &str,
        missing: DockerError,
    ) -> Result<ExecOutput, DockerError> {
        let mut exec = match self.exec_script(id, CAT, &[path, limit]).await {
            Err(DockerError::Api { .. }) => return Err(missing),
            other => other?,
        };
        let mut head = Vec::new();
        while let Some(data) = exec.next().await? {
            head.extend_from_slice(&data);
            match split_once(&head, b'\n') {
                Some((b"OK", rest)) => {
                    exec.out = rest.to_vec();
                    return Ok(exec);
                }
                Some(_) => break,
                None => {}
            }
        }
        Err(missing)
    }

    /// Runs `sh -c <script>` in the container as root, as the archive API
    /// does.
    async fn exec_script(
        &self,
        id: &str,
        script: &str,
        args: &[&str],
    ) -> Result<ExecOutput, DockerError> {
        let mut cmd = vec!["sh", "-c", script, "sh"];
        cmd.extend(args);
        let body = serde_json::json!({
            "AttachStdout": true,
            "AttachStderr": true,
            "User": "0",
            "Cmd": cmd,
        });
        let exec = self.create_exec(id, &body).await?;
        let path = self.versioned(&format!("/exec/{exec}/start")).await?;
        let start = Bytes::from_static(br#"{"Detach":false,"Tty":false}"#);
        let resp = self.stream(Method::POST, &path, start).await?;
        Ok(ExecOutput {
            body: resp.into_body(),
            frames: Frames::default(),
            out: Vec::new(),
            errors: Vec::new(),
        })
    }

    /// A request on a connection of its own whose answer is read as it comes.
    async fn stream(
        &self,
        method: Method,
        path: &str,
        body: Bytes,
    ) -> Result<Response<Incoming>, DockerError> {
        let run = async {
            let mut sender = self.open().await?;
            let resp = sender
                .send_request(build_request(&method, path, body)?)
                .await
                .map_err(|e| DockerError::Transport(format!("{path}: {e}")))?;
            if resp.status().is_success() {
                Ok(resp)
            } else {
                Err(match read_response(path, resp).await {
                    Err(e) => e,
                    Ok(_) => DockerError::Transport(format!("{path}: unexpected answer")),
                })
            }
        };
        tokio::time::timeout(self.timeout, run)
            .await
            .map_err(|_| DockerError::Transport(format!("{path}: timed out")))?
    }
}

/// A file to put in a container.
pub struct Upload<'a> {
    pub name: &'a str,
    /// Exactly what `content` gives.
    pub size: u64,
    pub content: &'a mut (dyn AsyncRead + Unpin + Send),
    /// Without it, an existing file is refused with
    /// [`DockerError::FileExists`].
    pub overwrite: bool,
}

/// A regular file being read out of an archive.
struct OpenFile {
    path: String,
    entry: TarEntry,
    body: Incoming,
    reader: TarReader,
    /// Content that came with the header.
    start: Option<Vec<u8>>,
    left: u64,
}

impl OpenFile {
    /// The next piece of content; an error if the archive ends too early.
    async fn next(&mut self) -> Result<Option<Vec<u8>>, DockerError> {
        if let Some(start) = self.start.take().filter(|s| !s.is_empty()) {
            return Ok(Some(start));
        }
        while self.left > 0 {
            let data = next_data(&mut self.body).await?.ok_or_else(|| {
                DockerError::Transport(format!("{}: ended before its size", self.path))
            })?;
            let mut out = Vec::new();
            feed_one(&mut self.reader, &data, &mut None, &mut out)?;
            if !out.is_empty() {
                self.left = self.left.saturating_sub(out.len() as u64);
                return Ok(Some(out));
            }
        }
        Ok(None)
    }
}

/// What a script in the container prints.
struct ExecOutput {
    body: Incoming,
    frames: Frames,
    /// Read but not handed out yet.
    out: Vec<u8>,
    errors: Vec<u8>,
}

impl ExecOutput {
    /// The next piece of stdout.
    async fn next(&mut self) -> Result<Option<Vec<u8>>, DockerError> {
        while self.out.is_empty() {
            let Some(data) = next_data(&mut self.body).await? else {
                return Ok(None);
            };
            self.frames.feed(&data, &mut |stream, data| {
                if stream != 2 {
                    self.out.extend_from_slice(data);
                } else if self.errors.len() < 4096 {
                    self.errors.extend_from_slice(data);
                }
            });
        }
        Ok(Some(std::mem::take(&mut self.out)))
    }

    /// At most `limit` bytes of stdout.
    async fn collect(&mut self, limit: usize) -> Result<Vec<u8>, DockerError> {
        let mut all = Vec::new();
        while all.len() < limit
            && let Some(data) = self.next().await?
        {
            all.extend_from_slice(&data);
        }
        all.truncate(limit);
        Ok(all)
    }

    /// Fails with what the script wrote to stderr, if anything.
    fn check(&self) -> Result<(), DockerError> {
        let errors = String::from_utf8_lossy(&self.errors);
        match errors.trim() {
            "" => Ok(()),
            text => Err(DockerError::Transport(text.to_owned())),
        }
    }
}

fn feed_one(
    reader: &mut TarReader,
    data: &[u8],
    entry: &mut Option<TarEntry>,
    content: &mut Vec<u8>,
) -> Result<(), DockerError> {
    reader
        .feed(data, &mut |event| {
            match event {
                // A single file: there is no second entry.
                TarEvent::Entry(e) => {
                    let single = e.kind == FileKind::File;
                    *entry = Some(e);
                    if !single {
                        return ControlFlow::Break(());
                    }
                }
                TarEvent::Data(d) => content.extend_from_slice(d),
            }
            ControlFlow::Continue(())
        })
        .map(drop)
        .map_err(DockerError::Transport)
}

/// Splits the daemon's stdout/stderr frames, in whatever pieces they come.
#[derive(Default)]
struct Frames {
    head: Vec<u8>,
    left: usize,
}

impl Frames {
    fn feed(&mut self, mut data: &[u8], on: &mut dyn FnMut(u8, &[u8])) {
        while !data.is_empty() {
            if self.left == 0 {
                let take = data.len().min(8 - self.head.len() % 8);
                if self.head.len() == 8 {
                    self.head.clear();
                }
                self.head.extend_from_slice(&data[..take]);
                data = &data[take..];
                if self.head.len() == 8 {
                    let size = [self.head[4], self.head[5], self.head[6], self.head[7]];
                    self.left = u32::from_be_bytes(size) as usize;
                }
                continue;
            }
            let take = data.len().min(self.left);
            self.left -= take;
            on(self.head[0], &data[..take]);
            data = &data[take..];
        }
    }
}

async fn next_data(body: &mut Incoming) -> Result<Option<Bytes>, DockerError> {
    loop {
        let frame = tokio::time::timeout(IDLE_TIMEOUT, body.frame())
            .await
            .map_err(|_| DockerError::Transport("the server stopped sending data".into()))?;
        match frame {
            None => return Ok(None),
            Some(Err(e)) => return Err(DockerError::Transport(e.to_string())),
            Some(Ok(frame)) => {
                if let Ok(data) = frame.into_data() {
                    return Ok(Some(data));
                }
            }
        }
    }
}

/// Refuses paths that are not plain and absolute.
pub(crate) fn check_path(path: &str) -> Result<(), DockerError> {
    if is_clean_absolute_path(path) {
        Ok(())
    } else {
        Err(bad_request(format!("invalid path {path:?}")))
    }
}

pub(crate) fn bad_request(message: String) -> DockerError {
    DockerError::Api {
        status: 400,
        message,
    }
}

pub(crate) fn not_found(path: &str) -> DockerError {
    DockerError::Api {
        status: 404,
        message: format!("no such file or directory: {path}"),
    }
}

fn local(e: std::io::Error) -> DockerError {
    DockerError::Local(e.to_string())
}

pub(crate) fn listing(
    path: &str,
    mut entries: Vec<FileEntry>,
    truncated: bool,
    via_archive: bool,
) -> DirListing {
    sort_entries(&mut entries);
    let truncated = truncated || entries.len() > MAX_ENTRIES;
    entries.truncate(MAX_ENTRIES);
    DirListing {
        path: path.to_owned(),
        entries,
        truncated,
        via_archive,
    }
}

pub(crate) fn preview(path: String, size: u64, start: Vec<u8>) -> FileContent {
    let truncated = size > start.len() as u64;
    // Old encodings still show, with replacement characters.
    let text = (!start.contains(&0)).then(|| {
        let whole = match std::str::from_utf8(&start) {
            // The cut went through a character.
            Err(e) if truncated && e.error_len().is_none() => &start[..e.valid_up_to()],
            _ => &start,
        };
        String::from_utf8_lossy(whole).into_owned()
    });
    FileContent {
        path,
        size,
        text,
        truncated,
    }
}

fn split_once(data: &[u8], at: u8) -> Option<(&[u8], &[u8])> {
    let i = data.iter().position(|b| *b == at)?;
    Some((&data[..i], &data[i + 1..]))
}

fn clean_name(path: &str) -> &str {
    path.trim_start_matches("./")
        .trim_start_matches('/')
        .trim_end_matches('/')
}

fn entry_from_tar(name: &str, e: TarEntry) -> FileEntry {
    FileEntry {
        name: name.to_owned(),
        kind: e.kind,
        size: e.size,
        mtime: e.mtime,
        mode: e.mode,
        owner: e.uid.to_string(),
        group: e.gid.to_string(),
        link_target: e.link,
        link_kind: None,
    }
}

fn stat_records(text: &str) -> Vec<FileEntry> {
    let mut lines: Vec<String> = Vec::new();
    for line in text.strip_suffix('\n').unwrap_or(text).split('\n') {
        match lines.last_mut() {
            Some(last) if !line.starts_with('/') => {
                last.push('\n');
                last.push_str(line);
            }
            _ => lines.push(line.to_owned()),
        }
    }
    lines.iter().filter_map(|l| stat_record(l)).collect()
}

/// `/<hex mode>/<size>/<mtime>/<uid>/<user>/<gid>/<group>/<name>`
fn stat_record(line: &str) -> Option<FileEntry> {
    let mut parts = line.strip_prefix('/')?.splitn(8, '/');
    let mut next = || parts.next();
    let mode = u32::from_str_radix(next()?, 16).ok()?;
    let size = next()?.parse().ok()?;
    let mtime = next()?.parse().ok()?;
    let mut who = || {
        let id = next()?;
        let name = next()?;
        Some(
            if name.is_empty() || name == "UNKNOWN" {
                id
            } else {
                name
            }
            .to_owned(),
        )
    };
    let owner = who()?;
    let group = who()?;
    Some(FileEntry {
        name: parts.next()?.to_owned(),
        kind: FileKind::from_mode(mode),
        size,
        mtime,
        mode: mode & 0o7777,
        owner,
        group,
        link_target: None,
        link_kind: None,
    })
}

fn add_links(entries: &mut [FileEntry], links: &[u8]) {
    let parts: Vec<_> = links
        .split(|b| *b == 0)
        .map(String::from_utf8_lossy)
        .collect();
    let mut found: std::collections::HashMap<&str, (&str, &str)> = parts
        .as_chunks::<3>()
        .0
        .iter()
        .map(|[kind, name, target]| (name.as_ref(), (kind.as_ref(), target.as_ref())))
        .collect();
    for e in entries.iter_mut().filter(|e| e.kind == FileKind::Symlink) {
        if let Some((kind, target)) = found.remove(e.name.as_str()) {
            e.link_target = (!target.is_empty()).then(|| target.to_owned());
            e.link_kind = match kind {
                "d" => Some(FileKind::Dir),
                "f" => Some(FileKind::File),
                "o" => Some(FileKind::Other),
                _ => None,
            };
        }
    }
}

/// `linkTarget` of the path stat header: base64 of a JSON object. The
/// daemon follows every link on the way, inside the container.
fn link_target(header: &[u8]) -> Option<String> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Stat {
        link_target: String,
    }
    let stat: Stat = serde_json::from_slice(&base64(header)?).ok()?;
    is_clean_absolute_path(&stat.link_target).then_some(stat.link_target)
}

fn base64(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut bits, mut have) = (0u32, 0);
    for b in text.iter().filter(|b| **b != b'=') {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        bits = (bits << 6) | u32::from(v);
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
            bits &= (1 << have) - 1;
        }
    }
    Some(out)
}

/// Where the symlink at `path` leads, without looking at the parts between.
pub(crate) fn resolve_link(path: &str, link: &str) -> String {
    let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    let full = if link.starts_with('/') {
        link.to_owned()
    } else {
        format!("{dir}/{link}")
    };
    let mut parts = Vec::new();
    for part in full.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    format!("/{}", parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_stat_records() {
        let text = "/81a4/7/1797334965/0/root/0/root/alpine-release\n\
                    /41ed/4096/1797335066/1000/UNKNOWN/50/staff/two\nlines\n\
                    /a1ff/9/1/0/root/0/root/run\n";
        let mut all = stat_records(text);
        assert_eq!(all.len(), 3);
        assert_eq!((all[0].kind, all[0].mode), (FileKind::File, 0o644));
        assert_eq!(all[1].name, "two\nlines");
        assert_eq!((&*all[1].owner, &*all[1].group), ("1000", "staff"));
        add_links(&mut all, b"d\0run\0../run\0");
        assert_eq!(all[2].link_target.as_deref(), Some("../run"));
        assert_eq!(all[2].link_kind, Some(FileKind::Dir));
        assert!(stat_records("").is_empty());
    }

    #[test]
    fn splits_frames_in_any_pieces() {
        let mut raw = vec![1, 0, 0, 0, 0, 0, 0, 5];
        raw.extend(b"hello");
        raw.extend([2, 0, 0, 0, 0, 0, 0, 3]);
        raw.extend(b"bad");
        raw.extend([1, 0, 0, 0, 0, 0, 0, 1]);
        raw.extend(b"!");
        for step in 1..raw.len() + 1 {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let mut frames = Frames::default();
            for piece in raw.chunks(step) {
                frames.feed(piece, &mut |stream, d| {
                    if stream == 2 { &mut err } else { &mut out }.extend_from_slice(d);
                });
            }
            assert_eq!(
                (&out[..], &err[..]),
                (&b"hello!"[..], &b"bad"[..]),
                "{step}"
            );
        }
    }

    #[test]
    fn follows_links() {
        for (path, link, to) in [
            ("/var/run", "../run", "/run"),
            ("/bin/ls", "/bin/busybox", "/bin/busybox"),
            ("/a", "../../b/./c", "/b/c"),
        ] {
            assert_eq!(resolve_link(path, link), to);
        }
        // {"name":"run","linkTarget":"/run"}
        let header = b"eyJuYW1lIjoicnVuIiwibGlua1RhcmdldCI6Ii9ydW4ifQ==";
        assert_eq!(link_target(header).as_deref(), Some("/run"));
        assert_eq!(link_target(b"!"), None);
    }

    #[test]
    fn previews_text_only() {
        assert_eq!(preview("/a".into(), 3, b"a\0b".to_vec()).text, None);
        // Cut in the middle of "á".
        let cut = preview("/a".into(), 9, b"xin ch\xc3".to_vec());
        assert_eq!((cut.text.as_deref(), cut.truncated), (Some("xin ch"), true));
        let empty = preview("/a".into(), 0, Vec::new());
        assert_eq!((empty.text.as_deref(), empty.truncated), (Some(""), false));
    }
}
