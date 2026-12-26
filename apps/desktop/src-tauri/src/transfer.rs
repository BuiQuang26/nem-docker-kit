//! Copies files between this computer and a container.
//!
//! The local side is always picked in a native dialog opened from here, so
//! the web view can neither read nor write a path of its choice: it only
//! gets the names, and an id for each file picked to upload.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use nem_core::{ServerId, file_name};
use nem_docker::Upload;
use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{State, WebviewWindow};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::sync::oneshot;

use crate::error::CommandError;
use crate::state::{AppState, Backend};

/// Time between two progress messages.
const PROGRESS_EVERY: Duration = Duration::from_millis(150);

/// A file picked to upload. Its path stays on this side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PickedFile {
    pub id: String,
    pub name: String,
    pub size: u64,
}

/// Files picked and copies under way.
#[derive(Default)]
pub struct Transfers {
    next: AtomicU64,
    picked: Mutex<HashMap<String, PathBuf>>,
    running: Mutex<HashMap<String, oneshot::Sender<()>>>,
}

impl Transfers {
    fn pick(&self, path: PathBuf) -> Result<PickedFile, CommandError> {
        let meta = std::fs::metadata(&path).map_err(local)?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|_| meta.is_file())
            .ok_or_else(|| CommandError::new("localFile", "not a file"))?;
        let id = format!("pick-{}", self.next.fetch_add(1, Ordering::Relaxed));
        self.picked.lock().unwrap().insert(id.clone(), path);
        Ok(PickedFile {
            id,
            name,
            size: meta.len(),
        })
    }

    /// Runs `work` until it ends or [`Transfers::cancel`] is called.
    async fn run(
        &self,
        id: &str,
        work: impl Future<Output = Result<(), CommandError>>,
    ) -> Result<(), CommandError> {
        let (tx, rx) = oneshot::channel();
        self.running.lock().unwrap().insert(id.to_owned(), tx);
        let done = tokio::select! {
            done = work => done,
            Ok(()) = rx => Err(CommandError::new("cancelled", "cancelled")),
        };
        self.running.lock().unwrap().remove(id);
        done
    }

    fn cancel(&self, id: &str) {
        if let Some(tx) = self.running.lock().unwrap().remove(id) {
            let _ = tx.send(());
        }
    }
}

fn local(e: std::io::Error) -> CommandError {
    CommandError::new("localFile", e.to_string())
}

/// Counts what goes through a reader or writer.
struct Counted<T, F: FnMut(u64)> {
    inner: T,
    done: u64,
    told: Instant,
    tell: F,
}

impl<T, F: FnMut(u64)> Counted<T, F> {
    fn new(inner: T, tell: F) -> Self {
        Self {
            inner,
            done: 0,
            told: Instant::now(),
            tell,
        }
    }

    fn add(&mut self, n: usize) {
        self.done += n as u64;
        if self.told.elapsed() >= PROGRESS_EVERY {
            self.told = Instant::now();
            (self.tell)(self.done);
        }
    }
}

impl<T: AsyncRead + Unpin, F: FnMut(u64) + Unpin> AsyncRead for Counted<T, F> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let polled = Pin::new(&mut self.inner).poll_read(cx, buf);
        let n = buf.filled().len() - before;
        self.add(n);
        polled
    }
}

impl<T: AsyncWrite + Unpin, F: FnMut(u64) + Unpin> AsyncWrite for Counted<T, F> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let polled = Pin::new(&mut self.inner).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = &polled {
            self.add(*n);
        }
        polled
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// Name offered in the save dialog: valid on Windows too.
fn local_name(path: &str, directory: bool) -> String {
    let name: String = file_name(path)
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = if name.is_empty() { "root" } else { &name };
    if directory {
        format!("{name}.tar")
    } else {
        name.to_owned()
    }
}

/// Downloads next to `dest` and moves it in place once complete, so a
/// failed or cancelled copy leaves an older file alone.
async fn download_to(
    transfers: &Transfers,
    transfer_id: &str,
    backend: &Backend,
    (container, path, directory): (&str, &str, bool),
    dest: &Path,
    tell: impl FnMut(u64) + Unpin + Send,
) -> Result<(), CommandError> {
    let mut part = dest.as_os_str().to_owned();
    part.push(format!(
        ".{}.part",
        transfers.next.fetch_add(1, Ordering::Relaxed)
    ));
    let part = PathBuf::from(part);
    let file = tokio::fs::File::create_new(&part).await.map_err(local)?;
    let done = transfers
        .run(transfer_id, async {
            let mut out = Counted::new(file, tell);
            backend
                .download_file(container, path, directory, &mut out)
                .await?;
            out.inner.sync_all().await.map_err(local)
        })
        .await;
    let done = match done {
        Ok(()) => tokio::fs::rename(&part, dest).await.map_err(local),
        Err(e) => Err(e),
    };
    if done.is_err() {
        let _ = tokio::fs::remove_file(&part).await;
    }
    done
}

async fn upload_from(
    transfers: &Transfers,
    transfer_id: &str,
    backend: &Backend,
    (container, dir, overwrite): (&str, &str, bool),
    pick_id: &str,
    tell: impl FnMut(u64) + Unpin + Send,
) -> Result<(), CommandError> {
    let path = transfers.picked.lock().unwrap().get(pick_id).cloned();
    let path = path.ok_or_else(|| CommandError::new("localFile", "pick the file again"))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let done = transfers
        .run(transfer_id, async {
            let file = tokio::fs::File::open(&path).await.map_err(local)?;
            let size = file.metadata().await.map_err(local)?.len();
            let mut content = Counted::new(file, tell);
            let file = Upload {
                name: &name,
                size,
                content: &mut content,
                overwrite,
            };
            Ok(backend.upload_file(container, dir, file).await?)
        })
        .await;
    // "Already exists" is asked about, then tried again.
    if !matches!(&done, Err(e) if e.code == "fileExists") {
        transfers.picked.lock().unwrap().remove(pick_id);
    }
    done
}

/// Asks where to save, then downloads a file, or a directory as a tar
/// archive. `None` when the dialog was closed. `on_progress` gets the bytes
/// written so far, first 0 once the place is chosen.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn download_container_file(
    window: WebviewWindow,
    state: State<'_, AppState>,
    server_id: ServerId,
    container_id: String,
    path: String,
    directory: bool,
    transfer_id: String,
    on_progress: Channel<u64>,
) -> Result<Option<String>, CommandError> {
    state.profile(&server_id)?;
    let backend = state.backend(&server_id).await?;
    let name = local_name(&path, directory);
    let dest = dialog(&window, move |d| d.set_file_name(name).save_file()).await?;
    let Some(dest) = dest.map(|f| f.path().to_owned()) else {
        return Ok(None);
    };
    let _ = on_progress.send(0);
    tracing::info!(server = %server_id, container = %container_id, path, "download file");
    download_to(
        &state.transfers,
        &transfer_id,
        &backend,
        (&container_id, &path, directory),
        &dest,
        move |n| {
            let _ = on_progress.send(n);
        },
    )
    .await?;
    Ok(Some(dest.display().to_string()))
}

/// Asks for files to upload; empty when the dialog was closed.
#[tauri::command]
pub async fn pick_upload_files(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> Result<Vec<PickedFile>, CommandError> {
    dialog(&window, |d| d.pick_files())
        .await?
        .unwrap_or_default()
        .into_iter()
        .map(|f| state.transfers.pick(f.path().to_owned()))
        .collect()
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn upload_container_file(
    state: State<'_, AppState>,
    server_id: ServerId,
    container_id: String,
    dir: String,
    pick_id: String,
    overwrite: bool,
    transfer_id: String,
    on_progress: Channel<u64>,
) -> Result<(), CommandError> {
    state.profile(&server_id)?;
    let backend = state.backend(&server_id).await?;
    tracing::info!(server = %server_id, container = %container_id, dir, overwrite, "upload file");
    upload_from(
        &state.transfers,
        &transfer_id,
        &backend,
        (&container_id, &dir, overwrite),
        &pick_id,
        move |n| {
            let _ = on_progress.send(n);
        },
    )
    .await
}

#[tauri::command]
pub fn cancel_transfer(state: State<'_, AppState>, transfer_id: String) {
    state.transfers.cancel(&transfer_id);
}

/// Opens a native file dialog on `window` and waits for its answer. It has
/// to be made on the main thread, which must not wait for it.
async fn dialog<T, F>(
    window: &WebviewWindow,
    open: impl FnOnce(rfd::AsyncFileDialog) -> F + Send + 'static,
) -> Result<Option<T>, CommandError>
where
    T: Send + 'static,
    F: Future<Output = Option<T>> + Send + 'static,
{
    let (tx, rx) = oneshot::channel();
    let parent = window.clone();
    window
        .run_on_main_thread(move || {
            let answer = open(rfd::AsyncFileDialog::new().set_parent(&parent));
            tauri::async_runtime::spawn(async move {
                let _ = tx.send(answer.await);
            });
        })
        .map_err(|e| CommandError::new("localFile", e.to_string()))?;
    Ok(rx.await.ok().flatten())
}

#[cfg(test)]
mod tests {
    use nem_core::{ContainerRun, FileKind};

    use super::*;
    use crate::state::{DEV_SERVER_ID, Options};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("nem-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<_> = std::fs::read_dir(&self.0)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn names_for_the_save_dialog() {
        assert_eq!(local_name("/etc/a:b?.txt", false), "a_b_.txt");
        assert_eq!(local_name("/etc", true), "etc.tar");
        assert_eq!(local_name("/", true), "root.tar");
    }

    #[tokio::test]
    async fn copies_both_ways_on_a_demo_server() {
        let state = AppState::for_tests(Options {
            demo: true,
            dev_test_server: false,
        });
        let backend = state.backend(&ServerId::new("prod-db-01")).await.unwrap();
        let tmp = TempDir::new("copies");
        let t = &state.transfers;
        let c = "prod-db-app-1";

        let local = tmp.0.join("hosts");
        std::fs::write(&local, "mine").unwrap();
        let pick = t.pick(local.clone()).unwrap();
        assert_eq!((pick.name.as_str(), pick.size), ("hosts", 4));
        let put =
            |overwrite| upload_from(t, "u", &backend, (c, "/etc", overwrite), &pick.id, |_| {});
        assert_eq!(put(false).await.unwrap_err().code, "fileExists");
        put(true).await.unwrap();
        assert_eq!(put(true).await.unwrap_err().code, "localFile", "used up");

        let get = |path| download_to(t, "d", &backend, (c, path, false), &local, |_| {});
        std::fs::write(&local, "older").unwrap();
        assert_eq!(get("/etc/nope").await.unwrap_err().code, "dockerNotFound");
        assert_eq!(std::fs::read_to_string(&local).unwrap(), "older");
        get("/etc/hosts").await.unwrap();
        assert_eq!(std::fs::read_to_string(&local).unwrap(), "mine");
        assert_eq!(tmp.names(), ["hosts"], "no partial file stays");
    }

    #[tokio::test]
    async fn cancel_stops_the_work() {
        let t = Transfers::default();
        let work = t.run("a", std::future::pending());
        let stop = async {
            tokio::task::yield_now().await;
            t.cancel("other");
            t.cancel("a");
        };
        assert_eq!(tokio::join!(work, stop).0.unwrap_err().code, "cancelled");
        assert!(t.running.lock().unwrap().is_empty());
    }

    /// Every file call over HTTP-over-SSH against the test host, in a
    /// container of its own that is removed at the end.
    #[tokio::test]
    #[ignore = "needs the local test host (dev/test-server/up.sh)"]
    async fn file_calls_against_local_test_server() {
        const NAME: &str = "nem-files-test";
        let state = AppState::for_tests(Options {
            demo: false,
            dev_test_server: true,
        });
        let id = ServerId::new(DEV_SERVER_ID);
        state.connect(&id).await.expect("connect");
        let b = state.backend(&id).await.unwrap();
        let _ = b.remove_container(NAME, true, true).await;
        let setup = r#"mkdir -p "/d/sub dir/deep" /empty; cd /d; echo hi > -dash; printf 'a\0b' > bin
            printf 'old' > owned; chown 1000:50 owned; chmod 600 owned; ln -s owned link
            ln -s /nowhere broken; ln -s 'sub dir' dirlink; ln -s bin 'sub dir/up'; echo x > 'sub dir/tên có dấu.txt'
            touch "$(printf 'two\nlines')"
            dd if=/dev/zero of=big bs=1M count=30 2>/dev/null; exec sleep 600"#;
        b.run_container(
            &ContainerRun {
                image: "alpine:3".into(),
                name: Some(NAME.into()),
                command: vec!["sh".into(), "-c".into(), setup.into()],
                user: None,
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_secs(2)).await;

        let tmp = TempDir::new("files");
        let t = &state.transfers;
        let upload = async |name: &str, dir: &str, content: &[u8], overwrite| {
            let path = tmp.0.join(name);
            std::fs::write(&path, content).unwrap();
            let pick = t.pick(path).unwrap();
            upload_from(t, "u", &b, (NAME, dir, overwrite), &pick.id, |_| {}).await
        };

        for running in [true, false] {
            if !running {
                b.container_action(NAME, nem_core::ContainerAction::Kill)
                    .await
                    .unwrap();
            }
            let d = b.list_files(NAME, "/d").await.unwrap();
            assert_eq!((d.via_archive, d.truncated), (!running, false));
            let names: Vec<_> = d.entries.iter().map(|e| e.name.as_str()).collect();
            assert_eq!(names.len(), 9, "{names:?}");
            let find = |n: &str| d.entries.iter().find(|e| e.name == n).unwrap();
            assert_eq!(find("sub dir").kind, FileKind::Dir);
            assert_eq!(find("big").size, 30 << 20);
            assert_eq!((find("owned").mode, &*find("owned").owner), (0o600, "1000"));
            assert_eq!(find("link").link_target.as_deref(), Some("owned"));
            if running {
                assert_eq!(find("dirlink").link_kind, Some(FileKind::Dir));
                assert_eq!(find("link").link_kind, Some(FileKind::File));
                assert_eq!(find("broken").link_kind, None);
                assert_eq!(&*find("big").owner, "root");
            }
            assert!(
                b.list_files(NAME, "/empty")
                    .await
                    .unwrap()
                    .entries
                    .is_empty()
            );
            let via = b.list_files(NAME, "/d/dirlink").await.unwrap();
            assert_eq!(via.entries.len(), if running { 3 } else { 4 }, "{via:?}");
            let root = b.list_files(NAME, "/").await.unwrap();
            assert!(root.entries.iter().any(|e| e.name == "etc"));

            let code = |e: nem_docker::DockerError| CommandError::from(e).code;
            assert_eq!(
                code(b.list_files(NAME, "/nope").await.unwrap_err()),
                "dockerNotFound"
            );
            let e = b.list_files(NAME, "/d/bin").await.unwrap_err();
            assert!(e.to_string().contains("not a directory"), "{e}");
            assert_eq!(
                code(b.read_file(NAME, "/nope").await.unwrap_err()),
                "dockerNotFound"
            );
            let e = b.read_file(NAME, "/d").await.unwrap_err();
            assert!(e.to_string().contains("is a directory"), "{e}");

            let text = async |p: &str| b.read_file(NAME, p).await.unwrap();
            assert_eq!(text("/d/-dash").await.text.as_deref(), Some("hi\n"));
            assert_eq!(text("/d/bin").await.text, None);
            assert_eq!(text("/d/link").await.path, "/d/owned");
            assert_eq!(text("/etc/os-release").await.path, "/usr/lib/os-release");
            assert_eq!(
                text("/d/dirlink/tên có dấu.txt").await.text.as_deref(),
                Some("x\n")
            );
            let big = text("/d/big").await;
            assert_eq!((big.size, big.truncated), (30 << 20, true));
            if running {
                // Not in the archive API's view.
                let v = text("/proc/version").await;
                assert!(v.text.unwrap().starts_with("Linux"));
            }

            // Downloads.
            let dest = tmp.0.join("out");
            let mut told = 0;
            download_to(t, "d", &b, (NAME, "/d/big", false), &dest, |n| told = n)
                .await
                .unwrap();
            assert_eq!(std::fs::metadata(&dest).unwrap().len(), 30 << 20);
            download_to(t, "d", &b, (NAME, "/d/dirlink", true), &dest, |_| {})
                .await
                .unwrap();
            let tar = std::process::Command::new("tar")
                .arg("tf")
                .arg(&dest)
                .output()
                .unwrap();
            assert!(String::from_utf8_lossy(&tar.stdout).contains("deep"));

            // Uploads.
            let name = if running { "mới.txt" } else { "mới 2.txt" };
            let content = vec![b'z'; 3_000_001];
            upload(name, "/d/sub dir", &content, false).await.unwrap();
            let got = text(&format!("/d/sub dir/{name}")).await;
            assert_eq!(got.size, 3_000_001);
            let e = upload(name, "/d/sub dir", b"", false).await.unwrap_err();
            assert_eq!(e.code, "fileExists");
            upload(name, "/d/sub dir", b"", true).await.unwrap();
            assert_eq!(text(&format!("/d/sub dir/{name}")).await.size, 0);
            // Through a link: the file it leads to is replaced, as it was.
            upload("link", "/d", b"new", true).await.unwrap();
            let d = b.list_files(NAME, "/d").await.unwrap();
            let owned = d.entries.iter().find(|e| e.name == "owned").unwrap();
            assert_eq!((owned.mode, &*owned.owner, owned.size), (0o600, "1000", 3));
            assert!(
                d.entries
                    .iter()
                    .any(|e| e.name == "link" && e.kind == FileKind::Symlink)
            );
            upload("link", "/d", b"old", true).await.unwrap();
            let e = upload("sub dir", "/d", b"x", true).await.unwrap_err();
            assert!(e.message.contains("directory"), "{}", e.message);
            upload("x", "/nope", b"x", false).await.unwrap_err();
            if running {
                let e = upload("shm", "/dev/shm", b"x", false).await.unwrap_err();
                assert_eq!(e.code, "fileNotVisible", "{}", e.message);
            }
        }
        b.remove_container(NAME, true, true).await.unwrap();
    }

    /// Streams that end with their connection also end over `dial-stdio`.
    #[tokio::test]
    #[ignore = "needs the local test host (dev/test-server/up.sh)"]
    async fn reads_over_dial_stdio_on_local_test_server() {
        let state = AppState::for_tests(Options {
            demo: false,
            dev_test_server: true,
        });
        let mut profile = state.profile(&ServerId::new(DEV_SERVER_ID)).unwrap();
        profile.transport = nem_core::TransportPreference::DialStdio;
        let nem_core::AuthMethod::KeyFile { path } = &profile.auth else {
            panic!("the test host uses a key file");
        };
        let auth = nem_ssh::SshAuth::KeyFile {
            path: path.into(),
            passphrase: None,
        };
        let policy = nem_remote::HostKeyPolicy::TrustOnFirstUse;
        let host = nem_remote::connect(&profile, auth, policy).await.unwrap();
        let b = Backend::Remote(host);
        let c = "shop-api-worker-1";
        // More than the SSH server's MaxSessions: each stream must close.
        for _ in 0..8 {
            let d = b.list_files(c, "/etc").await.unwrap();
            assert!(!d.via_archive && d.entries.iter().any(|e| e.name == "hosts"));
            let f = b.read_file(c, "/bin/ls").await.unwrap();
            assert_eq!((f.path.as_str(), f.text), ("/bin/busybox", None));
        }
        let mut out = Vec::new();
        b.download_file(c, "/etc", true, &mut out).await.unwrap();
        assert!(out.len() > 10_000);
    }
}
