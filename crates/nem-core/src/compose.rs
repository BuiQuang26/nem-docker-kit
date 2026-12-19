use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ContainerSummary;

/// Containers of one Compose project, or the standalone ones (`project: None`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContainerGroup {
    pub project: Option<String>,
    pub working_dir: Option<String>,
    /// Compose files the project was started from (absolute paths).
    pub config_files: Vec<String>,
    pub running: usize,
    pub containers: Vec<ContainerSummary>,
}

/// Group containers by Compose project: projects sorted by name, containers
/// sorted by name inside each, standalone containers last.
pub fn group_by_compose(containers: Vec<ContainerSummary>) -> Vec<ContainerGroup> {
    let mut projects: BTreeMap<String, Vec<ContainerSummary>> = BTreeMap::new();
    let mut standalone = Vec::new();

    for c in containers {
        match &c.compose {
            Some(compose) => projects.entry(compose.project.clone()).or_default().push(c),
            None => standalone.push(c),
        }
    }

    let make = |project: Option<String>, mut containers: Vec<ContainerSummary>| {
        containers.sort_by(|a, b| a.name.cmp(&b.name));
        let working_dir = containers
            .iter()
            .find_map(|c| c.compose.as_ref()?.working_dir.clone());
        let config_files = containers
            .iter()
            .filter_map(|c| c.compose.as_ref())
            .map(|c| c.config_files.clone())
            .find(|f| !f.is_empty())
            .unwrap_or_default();
        ContainerGroup {
            project,
            working_dir,
            config_files,
            running: containers.iter().filter(|c| c.state.is_running()).count(),
            containers,
        }
    };

    let mut groups: Vec<ContainerGroup> = projects
        .into_iter()
        .map(|(name, cs)| make(Some(name), cs))
        .collect();
    if !standalone.is_empty() {
        groups.push(make(None, standalone));
    }
    groups
}

/// File names Compose looks for in the project directory, in its order.
pub const DEFAULT_COMPOSE_FILES: [&str; 4] = [
    "compose.yaml",
    "compose.yml",
    "docker-compose.yml",
    "docker-compose.yaml",
];

/// Where backups go, next to the file they were taken from.
pub const BACKUP_DIR: &str = ".nem-backup";

/// The Compose project a command acts on, as the UI knows it (from the
/// labels of its containers, which outlive a `down` in the UI's memory).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposeProject {
    pub name: String,
    pub working_dir: String,
    /// Empty when the labels did not say: Compose then finds the file itself.
    #[serde(default)]
    pub config_files: Vec<String>,
}

impl ComposeProject {
    /// Checks the name and paths before they reach a shell command line.
    /// Returns the field at fault.
    pub fn validate(&self) -> Result<(), &'static str> {
        if !is_valid_project_name(&self.name) {
            return Err("project");
        }
        if !is_clean_absolute_path(&self.working_dir) {
            return Err("workingDir");
        }
        if self.config_files.len() > 16
            || !self.config_files.iter().all(|f| is_clean_absolute_path(f))
        {
            return Err("configFiles");
        }
        Ok(())
    }

    /// The `.env` file Compose reads from the project directory.
    pub fn env_file(&self) -> String {
        join_path(&self.working_dir, ".env")
    }

    /// Files the UI may open and save for this project.
    pub fn is_editable(&self, path: &str) -> bool {
        if path == self.env_file() || self.config_files.iter().any(|f| f == path) {
            return true;
        }
        self.config_files.is_empty()
            && DEFAULT_COMPOSE_FILES
                .iter()
                .any(|name| path == join_path(&self.working_dir, name))
    }
}

/// `docker compose` sub-commands the UI runs on a whole project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ComposeAction {
    /// `up -d`: create or update containers and start them.
    Up,
    Pull,
    Restart,
    Stop,
    /// `down`: remove containers and networks; named volumes stay.
    Down,
}

impl ComposeAction {
    pub fn args(self) -> &'static [&'static str] {
        match self {
            Self::Up => &["up", "-d"],
            Self::Pull => &["pull"],
            Self::Restart => &["restart"],
            Self::Stop => &["stop"],
            Self::Down => &["down"],
        }
    }
}

/// Output of one `docker compose` run. A failed run is a result, not an
/// error: its output says why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposeRun {
    pub action: ComposeAction,
    /// The command as a user would type it, e.g. `docker compose up -d`.
    pub command: String,
    pub ok: bool,
    pub exit_code: Option<u32>,
    /// stdout and stderr together, ANSI-free.
    pub output: String,
    /// The output was longer and only its end is kept.
    pub truncated: bool,
    pub duration_ms: u64,
    /// Unix timestamp (seconds) when it finished.
    pub finished_at: i64,
}

/// Most output kept from one run (its end), in bytes.
pub const MAX_RUN_OUTPUT: usize = 256 * 1024;

/// Keep the end of `output`, cut on a line start when possible.
pub fn tail_output(output: &str) -> (String, bool) {
    if output.len() <= MAX_RUN_OUTPUT {
        return (output.to_owned(), false);
    }
    let mut start = output.len() - MAX_RUN_OUTPUT;
    while !output.is_char_boundary(start) {
        start += 1;
    }
    let rest = &output[start..];
    let rest = rest.find('\n').map_or(rest, |i| &rest[i + 1..]);
    (rest.to_owned(), true)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ComposeFileKind {
    Config,
    Env,
}

/// A project file as read from the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposeFile {
    pub path: String,
    pub kind: ComposeFileKind,
    /// `false` for a `.env` that is not there yet (content is then empty).
    pub exists: bool,
    pub content: String,
    /// Changes whenever the content does; sent back when saving so a file
    /// changed on the server meanwhile is not overwritten.
    pub version: String,
}

/// A save asked for by the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposeSave {
    pub path: String,
    pub content: String,
    /// `version` of the file the edit started from.
    pub base_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposeSaved {
    pub file: ComposeFile,
    /// Where the previous content was copied to; `None` for a new file.
    pub backup: Option<String>,
}

/// Result of `docker compose config` on an edited file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposeCheck {
    pub ok: bool,
    /// What Compose said about it (empty when fine).
    pub output: String,
}

/// Compose project names: lowercase letters, digits, `-` and `_`, starting
/// with a letter or digit.
pub fn is_valid_project_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit())
        && name.len() <= 255
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

/// An absolute path with no `.`/`..` parts, empty parts or control
/// characters.
pub fn is_clean_absolute_path(path: &str) -> bool {
    path.len() <= 4096
        && path.starts_with('/')
        && !path.chars().any(char::is_control)
        && (path == "/"
            || path[1..]
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != ".."))
}

/// `dir` + `/` + `name`, without doubling the slash.
pub fn join_path(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}

/// Last part of a path.
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Opaque version of a file's content (FNV-1a, 64 bit, with the length).
pub fn content_version(content: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in content {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{:x}-{hash:016x}", content.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ComposeRef, ContainerState};

    fn container(name: &str, project: Option<&str>, state: ContainerState) -> ContainerSummary {
        ContainerSummary {
            id: format!("{name:0>12}"),
            name: name.into(),
            image: "img".into(),
            image_id: String::new(),
            state,
            status: String::new(),
            exit_code: None,
            created: 0,
            ports: vec![],
            compose: project.map(|p| ComposeRef {
                project: p.into(),
                service: None,
                working_dir: Some(format!("/srv/{p}")),
                config_files: vec![],
            }),
            stats: None,
            volumes: vec![],
            networks: vec![],
        }
    }

    #[test]
    fn groups_projects_sorted_and_standalone_last() {
        let groups = group_by_compose(vec![
            container("backup", None, ContainerState::Exited),
            container("shop-b", Some("shop"), ContainerState::Running),
            container("mon-a", Some("monitoring"), ContainerState::Running),
            container("shop-a", Some("shop"), ContainerState::Restarting),
        ]);

        let names: Vec<_> = groups.iter().map(|g| g.project.as_deref()).collect();
        assert_eq!(names, [Some("monitoring"), Some("shop"), None]);

        let shop = &groups[1];
        assert_eq!(shop.running, 1);
        assert_eq!(shop.working_dir.as_deref(), Some("/srv/shop"));
        assert_eq!(shop.containers[0].name, "shop-a");
    }

    fn project() -> ComposeProject {
        ComposeProject {
            name: "shop-api".into(),
            working_dir: "/srv/shop-api".into(),
            config_files: vec!["/srv/shop-api/compose.yml".into()],
        }
    }

    #[test]
    fn project_validation() {
        assert_eq!(project().validate(), Ok(()));
        let bad_name = ComposeProject {
            name: "Shop API".into(),
            ..project()
        };
        assert_eq!(bad_name.validate(), Err("project"));
        let bad_dir = ComposeProject {
            working_dir: "/srv/../etc".into(),
            ..project()
        };
        assert_eq!(bad_dir.validate(), Err("workingDir"));
        let bad_file = ComposeProject {
            config_files: vec!["compose.yml".into()],
            ..project()
        };
        assert_eq!(bad_file.validate(), Err("configFiles"));
        let newline = ComposeProject {
            config_files: vec!["/srv/a\nb.yml".into()],
            ..project()
        };
        assert_eq!(newline.validate(), Err("configFiles"));
    }

    #[test]
    fn editable_files() {
        let p = project();
        assert!(p.is_editable("/srv/shop-api/compose.yml"));
        assert!(p.is_editable("/srv/shop-api/.env"));
        assert!(!p.is_editable("/srv/shop-api/docker-compose.yml"));
        assert!(!p.is_editable("/etc/passwd"));
        let unknown = ComposeProject {
            config_files: vec![],
            ..project()
        };
        assert!(unknown.is_editable("/srv/shop-api/docker-compose.yml"));
        assert!(!unknown.is_editable("/srv/shop-api/other.yml"));
    }

    #[test]
    fn names_and_paths() {
        assert!(is_valid_project_name("shop-api"));
        assert!(is_valid_project_name("a_1"));
        assert!(!is_valid_project_name("-a"));
        assert!(!is_valid_project_name(""));
        assert!(!is_valid_project_name("a'b"));
        assert!(is_clean_absolute_path("/"));
        assert!(is_clean_absolute_path("/home/deploy/my app/compose.yml"));
        assert!(!is_clean_absolute_path("/a//b"));
        assert!(!is_clean_absolute_path("/a/./b"));
        assert!(!is_clean_absolute_path("/a/"));
        assert_eq!(join_path("/srv/", ".env"), "/srv/.env");
        assert_eq!(file_name("/srv/a/compose.yml"), "compose.yml");
    }

    #[test]
    fn versions_and_output_tail() {
        assert_ne!(content_version(b"a"), content_version(b"b"));
        assert_eq!(content_version(b""), content_version(b""));
        let (short, cut) = tail_output("ok\n");
        assert_eq!((short.as_str(), cut), ("ok\n", false));
        let long = "line\n".repeat(MAX_RUN_OUTPUT / 4);
        let (kept, cut) = tail_output(&long);
        assert!(cut);
        assert!(kept.len() <= MAX_RUN_OUTPUT);
        assert!(kept.starts_with("line\n"));
    }

    #[test]
    fn no_standalone_group_when_empty() {
        let groups = group_by_compose(vec![container("a", Some("p"), ContainerState::Running)]);
        assert_eq!(groups.len(), 1);
    }
}
