use super::*;
use serde_yaml_ng::Value as Yaml;
#[derive(Deserialize)]
struct Metadata {
    #[serde(default)]
    backend: Option<String>,
    dolt_mode: String,
    dolt_database: String,
    project_id: String,
    #[serde(default)]
    dolt_server_host: Option<String>,
    #[serde(default)]
    dolt_server_port: Option<u16>,
}
impl BeadsAdapter {
    async fn file(&self, ctx: &TrackerContext<'_>, path: &str) -> NativeResult<Option<Vec<u8>>> {
        self.port
            .read_project_file(path, 64 * 1024)
            .await
            .map_err(|e| process_error(ctx, e))
    }
    pub(super) async fn write_configuration(&self, ctx: &TrackerContext<'_>) -> NativeResult<()> {
        let version=self.file(ctx,".beads/.local_version").await?.ok_or_else(||input(ctx,"Beads writes require an already provisioned v1.4.0 .local_version marker; no automatic migration is permitted"))?;
        if std::str::from_utf8(&version).ok().map(str::trim) != Some(BEADS_VERSION) {
            return Err(input(
                ctx,
                "Beads store version marker differs from the pinned tool; migrate independently before writing",
            ));
        }
        Ok(())
    }
    pub(super) async fn configuration(&self, ctx: &TrackerContext<'_>) -> NativeResult<()> {
        self.port
            .require_containment()
            .map_err(|e| process_error(ctx, e))?;
        for path in [".beads/redirect", ".beads/.env", ".beads/routes.jsonl"] {
            if self.file(ctx, path).await?.is_some() {
                return Err(input(
                    ctx,
                    "Beads redirect/dotenv/prefix-routing selection is not allowed for an explicitly scoped existing store",
                ));
            }
        }
        let bytes=self.file(ctx,".beads/metadata.json").await?.ok_or_else(||input(ctx,"Beads requires its own existing .beads/metadata.json; no ancestor, legacy migration, or initialization is attempted"))?;
        let metadata: Metadata = crate::run_store::decode(&bytes)
            .map_err(|_| input(ctx, "invalid or ambiguous Beads metadata.json"))?;
        if metadata.backend.as_deref().is_some_and(|v| v != "dolt")
            || metadata.dolt_database.trim().is_empty()
            || metadata.project_id.trim().is_empty()
        {
            return Err(input(
                ctx,
                "Beads requires an explicitly initialized Dolt database and project identity",
            ));
        }
        if metadata.dolt_mode == "proxied-server" {
            return Err(unsupported(
                ctx,
                "Beads v1.4.0 proxied-server refuses strict --readonly and may spawn a persistent db-proxy-child; no fail-closed no-start CLI contract is verified, so this topology is refused before launch",
            ));
        }
        if !matches!(metadata.dolt_mode.as_str(), "embedded" | "server") {
            return Err(input(
                ctx,
                "unsupported or ambiguous Beads storage topology",
            ));
        }
        let bytes=self.file(ctx,".beads/config.yaml").await?.ok_or_else(||input(ctx,"Beads requires explicit safe existing config.yaml settings; ADM does not create or edit them"))?;
        let yaml: Yaml = serde_yaml_ng::from_slice(&bytes)
            .map_err(|_| input(ctx, "invalid or duplicate Beads YAML configuration"))?;
        let mut values = BTreeMap::new();
        flatten(ctx, "", &yaml, &mut values)?;
        for (key, value) in [
            ("routing.mode", "explicit"),
            ("routing.default", "."),
            ("dolt.mode", metadata.dolt_mode.as_str()),
        ] {
            if values.get(key).and_then(|v| v.as_str()) != Some(value) {
                return Err(input(
                    ctx,
                    "Beads configuration must explicitly pin its topology and disable automatic project routing",
                ));
            }
        }
        for key in [
            "dolt.auto-start",
            "dolt.auto-push",
            "backup.enabled",
            "import.auto",
            "export.auto",
            "export.git-add",
        ] {
            if values.get(key).and_then(|v| v.as_bool()) != Some(false) {
                return Err(input(
                    ctx,
                    "Beads requires explicit false auto-start/push/backup/import/export/Git-add settings; settings were not rewritten",
                ));
            }
        }
        if values.get("no-hooks").and_then(|v| v.as_bool()) != Some(true) {
            return Err(input(
                ctx,
                "Beads native hooks must be explicitly disabled for this adapter",
            ));
        }
        if metadata.dolt_mode == "server" {
            let host = metadata
                .dolt_server_host
                .filter(|h| !h.trim().is_empty())
                .ok_or_else(|| {
                    input(
                        ctx,
                        "Beads external server requires an explicit prestarted host and port",
                    )
                })?;
            let port = metadata
                .dolt_server_port
                .filter(|p| *p > 0)
                .ok_or_else(|| {
                    input(
                        ctx,
                        "Beads external server requires an explicit prestarted host and port",
                    )
                })?;
            if values.get("dolt.host").and_then(|v| v.as_str()) != Some(host.as_str())
                || values.get("dolt.port").and_then(|v| v.as_u64()) != Some(u64::from(port))
            {
                return Err(input(
                    ctx,
                    "Beads server YAML and metadata endpoint settings must agree explicitly",
                ));
            }
            if let Some(bytes) = self.file(ctx, ".beads/dolt-server.port").await?
                && std::str::from_utf8(&bytes)
                    .ok()
                    .and_then(|s| s.trim().parse::<u16>().ok())
                    != Some(port)
            {
                return Err(input(
                    ctx,
                    "Beads recorded server port conflicts with its explicitly configured endpoint",
                ));
            }
        }
        Ok(())
    }
}
fn flatten(
    ctx: &TrackerContext<'_>,
    prefix: &str,
    value: &Yaml,
    output: &mut BTreeMap<String, Yaml>,
) -> NativeResult<()> {
    let map = value
        .as_mapping()
        .ok_or_else(|| input(ctx, "Beads YAML configuration must be a mapping"))?;
    for (key, value) in map {
        let key = key
            .as_str()
            .ok_or_else(|| input(ctx, "Beads YAML keys must be strings"))?;
        let key = if prefix.is_empty() {
            key.into()
        } else {
            format!("{prefix}.{key}")
        };
        if value.is_mapping() {
            flatten(ctx, &key, value, output)?
        } else if output.insert(key, value.clone()).is_some() {
            return Err(input(
                ctx,
                "ambiguous dotted/nested Beads configuration keys",
            ));
        }
    }
    Ok(())
}
