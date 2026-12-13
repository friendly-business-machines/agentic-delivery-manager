use super::*;
use serde_yaml_ng::Value as Yaml;
pub(super) struct Configuration {
    pub statuses: Vec<String>,
    pub labels: Vec<String>,
    pub prefix: String,
    pub directory: String,
}
fn bad(ctx: &TrackerContext<'_>) -> IssueCallOutcome {
    failure(ctx.prepared.request.action.operation(),ErrorKind::InvalidInput,None,"Backlog.md requires readable, unambiguous, already migrated local configuration: disable auto_commit/remote_operations, provision task_prefix/default_port/auto_open_browser, and migrate legacy milestones yourself".into(),false,&ctx.redactor())
}
fn simple_metadata(source: &str) -> (bool, Option<String>) {
    let mut name = false;
    let mut directory = None;
    for line in source.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value
            .trim()
            .trim_start_matches(['\'', '"'])
            .trim_end_matches(['\'', '"']);
        match key.trim() {
            "project_name" | "projectName" if !value.is_empty() => name = true,
            "backlog_directory" | "backlogDirectory" => directory = Some(value.into()),
            _ => {}
        }
    }
    (name, directory)
}
impl BacklogMdAdapter {
    async fn config_file(
        &self,
        ctx: &TrackerContext<'_>,
        path: &str,
    ) -> NativeResult<Option<Vec<u8>>> {
        self.port
            .read_project_file(path, 64 * 1024)
            .await
            .map_err(|error| process_error(ctx, RequestRole::Read, error))
    }
    async fn folder_config(
        &self,
        ctx: &TrackerContext<'_>,
        directory: &str,
    ) -> NativeResult<Option<Vec<u8>>> {
        if let Some(bytes) = self
            .config_file(ctx, &format!("{directory}/config.yml"))
            .await?
        {
            return Ok(Some(bytes));
        }
        self.config_file(ctx, &format!("{directory}/config.yaml"))
            .await
    }
    async fn native_directory(
        &self,
        ctx: &TrackerContext<'_>,
        directory: &str,
    ) -> NativeResult<bool> {
        self.port
            .project_directory_exists(directory)
            .await
            .map_err(|error| process_error(ctx, RequestRole::Read, error))
    }
    pub(super) async fn configuration(
        &self,
        ctx: &TrackerContext<'_>,
    ) -> NativeResult<Configuration> {
        self.port
            .require_containment()
            .map_err(|error| process_error(ctx, RequestRole::Read, error))?;
        let root = self.config_file(ctx, "backlog.config.yml").await?;
        let root_metadata = root
            .as_ref()
            .and_then(|b| std::str::from_utf8(b).ok())
            .map(simple_metadata);
        let (bytes, directory) = if let Some((true, Some(directory))) = root_metadata.as_ref() {
            // The native root resolver uses this deliberately simple lexical grammar,
            // not the YAML scalar decoder. Refuse an ambiguous/escaping path.
            if directory.is_empty()
                || directory == "."
                || directory.contains('\\')
                || directory.contains(':')
                || directory
                    .split('/')
                    .any(|p| p.is_empty() || p == "." || p == "..")
            {
                return Err(bad(ctx));
            }
            if !self.native_directory(ctx, directory).await? {
                return Err(bad(ctx));
            }
            (root.unwrap(), directory.clone())
        } else {
            let default = self.folder_config(ctx, "backlog").await?;
            let hidden = if default.is_none() {
                self.folder_config(ctx, ".backlog").await?
            } else {
                None
            };
            let directory = if default.is_some() {
                "backlog"
            } else if hidden.is_some() {
                ".backlog"
            } else if self.native_directory(ctx, "backlog").await? {
                "backlog"
            } else if self.native_directory(ctx, ".backlog").await? {
                ".backlog"
            } else {
                return Err(bad(ctx));
            };
            let bytes = if root_metadata.is_some_and(|m| m.0) {
                root.unwrap()
            } else {
                default.or(hidden).ok_or_else(|| bad(ctx))?
            };
            (bytes, directory.into())
        };
        Configuration::parse(ctx, &bytes, directory)
    }
}
impl Configuration {
    fn parse(ctx: &TrackerContext<'_>, bytes: &[u8], directory: String) -> NativeResult<Self> {
        let source = std::str::from_utf8(bytes)
            .map_err(|_| bad(ctx))?
            .trim_start_matches('\u{feff}');
        let yaml: Yaml = serde_yaml_ng::from_str(source).map_err(|_| bad(ctx))?;
        let map = yaml.as_mapping().ok_or_else(|| bad(ctx))?;
        // Native scalar recognition is lexical. Quoted/merged keys must not trick a
        // YAML decoder into authorizing flags that the native line reader ignores.
        let root_indent = source
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.trim().starts_with('#') && l.trim() != "---")
            .map(|l| l.len() - l.trim_start().len())
            .min()
            .ok_or_else(|| bad(ctx))?;
        for key in map.keys() {
            let key = key.as_str().ok_or_else(|| bad(ctx))?;
            if !source.lines().any(|l| {
                l.len() - l.trim_start().len() == root_indent
                    && l.trim_start()
                        .split_once(':')
                        .is_some_and(|(k, _)| k.trim() == key)
            }) {
                return Err(bad(ctx));
            }
        }
        let scalar = |key: &str| {
            map.get(Yaml::String(key.into())).and_then(|v| match v {
                Yaml::String(s) => Some(s.clone()),
                Yaml::Bool(b) => Some(b.to_string()),
                Yaml::Number(n) => Some(n.to_string()),
                _ => None,
            })
        };
        for key in ["auto_commit", "remote_operations"] {
            if scalar(key).is_none_or(|v| !v.eq_ignore_ascii_case("false")) {
                return Err(bad(ctx));
            }
        }
        // CLI startup migrates before every ordinary command. These prerequisites
        // prevent config/default/draft renames rather than running a migration.
        if scalar("auto_open_browser").is_none()
            || scalar("default_port")
                .and_then(|s| s.parse::<u16>().ok())
                .is_none()
        {
            return Err(bad(ctx));
        }
        if map
            .get(Yaml::String("milestones".into()))
            .is_some_and(|v| !v.is_null() && v.as_sequence().is_none_or(|s| !s.is_empty()))
        {
            return Err(bad(ctx));
        }
        let prefix = scalar("task_prefix")
            .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_alphabetic()))
            .ok_or_else(|| bad(ctx))?;
        // A global callback can administer anything. Per-task native callbacks remain
        // an explicit documented native-tool trust boundary, not an OS sandbox claim.
        for key in ["onStatusChange", "on_status_change"] {
            if let Some(value) = map.get(Yaml::String(key.into()))
                && !value.as_str().is_some_and(str::is_empty)
            {
                return Err(bad(ctx));
            }
        }
        let list = |key: &str, default: Vec<String>| -> NativeResult<Vec<String>> {
            let Some(value) = map.get(Yaml::String(key.into())) else {
                return Ok(default);
            };
            let items = value.as_sequence().ok_or_else(|| bad(ctx))?;
            let mut result = Vec::new();
            for item in items {
                let item = item
                    .as_str()
                    .filter(|s| !s.trim().is_empty() && !s.contains('\0'))
                    .ok_or_else(|| bad(ctx))?;
                if result.iter().any(|v| v == item) {
                    return Err(bad(ctx));
                }
                result.push(item.into());
            }
            Ok(result)
        };
        let statuses = list(
            "statuses",
            vec!["To Do".into(), "In Progress".into(), "Done".into()],
        )?;
        let labels = list("labels", vec![])?;
        if statuses.is_empty() {
            return Err(bad(ctx));
        }
        Ok(Self {
            statuses,
            labels,
            prefix,
            directory,
        })
    }
}
