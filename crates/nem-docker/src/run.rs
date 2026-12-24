//! Request bodies and answers of `docker run`.

use nem_core::{ContainerRun, RunMountKind};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::DockerError;

/// Body of `POST /containers/create`.
pub fn create_body(spec: &ContainerRun) -> Value {
    let mut exposed = Map::new();
    let mut bindings = Map::new();
    for p in &spec.ports {
        let key = format!("{}/{}", p.container_port, p.protocol);
        exposed.insert(key.clone(), json!({}));
        let binding = json!({
            "HostIp": p.host_ip.as_deref().unwrap_or(""),
            // Empty: a free port.
            "HostPort": p.host_port.map(|p| p.to_string()).unwrap_or_default(),
        });
        if let Some(list) = bindings
            .entry(key)
            .or_insert_with(|| json!([]))
            .as_array_mut()
        {
            list.push(binding);
        }
    }
    // `Mounts`, not `Binds`: a mistyped host path is an error instead of a
    // new empty directory owned by root.
    let mounts: Vec<Value> = spec
        .mounts
        .iter()
        .map(|m| {
            json!({
                "Type": match m.kind {
                    RunMountKind::Volume => "volume",
                    RunMountKind::Bind => "bind",
                },
                "Source": m.source,
                "Target": m.target,
                "ReadOnly": m.read_only,
            })
        })
        .collect();

    let mut host = json!({
        "PortBindings": bindings,
        "Mounts": mounts,
        "RestartPolicy": { "Name": spec.restart.api_name() },
        "AutoRemove": spec.auto_remove,
    });
    if let Some(n) = &spec.network {
        host["NetworkMode"] = n.as_str().into();
    }
    if let Some(m) = spec.memory {
        host["Memory"] = m.into();
    }
    if let Some(c) = spec.cpus {
        host["NanoCpus"] = ((c * 1e9).round() as i64).into();
    }

    let mut body = json!({
        "Image": spec.image,
        "Env": spec.env,
        "Labels": spec.labels,
        "ExposedPorts": exposed,
        "Tty": spec.interactive,
        "OpenStdin": spec.interactive,
        "HostConfig": host,
    });
    // Left out when empty, so the image's own values stay.
    if !spec.command.is_empty() {
        body["Cmd"] = json!(spec.command);
    }
    if !spec.entrypoint.is_empty() {
        body["Entrypoint"] = json!(spec.entrypoint);
    }
    if let Some(u) = &spec.user {
        body["User"] = u.as_str().into();
    }
    if let Some(d) = &spec.working_dir {
        body["WorkingDir"] = d.as_str().into();
    }
    body
}

/// `{"Id": "...", "Warnings": [...] | null}` → id and warnings.
pub fn created_from_json(body: &[u8]) -> Result<(String, Vec<String>), DockerError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Raw {
        id: String,
        #[serde(default)]
        warnings: Option<Vec<String>>,
    }
    let raw: Raw = serde_json::from_slice(body)?;
    Ok((raw.id, raw.warnings.unwrap_or_default()))
}

/// Whether creating failed only because the host lacks the image.
pub fn is_missing_image(e: &DockerError) -> bool {
    matches!(e, DockerError::Api { status: 404, message } if message.to_lowercase().contains("no such image"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nem_core::{PortPublish, RestartPolicy, RunMount};

    #[test]
    fn body_keeps_the_image_defaults() {
        let body = create_body(&ContainerRun {
            image: "nginx".into(),
            ..Default::default()
        });
        for key in ["Cmd", "Entrypoint", "User", "WorkingDir"] {
            assert!(body.get(key).is_none(), "{key}");
        }
        for key in ["Memory", "NanoCpus", "NetworkMode"] {
            assert!(body["HostConfig"].get(key).is_none(), "{key}");
        }
        assert_eq!(body["HostConfig"]["RestartPolicy"]["Name"], "no");
    }

    #[test]
    fn body_of_a_full_spec() {
        let port = |ip: Option<&str>, host_port| PortPublish {
            host_ip: ip.map(Into::into),
            host_port,
            container_port: 80,
            protocol: "tcp".into(),
        };
        let body = create_body(&ContainerRun {
            image: "nginx".into(),
            command: vec!["sh".into(), "-c".into(), "a b".into()],
            ports: vec![port(None, Some(8080)), port(Some("127.0.0.1"), None)],
            mounts: vec![RunMount {
                kind: RunMountKind::Bind,
                source: "/srv/a".into(),
                target: "/a".into(),
                read_only: true,
            }],
            restart: RestartPolicy::UnlessStopped,
            memory: Some(1 << 29),
            cpus: Some(1.5),
            interactive: true,
            ..Default::default()
        });
        assert_eq!(body["Cmd"], json!(["sh", "-c", "a b"]));
        assert_eq!(body["ExposedPorts"], json!({ "80/tcp": {} }));
        assert_eq!(
            body["HostConfig"]["PortBindings"],
            json!({ "80/tcp": [
                { "HostIp": "", "HostPort": "8080" },
                { "HostIp": "127.0.0.1", "HostPort": "" },
            ]})
        );
        assert_eq!(
            body["HostConfig"]["Mounts"],
            json!([{ "Type": "bind", "Source": "/srv/a", "Target": "/a", "ReadOnly": true }])
        );
        assert_eq!(
            body["HostConfig"]["RestartPolicy"]["Name"],
            "unless-stopped"
        );
        assert_eq!(body["HostConfig"]["Memory"], 1 << 29);
        assert_eq!(body["HostConfig"]["NanoCpus"], 1_500_000_000i64);
        assert_eq!(
            (&body["Tty"], &body["OpenStdin"]),
            (&json!(true), &json!(true))
        );
    }

    #[test]
    fn answers() {
        let (id, w) = created_from_json(br#"{"Id":"abc","Warnings":null}"#).unwrap();
        assert_eq!((id.as_str(), w.len()), ("abc", 0));
        let api = |status, message: &str| DockerError::Api {
            status,
            message: message.into(),
        };
        assert!(is_missing_image(&api(404, "No such image: nginx:latest")));
        assert!(!is_missing_image(&api(404, "network x not found")));
        assert!(!is_missing_image(&api(409, "No such image")));
    }
}
