//! Compose projects over SSH: the `docker compose` CLI and small shell
//! scripts (no SFTP). Every path and name is checked by
//! [`check_compose_target`] and single-quoted before it reaches the shell.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nem_core::{
    BACKUP_DIR, ComposeAction, ComposeCheck, ComposeFile, ComposeFileKind, ComposeProject,
    ComposeRun, ComposeSave, ComposeSaved, DEFAULT_COMPOSE_FILES, content_version, file_name,
    join_path, tail_output,
};
use nem_docker::{ComposeApi, ComposeError, check_compose_target};
use nem_ssh::ExecOutput;

use crate::RemoteHost;

/// A pull of large images can take a while; past this the run is reported
/// as failed (the remote command may still finish on its own).
const RUN_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// Reading, checking and saving files.
const FILE_TIMEOUT: Duration = Duration::from_secs(60);
/// Files larger than this are not opened in the editor.
const MAX_FILE: usize = 1024 * 1024;
/// Exit code the scripts use for "file does not exist".
const MISSING: u32 = 44;
/// Exit code the scripts use for "Compose rejected the file".
const INVALID: u32 = 45;

/// Single-quote `s` for a POSIX shell.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn parent(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) => "/",
        Some(i) => &path[..i],
        None => ".",
    }
}

/// `docker compose` with the project's directory, name and files.
/// `edited` swaps one file for the shell variable `$tmp` (to check an edit).
fn compose_cmd(project: &ComposeProject, edited: Option<&str>) -> String {
    let mut cmd = format!(
        "docker compose --ansi never --project-directory {} -p {}",
        sh_quote(&project.working_dir),
        sh_quote(&project.name)
    );
    let env = project.env_file();
    let mut files: Vec<&str> = project.config_files.iter().map(String::as_str).collect();
    // No files in the labels: Compose finds the default one; to check an
    // edit of it, name the edited copy alone.
    if files.is_empty() && edited.is_some_and(|e| e != env) {
        files.push(edited.unwrap_or_default());
    }
    for f in files {
        if Some(f) == edited {
            cmd.push_str(" -f \"$tmp\"");
        } else {
            cmd.push_str(&format!(" -f {}", sh_quote(f)));
        }
    }
    if edited == Some(env.as_str()) {
        cmd.push_str(" --env-file \"$tmp\"");
    }
    cmd
}

/// `docker compose <action>`, output merged, as one command line.
pub fn run_script(project: &ComposeProject, action: ComposeAction) -> String {
    format!(
        "cd {} && {} {} 2>&1",
        sh_quote(&project.working_dir),
        compose_cmd(project, None),
        action.args().join(" ")
    )
}

/// Print the file, or exit [`MISSING`] when it is not there.
pub fn read_script(path: &str) -> String {
    let p = sh_quote(path);
    format!("if [ -e {p} ]; then cat -- {p}; else exit {MISSING}; fi")
}

/// Print the first default Compose file found in the project directory.
pub fn find_default_script(project: &ComposeProject) -> String {
    let names: Vec<String> = DEFAULT_COMPOSE_FILES.iter().map(|n| sh_quote(n)).collect();
    format!(
        "cd {} && for f in {}; do if [ -f \"$f\" ]; then printf '%s' \"$f\"; exit 0; fi; done; exit {MISSING}",
        sh_quote(&project.working_dir),
        names.join(" ")
    )
}

/// Stdin goes to a temporary file next to `path`, removed on exit.
fn with_temp(project: &ComposeProject, path: &str) -> String {
    format!(
        "cd {dir} || exit 1\n\
         tmp={tmp}/.nem-edit-$$\n\
         trap 'rm -f \"$tmp\"' EXIT\n\
         cat > \"$tmp\" || exit 1\n\
         out=$({compose} config -q 2>&1) || {{ printf '%s' \"$out\"; exit {INVALID}; }}\n",
        dir = sh_quote(&project.working_dir),
        tmp = sh_quote(parent(path)),
        compose = compose_cmd(project, Some(path)),
    )
}

/// Check stdin as the new content of `path` with `docker compose config`.
pub fn check_script(project: &ComposeProject, path: &str) -> String {
    with_temp(project, path)
}

/// Check stdin, copy the current file to the backup folder next to it,
/// then move the new content in place (keeping the file's mode). Prints
/// the backup path.
pub fn save_script(project: &ComposeProject, path: &str) -> String {
    let target = sh_quote(path);
    let backup_dir = sh_quote(&join_path(parent(path), BACKUP_DIR));
    let name = sh_quote(file_name(path));
    format!(
        "{check}\
         backup=\n\
         if [ -e {target} ]; then\n\
         \x20 [ -f {target} ] || {{ echo 'not a regular file' >&2; exit 1; }}\n\
         \x20 mkdir -p {backup_dir} || exit 1\n\
         \x20 backup={backup_dir}/{name}.$(date +%Y%m%d-%H%M%S)\n\
         \x20 cp -p {target} \"$backup\" || exit 1\n\
         \x20 mode=$(stat -c %a {target} 2>/dev/null || stat -f %Lp {target} 2>/dev/null) && chmod \"$mode\" \"$tmp\"\n\
         fi\n\
         mv -f \"$tmp\" {target} || exit 1\n\
         printf '%s' \"$backup\"\n",
        check = with_temp(project, path),
    )
}

/// Compose names the temporary copy in its messages; show the real file.
pub fn untemp(output: &str, path: &str) -> String {
    let prefix = format!("{}/.nem-edit-", parent(path).trim_end_matches('/'));
    let mut out = String::with_capacity(output.len());
    let mut rest = output;
    while let Some(i) = rest.find(&prefix) {
        out.push_str(&rest[..i]);
        let after = &rest[i + prefix.len()..];
        let digits = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits == 0 {
            out.push_str(&prefix);
        } else {
            out.push_str(path);
        }
        rest = &after[digits..];
    }
    out.push_str(rest);
    out
}

fn stderr_text(out: &ExecOutput) -> String {
    let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    if err.is_empty() {
        format!("exit status {:?}", out.exit_status)
    } else {
        err
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl RemoteHost {
    async fn exec_timed(
        &self,
        script: &str,
        input: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<ExecOutput, ComposeError> {
        let run = self.session().exec_with_input(script, input);
        match tokio::time::timeout(timeout, run).await {
            Ok(out) => out.map_err(|e| ComposeError::Transport(e.to_string())),
            Err(_) => Err(ComposeError::Failed(format!(
                "no answer after {} s",
                timeout.as_secs()
            ))),
        }
    }

    async fn read_file(
        &self,
        path: &str,
        kind: ComposeFileKind,
    ) -> Result<ComposeFile, ComposeError> {
        let out = self
            .exec_timed(&read_script(path), None, FILE_TIMEOUT)
            .await?;
        let exists = match out.exit_status {
            Some(0) => true,
            Some(MISSING) if kind == ComposeFileKind::Env => false,
            Some(MISSING) => return Err(ComposeError::Failed(format!("{path}: no such file"))),
            _ => {
                return Err(ComposeError::Failed(format!(
                    "{path}: {}",
                    stderr_text(&out)
                )));
            }
        };
        if out.stdout.len() > MAX_FILE {
            return Err(ComposeError::Failed(format!(
                "{path} is larger than {} KiB",
                MAX_FILE / 1024
            )));
        }
        let content = String::from_utf8(out.stdout)
            .map_err(|_| ComposeError::Failed(format!("{path} is not UTF-8 text")))?;
        Ok(ComposeFile {
            path: path.to_owned(),
            kind,
            exists,
            version: content_version(content.as_bytes()),
            content,
        })
    }

    fn kind_of(project: &ComposeProject, path: &str) -> ComposeFileKind {
        if path == project.env_file() {
            ComposeFileKind::Env
        } else {
            ComposeFileKind::Config
        }
    }
}

impl ComposeApi for RemoteHost {
    async fn compose_files(
        &self,
        project: &ComposeProject,
    ) -> Result<Vec<ComposeFile>, ComposeError> {
        check_compose_target(project, None)?;
        let mut paths = project.config_files.clone();
        if paths.is_empty() {
            let out = self
                .exec_timed(&find_default_script(project), None, FILE_TIMEOUT)
                .await?;
            match out.exit_status {
                Some(0) => paths.push(join_path(&project.working_dir, &out.stdout_trimmed())),
                Some(MISSING) => {
                    return Err(ComposeError::Failed(format!(
                        "no Compose file in {}",
                        project.working_dir
                    )));
                }
                _ => return Err(ComposeError::Failed(stderr_text(&out))),
            }
        }
        let mut files = Vec::with_capacity(paths.len() + 1);
        for path in paths {
            files.push(self.read_file(&path, ComposeFileKind::Config).await?);
        }
        files.push(
            self.read_file(&project.env_file(), ComposeFileKind::Env)
                .await?,
        );
        Ok(files)
    }

    async fn compose_check(
        &self,
        project: &ComposeProject,
        path: &str,
        content: &str,
    ) -> Result<ComposeCheck, ComposeError> {
        check_compose_target(project, Some(path))?;
        let out = self
            .exec_timed(
                &check_script(project, path),
                Some(content.as_bytes()),
                FILE_TIMEOUT,
            )
            .await?;
        match out.exit_status {
            Some(0) => Ok(ComposeCheck {
                ok: true,
                output: String::new(),
            }),
            Some(INVALID) => Ok(ComposeCheck {
                ok: false,
                output: untemp(String::from_utf8_lossy(&out.stdout).trim(), path),
            }),
            _ => Err(ComposeError::Failed(stderr_text(&out))),
        }
    }

    async fn compose_save(
        &self,
        project: &ComposeProject,
        save: &ComposeSave,
    ) -> Result<ComposeSaved, ComposeError> {
        check_compose_target(project, Some(&save.path))?;
        let kind = Self::kind_of(project, &save.path);
        // Not atomic with the write, but catches the usual case: someone
        // edited the file on the server while it was open here.
        let current = self.read_file(&save.path, kind).await?;
        if current.version != save.base_version {
            return Err(ComposeError::Changed(save.path.clone()));
        }
        let out = self
            .exec_timed(
                &save_script(project, &save.path),
                Some(save.content.as_bytes()),
                FILE_TIMEOUT,
            )
            .await?;
        match out.exit_status {
            Some(0) => {}
            Some(INVALID) => {
                return Err(ComposeError::Invalid(untemp(
                    String::from_utf8_lossy(&out.stdout).trim(),
                    &save.path,
                )));
            }
            _ => return Err(ComposeError::Failed(stderr_text(&out))),
        }
        let backup = out.stdout_trimmed();
        tracing::info!(project = %project.name, path = %save.path, "compose file saved");
        Ok(ComposeSaved {
            file: ComposeFile {
                path: save.path.clone(),
                kind,
                exists: true,
                version: content_version(save.content.as_bytes()),
                content: save.content.clone(),
            },
            backup: (!backup.is_empty()).then_some(backup),
        })
    }

    async fn compose_run(
        &self,
        project: &ComposeProject,
        action: ComposeAction,
    ) -> Result<ComposeRun, ComposeError> {
        check_compose_target(project, None)?;
        let started = Instant::now();
        let command = format!("docker compose {}", action.args().join(" "));
        tracing::info!(project = %project.name, %command, "compose run");
        let result = self
            .exec_timed(&run_script(project, action), None, RUN_TIMEOUT)
            .await;
        let (ok, exit_code, raw) = match result {
            Ok(out) => {
                let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
                text.push_str(&String::from_utf8_lossy(&out.stderr));
                (out.success(), out.exit_status, text)
            }
            Err(ComposeError::Failed(msg)) => (false, None, msg),
            Err(e) => return Err(e),
        };
        let (output, truncated) = tail_output(&raw);
        Ok(ComposeRun {
            action,
            command,
            ok,
            exit_code,
            output,
            truncated,
            duration_ms: started.elapsed().as_millis() as u64,
            finished_at: now(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(files: &[&str]) -> ComposeProject {
        ComposeProject {
            name: "shop-api".into(),
            working_dir: "/srv/shop api".into(),
            config_files: files.iter().map(|f| (*f).to_owned()).collect(),
        }
    }

    #[test]
    fn quoting() {
        assert_eq!(sh_quote("a b"), "'a b'");
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
        assert_eq!(parent("/srv/a/compose.yml"), "/srv/a");
        assert_eq!(parent("/compose.yml"), "/");
    }

    #[test]
    fn run_command_names_project_and_files() {
        let p = project(&["/srv/shop api/compose.yml", "/srv/shop api/prod.yml"]);
        assert_eq!(
            run_script(&p, ComposeAction::Up),
            "cd '/srv/shop api' && docker compose --ansi never --project-directory '/srv/shop api' \
             -p 'shop-api' -f '/srv/shop api/compose.yml' -f '/srv/shop api/prod.yml' up -d 2>&1"
        );
        let bare = project(&[]);
        assert!(run_script(&bare, ComposeAction::Down).ends_with("-p 'shop-api' down 2>&1"));
    }

    #[test]
    fn check_swaps_the_edited_file() {
        let p = project(&["/srv/shop api/compose.yml", "/srv/shop api/prod.yml"]);
        let s = check_script(&p, "/srv/shop api/prod.yml");
        assert!(s.contains("tmp='/srv/shop api'/.nem-edit-$$"));
        assert!(s.contains("-f '/srv/shop api/compose.yml' -f \"$tmp\" config -q"));
        let env = check_script(&p, "/srv/shop api/.env");
        assert!(env.contains("-f '/srv/shop api/prod.yml' --env-file \"$tmp\" config -q"));
        // Labels without files: the edited default file is named alone.
        let bare = project(&[]);
        let s = check_script(&bare, "/srv/shop api/compose.yml");
        assert!(s.contains("-p 'shop-api' -f \"$tmp\" config -q"));
        let s = check_script(&bare, "/srv/shop api/.env");
        assert!(s.contains("-p 'shop-api' --env-file \"$tmp\" config -q"));
    }

    #[test]
    fn messages_name_the_real_file() {
        assert_eq!(
            untemp(
                "failed to parse /srv/a/.nem-edit-4711: yaml: line 3",
                "/srv/a/compose.yml"
            ),
            "failed to parse /srv/a/compose.yml: yaml: line 3"
        );
        assert_eq!(untemp("/.nem-edit-9 bad", "/.env"), "/.env bad");
        assert_eq!(
            untemp("/srv/a/.nem-edit-x", "/srv/a/b"),
            "/srv/a/.nem-edit-x"
        );
    }

    #[test]
    fn save_backs_up_next_to_the_file() {
        let p = project(&["/srv/shop api/compose.yml"]);
        let s = save_script(&p, "/srv/shop api/compose.yml");
        assert!(s.contains("mkdir -p '/srv/shop api/.nem-backup'"));
        assert!(s.contains("backup='/srv/shop api/.nem-backup'/'compose.yml'.$(date"));
        assert!(s.contains("mv -f \"$tmp\" '/srv/shop api/compose.yml'"));
    }
}
