use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ContainerSummary;

/// Containers of one Compose project, or the standalone ones (`project: None`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContainerGroup {
    pub project: Option<String>,
    pub working_dir: Option<String>,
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
        ContainerGroup {
            project,
            working_dir,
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

    #[test]
    fn no_standalone_group_when_empty() {
        let groups = group_by_compose(vec![container("a", Some("p"), ContainerState::Running)]);
        assert_eq!(groups.len(), 1);
    }
}
