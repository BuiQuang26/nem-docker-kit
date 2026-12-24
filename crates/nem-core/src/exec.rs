//! An interactive shell inside a container (`docker exec -it`).

use serde::{Deserialize, Serialize};

/// Where and how to start a container shell.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecTarget {
    /// Container id or name.
    pub container: String,
    /// Shell to run, by name or path; `None` picks `bash`, else `sh`.
    #[serde(default)]
    pub shell: Option<String>,
    /// `user[:group]`, names or ids; `None` is the container's own user.
    #[serde(default)]
    pub user: Option<String>,
}

impl ExecTarget {
    /// The field that is not valid, if any.
    pub fn validate(&self) -> Result<(), &'static str> {
        if !crate::is_valid_container_ref(&self.container) {
            return Err("container");
        }
        if self.shell.as_deref().is_some_and(|s| !is_valid_shell(s)) {
            return Err("shell");
        }
        if self.user.as_deref().is_some_and(|u| !is_valid_exec_user(u)) {
            return Err("user");
        }
        Ok(())
    }
}

/// One program name or path: no arguments, no leading option dash.
fn is_valid_shell(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'.' | b'-' | b'+'))
}

pub(crate) fn is_valid_exec_user(s: &str) -> bool {
    let (user, group) = match s.split_once(':') {
        Some((u, g)) => (u, Some(g)),
        None => (s, None),
    };
    let part = |p: &str| {
        !p.is_empty()
            && p.len() <= 64
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    };
    part(user) && group.is_none_or(part)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(shell: Option<&str>, user: Option<&str>) -> ExecTarget {
        ExecTarget {
            container: "web-1".into(),
            shell: shell.map(Into::into),
            user: user.map(Into::into),
        }
    }

    #[test]
    fn accepts_shells_and_users() {
        for shell in [None, Some("bash"), Some("/busybox/sh")] {
            assert_eq!(target(shell, None).validate(), Ok(()));
        }
        for user in ["root", "1000", "1000:1000", "www-data:www-data"] {
            assert_eq!(target(None, Some(user)).validate(), Ok(()));
        }
    }

    #[test]
    fn names_the_bad_field() {
        for shell in ["", "bash -c id", "-c", "sh;id"] {
            assert_eq!(target(Some(shell), None).validate(), Err("shell"));
        }
        for user in ["", ":", "root:", ":root", "a b", "a:b:c"] {
            assert_eq!(target(None, Some(user)).validate(), Err("user"));
        }
        let bad = ExecTarget {
            container: "../x".into(),
            ..Default::default()
        };
        assert_eq!(bad.validate(), Err("container"));
    }
}
