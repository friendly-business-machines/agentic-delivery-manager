use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use crate::{
    diagnostic::{Diagnostic, Result, fail},
    issues::{TrackerConnection, validate_connection_name},
    model::{Agent, Limits, Skill},
};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema_version: u32,
    name: String,
    agents_dir: Option<String>,
    workflows_dir: Option<String>,
    skills_dir: Option<String>,
    issue_trackers: Option<BTreeMap<String, TrackerConnection>>,
    trigger_defaults: Option<crate::triggers::TriggerDefaults>,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentFile {
    id: String,
    harness: String,
    instructions: Option<String>,
    instructions_file: Option<String>,
    #[serde(default)]
    skills: Vec<String>,
}
#[derive(Debug, Clone)]
pub struct ModuleSource {
    pub path: String,
    pub source: String,
    pub origin: String,
}
#[derive(Debug, Clone)]
pub struct CapturedFactory {
    pub schema_version: u32,
    pub name: String,
    pub issue_trackers: BTreeMap<String, TrackerConnection>,
    pub trigger_defaults: crate::triggers::TriggerDefaults,
    pub agents: BTreeMap<String, Agent>,
    pub skills: BTreeMap<String, Skill>,
    pub sources: BTreeMap<String, String>,
    pub workflow_sources: BTreeMap<String, String>,
    pub modules: BTreeMap<String, ModuleSource>,
}

struct Capture<'a> {
    root: PathBuf,
    sources: BTreeMap<String, String>,
    used: usize,
    limits: &'a Limits,
}
// Normalize actual separators, not characters inside a filename. On Unix a
// literal backslash is distinct from a directory separator.
fn path_key(path: &Path) -> Option<String> {
    path.components()
        .map(|part| part.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()
        .map(|parts| parts.join("/"))
}
impl Capture<'_> {
    fn label(&self, path: &Path) -> String {
        let relative = path.strip_prefix(&self.root).unwrap_or(path);
        // Lossy text is only for diagnostics, never a captured-file identity.
        path_key(relative).unwrap_or_else(|| relative.to_string_lossy().into_owned())
    }
    fn key(&self, path: &Path, base: &Path) -> Result<String> {
        path_key(path.strip_prefix(base).unwrap_or(path))
            .ok_or_else(|| fail(self.label(path), "path", "source paths must be valid UTF-8"))
    }
    fn checked(&self, path: &Path, boundary: &Path) -> Result<PathBuf> {
        let canonical =
            fs::canonicalize(path).map_err(|e| fail(self.label(path), "path", e.to_string()))?;
        if !canonical.starts_with(&self.root) || !canonical.starts_with(boundary) {
            return Err(fail(
                self.label(path),
                "path",
                "target escapes project or skill bundle",
            ));
        }
        Ok(canonical)
    }
    fn bytes(&self, path: &Path, boundary: &Path, max: usize) -> Result<Vec<u8>> {
        let target = self.checked(path, boundary)?;
        let metadata =
            fs::metadata(&target).map_err(|e| fail(self.label(path), "path", e.to_string()))?;
        if !metadata.is_file() {
            return Err(fail(self.label(path), "path", "expected a regular file"));
        }
        if metadata.len() > max as u64 {
            return Err(fail(self.label(path), "size", "input byte limit exceeded"));
        }
        let mut bytes = Vec::new();
        fs::File::open(target)
            .and_then(|file| {
                file.take(max.saturating_add(1) as u64)
                    .read_to_end(&mut bytes)
            })
            .map_err(|e| fail(self.label(path), "read", e.to_string()))?;
        if bytes.len() > max {
            return Err(fail(self.label(path), "size", "input byte limit exceeded"));
        }
        Ok(bytes)
    }
    fn text(&mut self, path: &Path) -> Result<String> {
        let boundary = self.root.clone();
        self.text_with_boundary(path, &boundary)
    }
    fn text_with_boundary(&mut self, path: &Path, boundary: &Path) -> Result<String> {
        let label = self.key(path, &self.root)?;
        // A cached project-contained source can still violate a narrower bundle
        // boundary. Check containment before both cache hits and file reads.
        self.checked(path, boundary)?;
        if let Some(text) = self.sources.get(&label) {
            return Ok(text.clone());
        }
        let bytes = self.bytes(
            path,
            boundary,
            self.limits.source_bytes.saturating_sub(self.used),
        )?;
        let text = String::from_utf8(bytes).map_err(|e| fail(&label, "encoding", e.to_string()))?;
        self.used += text.len();
        self.sources.insert(label, text.clone());
        Ok(text)
    }
    fn files(
        &self,
        dir: &Path,
        boundary: &Path,
        ancestors: &mut BTreeSet<PathBuf>,
    ) -> Result<Vec<PathBuf>> {
        let canonical = self.checked(dir, boundary)?;
        if !ancestors.insert(canonical.clone()) {
            return Err(fail(self.label(dir), "path", "directory cycle detected"));
        }
        let mut result = Vec::new();
        let mut entries = fs::read_dir(dir)
            .map_err(|e| fail(self.label(dir), "directory", e.to_string()))?
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(|e| fail(self.label(dir), "directory", e.to_string()))?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let target = self.checked(&path, boundary)?;
            let meta =
                fs::metadata(target).map_err(|e| fail(self.label(&path), "path", e.to_string()))?;
            if meta.is_dir() {
                result.extend(self.files(&path, boundary, ancestors)?);
            } else if meta.is_file() {
                result.push(path);
            } else {
                return Err(fail(
                    self.label(&path),
                    "path",
                    "special files are unsupported",
                ));
            }
        }
        ancestors.remove(&canonical);
        Ok(result)
    }
    fn skill_roots(&self, dir: &Path, ancestors: &mut BTreeSet<PathBuf>) -> Result<Vec<PathBuf>> {
        let canonical = self.checked(dir, &self.root)?;
        if !ancestors.insert(canonical.clone()) {
            return Err(fail(self.label(dir), "path", "directory cycle detected"));
        }
        let result = if dir
            .join("SKILL.md")
            .try_exists()
            .map_err(|e| fail(self.label(dir), "path", e.to_string()))?
        {
            vec![dir.to_path_buf()]
        } else {
            let mut result = Vec::new();
            let mut entries = fs::read_dir(dir)
                .map_err(|e| fail(self.label(dir), "directory", e.to_string()))?
                .collect::<std::io::Result<Vec<_>>>()
                .map_err(|e| fail(self.label(dir), "directory", e.to_string()))?;
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                let path = entry.path();
                let target = self.checked(&path, &self.root)?;
                if target.is_dir() {
                    result.extend(self.skill_roots(&path, ancestors)?);
                }
            }
            result
        };
        ancestors.remove(&canonical);
        Ok(result)
    }
}
fn not_blank(value: &str, source: &str, field: &str) -> Result<()> {
    if value.trim().is_empty() {
        Err(fail(source, field, "must not be empty"))
    } else {
        Ok(())
    }
}
fn yaml(text: &str, source: &str) -> Result<serde_yaml_ng::Value> {
    serde_yaml_ng::from_str(text).map_err(|e| {
        let mut d = Diagnostic::new(source, "yaml", e.to_string());
        if let Some(at) = e.location() {
            d.line = Some(at.line());
            d.column = Some(at.column());
        }
        d.into()
    })
}
fn directory(
    ctx: &Capture<'_>,
    base: &Path,
    configured: Option<&str>,
    default: &str,
    required: bool,
) -> Result<Option<PathBuf>> {
    let value = configured.unwrap_or(default);
    not_blank(value, ".adm/project.toml", default)?;
    if Path::new(value).is_absolute() {
        return Err(fail(
            ".adm/project.toml",
            default,
            "absolute paths are unsupported",
        ));
    }
    let dir = base.join(value);
    if !dir
        .try_exists()
        .map_err(|e| fail(ctx.label(&dir), "path", e.to_string()))?
    {
        if required || configured.is_some() {
            return Err(fail(
                ctx.label(&dir),
                "path",
                "required directory is missing",
            ));
        }
        return Ok(None);
    }
    let target = ctx.checked(&dir, &ctx.root)?;
    if !target.is_dir() {
        return Err(fail(ctx.label(&dir), "path", "expected a directory"));
    }
    Ok(Some(dir))
}
fn skill_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn capture_factory(project: &Path, limits: &Limits) -> Result<CapturedFactory> {
    if limits.source_bytes == 0
        || limits.skill_bytes == 0
        || limits.result_bytes == 0
        || limits.execution_time.is_zero()
        || limits.recursion == 0
        || limits.nodes == 0
        || limits.routes == 0
        || limits.suspensions == 0
        || limits.value_depth == 0
    {
        return Err(fail(
            "factory",
            "limits",
            "all host limits must be positive",
        ));
    }
    let root = fs::canonicalize(project)
        .map_err(|e| fail(project.to_string_lossy(), "project", e.to_string()))?;
    let base = root.join(".adm");
    let mut ctx = Capture {
        root,
        sources: BTreeMap::new(),
        used: 0,
        limits,
    };
    let manifest_path = base.join("project.toml");
    let text = ctx.text(&manifest_path)?;
    let manifest: Manifest = toml::from_str(&text).map_err(|e: toml::de::Error| {
        // Keep location information without echoing a source line that may contain
        // an accidentally supplied inline credential in an invalid setting.
        let mut d = Diagnostic::new(".adm/project.toml", "manifest", e.message());
        if let Some(span) = e.span() {
            d = d.at_offset(&text, span.start);
        }
        crate::diagnostic::Diagnostics::from(d)
    })?;
    if !matches!(manifest.schema_version, 1..=3) {
        return Err(fail(
            ".adm/project.toml",
            "schema_version",
            "only integer versions 1, 2 and 3 are supported",
        ));
    }
    if manifest.schema_version == 1 && manifest.issue_trackers.is_some() {
        return Err(fail(
            ".adm/project.toml",
            "issue_trackers",
            "tracker connections require schema_version = 2",
        ));
    }
    if manifest.schema_version < 3 && manifest.trigger_defaults.is_some() {
        return Err(fail(
            ".adm/project.toml",
            "trigger_defaults",
            "trigger defaults require schema_version = 3",
        ));
    }
    let trigger_defaults = manifest.trigger_defaults.unwrap_or_default();
    let issue_trackers = manifest.issue_trackers.unwrap_or_default();
    for (name, connection) in &issue_trackers {
        validate_connection_name(name)
            .and_then(|()| connection.validate())
            .map_err(|message| {
                fail(
                    ".adm/project.toml",
                    format!("issue_trackers.{name}"),
                    message,
                )
            })?;
    }
    not_blank(&manifest.name, ".adm/project.toml", "name")?;
    let agent_root = directory(&ctx, &base, manifest.agents_dir.as_deref(), "agents", false)?;
    let workflow_root = directory(
        &ctx,
        &base,
        manifest.workflows_dir.as_deref(),
        "workflows",
        true,
    )?
    .unwrap();
    let skill_root = directory(&ctx, &base, manifest.skills_dir.as_deref(), "skills", false)?;
    let mut agents = BTreeMap::new();
    if let Some(dir) = agent_root {
        for file in ctx.files(&dir, &ctx.root, &mut BTreeSet::new())? {
            if !matches!(
                file.extension().and_then(|s| s.to_str()),
                Some("yaml" | "yml")
            ) {
                continue;
            }
            let source = ctx.key(&file, &ctx.root)?;
            let value = yaml(&ctx.text(&file)?, &source)?;
            let raw: AgentFile = serde_yaml_ng::from_value(value)
                .map_err(|e| fail(&source, "agent", e.to_string()))?;
            not_blank(&raw.id, &source, "id")?;
            not_blank(&raw.harness, &source, "harness")?;
            let instructions = match (raw.instructions, raw.instructions_file) {
                (Some(text), None) => text,
                (None, Some(path)) => {
                    if Path::new(&path).is_absolute() {
                        return Err(fail(
                            &source,
                            "instructions_file",
                            "absolute paths are unsupported",
                        ));
                    }
                    ctx.text(&file.parent().unwrap().join(path))?
                }
                _ => {
                    return Err(fail(
                        &source,
                        "instructions",
                        "provide exactly one of instructions or instructions_file",
                    ));
                }
            };
            not_blank(&instructions, &source, "instructions")?;
            let id = raw.id.clone();
            if let Some(previous) = agents.insert(
                id.clone(),
                Agent {
                    id: raw.id,
                    harness: raw.harness,
                    instructions,
                    skills: raw.skills,
                    source: source.clone(),
                },
            ) {
                return Err(fail(
                    &source,
                    "id",
                    format!("duplicate agent {id}; first defined in {}", previous.source),
                ));
            }
        }
    }
    let mut catalog = BTreeMap::new();
    if let Some(dir) = skill_root {
        for bundle in ctx.skill_roots(&dir, &mut BTreeSet::new())? {
            let file = bundle.join("SKILL.md");
            let source = ctx.key(&file, &ctx.root)?;
            let boundary = ctx.checked(&bundle, &ctx.root)?;
            let text = ctx
                .text_with_boundary(&file, &boundary)?
                .replace("\r\n", "\n");
            let (front, body) = text
                .strip_prefix("---\n")
                .and_then(|s| s.split_once("\n---\n"))
                .ok_or_else(|| {
                    fail(
                        &source,
                        "frontmatter",
                        "expected delimited YAML frontmatter",
                    )
                })?;
            let metadata = serde_json::to_value(yaml(front, &source)?)
                .map_err(|e| fail(&source, "frontmatter", e.to_string()))?;
            let name = metadata
                .get("name")
                .and_then(|v| v.as_str())
                .ok_or_else(|| fail(&source, "name", "skill name must be a string"))?
                .to_owned();
            if !skill_name(&name) {
                return Err(fail(&source, "name", "invalid Agent Skills name"));
            }
            let description = metadata
                .get("description")
                .and_then(|v| v.as_str())
                .ok_or_else(|| fail(&source, "description", "description must be a string"))?
                .to_owned();
            not_blank(&description, &source, "description")?;
            not_blank(body, &source, "instructions")?;
            let skill = Skill {
                name: name.clone(),
                description,
                instructions: body.to_owned(),
                metadata,
                source: source.clone(),
                files: BTreeMap::new(),
            };
            if let Some((previous, _)) = catalog.insert(name.clone(), (skill, bundle)) {
                return Err(fail(
                    &source,
                    "name",
                    format!(
                        "duplicate skill {name}; first defined in {}",
                        previous.source
                    ),
                ));
            }
        }
    }
    let mut selected = BTreeSet::new();
    for agent in agents.values() {
        let mut seen = BTreeSet::new();
        for name in &agent.skills {
            if !seen.insert(name) {
                return Err(fail(
                    &agent.source,
                    "skills",
                    format!("duplicate skill reference {name}"),
                ));
            }
            if !catalog.contains_key(name) {
                return Err(fail(
                    &agent.source,
                    "skills",
                    format!("unknown skill {name}"),
                ));
            }
            selected.insert(name.clone());
        }
    }
    let mut skills = BTreeMap::new();
    let mut skill_used = 0;
    for name in selected {
        let (mut skill, bundle) = catalog.remove(&name).unwrap();
        let boundary = ctx.checked(&bundle, &ctx.root)?;
        for file in ctx.files(&bundle, &boundary, &mut BTreeSet::new())? {
            let relative = ctx.key(&file, &bundle)?;
            let bytes = ctx.bytes(
                &file,
                &boundary,
                limits.skill_bytes.saturating_sub(skill_used),
            )?;
            skill_used += bytes.len();
            skill.files.insert(relative, bytes);
        }
        skills.insert(name, skill);
    }
    let helper_root = workflow_root.join("lib");
    let mut workflow_sources = BTreeMap::new();
    let mut modules = BTreeMap::new();
    let mut defined_modules = BTreeSet::new();
    for file in ctx.files(&workflow_root, &ctx.root, &mut BTreeSet::new())? {
        if file.extension().and_then(|s| s.to_str()) != Some("py") {
            continue;
        }
        let source = ctx.key(&file, &ctx.root)?;
        if let Ok(relative) = file.strip_prefix(&helper_root) {
            let parts: Vec<_> = relative
                .with_extension("")
                .components()
                .map(|p| {
                    p.as_os_str()
                        .to_str()
                        .expect("source key checked UTF-8")
                        .to_owned()
                })
                .collect();
            if parts.iter().any(|p| !valid_module_part(p)) {
                return Err(fail(
                    &source,
                    "module",
                    "helper path is not a Python module name",
                ));
            }
            let is_package = parts.last().is_some_and(|s| s == "__init__");
            let names = &parts[..parts.len() - usize::from(is_package)];
            for depth in 0..=names.len() {
                let module = if depth == 0 {
                    "lib".to_owned()
                } else {
                    format!("lib.{}", names[..depth].join("."))
                };
                if depth == names.len() && !is_package {
                    break;
                }
                let path = format!("/{}/__init__.py", module.replace('.', "/"));
                if modules
                    .get(&module)
                    .is_some_and(|m: &ModuleSource| m.path != path)
                {
                    return Err(fail(
                        &source,
                        "module",
                        format!("duplicate module/package identity {module}"),
                    ));
                }
                modules.entry(module).or_insert(ModuleSource {
                    path,
                    source: String::new(),
                    origin: source.clone(),
                });
            }
            let module = if names.is_empty() {
                "lib".into()
            } else {
                format!("lib.{}", names.join("."))
            };
            let path = format!("/lib/{}", ctx.key(&file, &helper_root)?);
            let content = ctx.text(&file)?;
            if !defined_modules.insert(module.clone())
                || modules.get(&module).is_some_and(|m| m.path != path)
            {
                return Err(fail(
                    &source,
                    "module",
                    format!("duplicate module identity {module}"),
                ));
            }
            modules.insert(
                module,
                ModuleSource {
                    path,
                    source: content,
                    origin: source.clone(),
                },
            );
        } else if file.file_name().and_then(|s| s.to_str()) != Some("__init__.py") {
            if file.file_stem().and_then(|s| s.to_str()) == Some("adm") {
                return Err(fail(
                    &source,
                    "module",
                    "adm is reserved for the declaration API",
                ));
            }
            workflow_sources.insert(source, ctx.text(&file)?);
        }
    }
    if workflow_sources.is_empty() {
        return Err(fail(
            ctx.label(&workflow_root),
            "workflows",
            "at least one Python workflow is required",
        ));
    }
    Ok(CapturedFactory {
        schema_version: manifest.schema_version,
        name: manifest.name,
        issue_trackers,
        trigger_defaults,
        agents,
        skills,
        sources: ctx.sources,
        workflow_sources,
        modules,
    })
}
fn valid_module_part(value: &str) -> bool {
    let mut chars = value.chars();
    chars.next().is_some_and(|c| c == '_' || c.is_alphabetic())
        && chars.all(|c| c == '_' || c.is_alphanumeric())
}
