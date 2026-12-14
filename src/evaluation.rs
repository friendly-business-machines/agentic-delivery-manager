use std::collections::{BTreeMap, BTreeSet};

use monty::{MontyRun, RunProgress};
use monty_types::{
    CompileOptions, DateTimeSource, ExtFunctionResult, ModuleFile, ObjectRef, OsFunctionCall,
    OsPolicy, PrintWriter, RandomStart, ResourceLimits, ResourceTracker, SleepMode,
};
use ruff_python_ast::{
    Expr, Stmt,
    visitor::{self, Visitor},
};
use ruff_text_size::Ranged;
use serde_json::Value;

use crate::{
    diagnostic::{Diagnostic, Diagnostics, Result, fail},
    model::{Limits, Workflow},
    sources::ModuleSource,
};

pub const DECLARATION_API: &str = include_str!("declaration_api.py");
pub const DECLARATION_API_V3: &str = include_str!("declaration_api_v3.py");
pub fn declaration_api(version: u32) -> &'static str {
    if version == 3 {
        DECLARATION_API_V3
    } else {
        DECLARATION_API
    }
}

struct Policy<'a> {
    source: &'a str,
    text: &'a str,
    allowed: &'a BTreeSet<String>,
    package: Option<String>,
    errors: Vec<Diagnostic>,
    depth: usize,
    max_depth: usize,
    version: u32,
}
impl Policy<'_> {
    fn error(&mut self, offset: usize, message: impl Into<String>) {
        if self.errors.len() < 20 {
            self.errors
                .push(Diagnostic::new(self.source, "python", message).at_offset(self.text, offset));
        }
    }
    fn import(&mut self, name: &str, offset: usize) {
        if !self.allowed.contains(name) {
            self.error(
                offset,
                format!(
                    "module {name:?} is unavailable; only adm and captured lib modules are allowed"
                ),
            );
        }
    }
}
impl<'a> Visitor<'a> for Policy<'_> {
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if self.depth >= self.max_depth {
            self.error(
                stmt.start().to_usize(),
                "definition syntax nesting limit exceeded",
            );
            return;
        }
        match stmt {
            Stmt::Import(s) => {
                for alias in &s.names {
                    self.import(alias.name.as_str(), s.start().to_usize());
                }
            }
            Stmt::ImportFrom(s) => {
                let module = s.module.as_ref().map(|m| m.as_str()).unwrap_or("");
                if s.level == 0 {
                    self.import(module, s.start().to_usize());
                    if self.version < 3
                        && module == "adm"
                        && s.names.iter().any(|alias| {
                            matches!(
                                alias.name.as_str(),
                                "manual_trigger"
                                    | "issue_trigger"
                                    | "starting_issue"
                                    | "and_"
                                    | "or_"
                                    | "match_all"
                            )
                        })
                    {
                        self.error(
                            s.start().to_usize(),
                            "workflow starting-trigger declarations require schema_version = 3",
                        );
                    }
                } else if let Some(package) = &self.package {
                    let mut parts: Vec<_> = package.split('.').collect();
                    if s.level as usize > parts.len() {
                        self.error(
                            s.start().to_usize(),
                            "relative import escapes helper namespace",
                        );
                    } else {
                        parts.truncate(parts.len() + 1 - s.level as usize);
                        let name = if module.is_empty() {
                            parts.join(".")
                        } else {
                            format!("{}.{}", parts.join("."), module)
                        };
                        self.import(&name, s.start().to_usize());
                    }
                } else {
                    self.error(
                        s.start().to_usize(),
                        "relative imports require a helper package",
                    );
                }
            }
            Stmt::ClassDef(s) => self.error(
                s.start().to_usize(),
                "class definitions are outside the data-only declaration API",
            ),
            Stmt::FunctionDef(s) if s.is_async => self.error(
                s.start().to_usize(),
                "async functions are not part of the declaration API",
            ),
            _ => {}
        }
        self.depth += 1;
        visitor::walk_stmt(self, stmt);
        self.depth -= 1;
    }
    fn visit_expr(&mut self, expr: &'a Expr) {
        if self.depth >= self.max_depth {
            self.error(
                expr.start().to_usize(),
                "definition syntax nesting limit exceeded",
            );
            return;
        }
        match expr {
            Expr::Name(n)
                if matches!(
                    n.id.as_str(),
                    "eval"
                        | "exec"
                        | "__import__"
                        | "globals"
                        | "locals"
                        | "vars"
                        | "type"
                        | "getattr"
                        | "setattr"
                        | "delattr"
                ) =>
            {
                self.error(
                    n.start().to_usize(),
                    "dynamic code, imports, and reflective namespace access are unavailable",
                )
            }
            Expr::Attribute(a) if a.attr.as_str().starts_with("__") => self.error(
                a.start().to_usize(),
                "reflective dunder attribute access is unavailable",
            ),
            Expr::Await(_) | Expr::Yield(_) | Expr::YieldFrom(_) => self.error(
                expr.start().to_usize(),
                "live async/generator declarations are unavailable",
            ),
            _ => {}
        }
        self.depth += 1;
        visitor::walk_expr(self, expr);
        self.depth -= 1;
    }
}
fn check_source(
    source: &str,
    code: &str,
    modules: &BTreeMap<String, ModuleSource>,
    package: Option<String>,
    limits: &Limits,
    version: u32,
) -> Result<()> {
    if code.len() > limits.source_bytes || !monty::source_within_nesting_bound(code, 0) {
        return Err(fail(
            source,
            "python",
            "source size or nesting limit exceeded",
        ));
    }
    let parsed = ruff_python_parser::parse_module(code).map_err(|e| {
        Diagnostics::from(
            Diagnostic::new(source, "python", e.to_string())
                .at_offset(code, e.location.start().to_usize()),
        )
    })?;
    let mut allowed: BTreeSet<_> = modules.keys().cloned().collect();
    allowed.insert("adm".into());
    let mut policy = Policy {
        source,
        text: code,
        allowed: &allowed,
        package,
        errors: vec![],
        depth: 0,
        max_depth: limits.value_depth,
        version,
    };
    for stmt in &parsed.syntax().body {
        policy.visit_stmt(stmt);
    }
    if policy.errors.is_empty() {
        Ok(())
    } else {
        Err(Diagnostics(policy.errors))
    }
}

/// Evaluate a declaration with no host delivery actions and no retained VM.
/// Interpreter memory is deliberately uncapped; all installed limits are real.
pub fn evaluate(
    source: &str,
    code: &str,
    modules: &BTreeMap<String, ModuleSource>,
    limits: &Limits,
) -> Result<Workflow> {
    evaluate_versioned(source, code, modules, limits, 2)
}

pub fn evaluate_versioned(
    source: &str,
    code: &str,
    modules: &BTreeMap<String, ModuleSource>,
    limits: &Limits,
    version: u32,
) -> Result<Workflow> {
    if !matches!(version, 1..=3) {
        return Err(fail(
            source,
            "schema_version",
            "unsupported declaration API version",
        ));
    }
    if modules.contains_key("adm") {
        return Err(fail(source, "imports", "adm is reserved"));
    }
    if limits.execution_time.is_zero()
        || limits.recursion == 0
        || limits.source_bytes == 0
        || limits.result_bytes == 0
        || limits.suspensions == 0
        || limits.value_depth == 0
    {
        return Err(fail(source, "limits", "host limits must be positive"));
    }
    let total = modules
        .values()
        .try_fold(code.len(), |sum, m| sum.checked_add(m.source.len()))
        .ok_or_else(|| fail(source, "size", "source size overflow"))?;
    if total > limits.source_bytes {
        return Err(fail(source, "size", "source byte limit exceeded"));
    }
    check_source(source, code, modules, None, limits, version)?;
    for (name, module) in modules {
        let package = if module.path.ends_with("/__init__.py") {
            Some(name.clone())
        } else {
            name.rsplit_once('.').map(|(p, _)| p.to_owned())
        };
        check_source(
            &module.origin,
            &module.source,
            modules,
            package,
            limits,
            version,
        )?;
    }
    let options = CompileOptions::default();
    let runner = MontyRun::new(code.into(), source, vec![], options)
        .map_err(|e| fail(source, "python", e.to_string()))?
        .with_os_policy(OsPolicy {
            datetime: DateTimeSource::CallHost,
            sleep: SleepMode::CallHost,
            random_start: RandomStart::CallHost,
            ..OsPolicy::default()
        });
    let tracker = ResourceTracker::new(ResourceLimits {
        max_feed_duration: Some(limits.execution_time),
        max_turn_duration: Some(limits.execution_time),
        max_recursion_depth: limits.recursion,
        max_suspensions: limits.suspensions,
        ..ResourceLimits::default()
    });
    let mut progress = runner
        .start(vec![], tracker, PrintWriter::Disabled)
        .map_err(|e| fail(source, "python", e.to_string()))?;
    for used in 0..=limits.suspensions {
        progress = match progress {
            RunProgress::Complete(value) => {
                let mut remaining = limits.result_bytes;
                let value = convert(value.as_ref(), 0, &mut remaining, limits, source)?;
                // Account for JSON punctuation/escaping as well as data payload.
                let mut sink = BoundedSink {
                    remaining: limits.result_bytes,
                };
                serde_json::to_writer(&mut sink, &value)
                    .map_err(|e| fail(source, "result", e.to_string()))?;
                return serde_json::from_value(value)
                    .map_err(|e| fail(source, "workflow", e.to_string()));
            }
            RunProgress::OsCall(call) => {
                if used >= limits.suspensions {
                    return Err(fail(source, "python", "import/suspension budget exceeded"));
                }
                let OsFunctionCall::Import(import) = &call.function_call else {
                    return Err(fail(
                        source,
                        "capability",
                        format!(
                            "host operation {} is unavailable",
                            call.function_call.name()
                        ),
                    ));
                };
                let module = if import.module == "adm" {
                    ModuleSource {
                        path: "/adm.py".into(),
                        source: declaration_api(version).into(),
                        origin: "<adm>".into(),
                    }
                } else {
                    modules.get(&import.module).cloned().ok_or_else(|| {
                        fail(
                            source,
                            "imports",
                            format!("module {} is unavailable", import.module),
                        )
                    })?
                };
                call.resume(
                    ExtFunctionResult::ModuleFile(ModuleFile {
                        path: module.path,
                        source: module.source,
                    }),
                    PrintWriter::Disabled,
                )
                .map_err(|e| fail(source, "python", e.to_string()))?
            }
            _ => {
                return Err(fail(
                    source,
                    "capability",
                    "live host calls, unresolved names, and asynchronous continuations are unavailable",
                ));
            }
        };
    }
    Err(fail(source, "python", "import/suspension budget exceeded"))
}
fn convert(
    value: ObjectRef<'_>,
    depth: usize,
    remaining: &mut usize,
    limits: &Limits,
    source: &str,
) -> Result<Value> {
    if depth >= limits.value_depth || *remaining == 0 {
        return Err(fail(
            source,
            "result",
            "declaration depth/size limit exceeded",
        ));
    }
    *remaining -= 1;
    let charge = |remaining: &mut usize, n: usize| -> Result<()> {
        *remaining = remaining
            .checked_sub(n)
            .ok_or_else(|| fail(source, "result", "declaration size limit exceeded"))?;
        Ok(())
    };
    match value.type_name() {
        "NoneType" => Ok(Value::Null),
        "bool" => value
            .as_bool()
            .map(Value::Bool)
            .ok_or_else(|| fail(source, "result", "expected a plain boolean")),
        "int" => value
            .as_int()
            .map(|v| Value::Number(v.into()))
            .ok_or_else(|| fail(source, "result", "integer is outside signed 64-bit range")),
        "str" => {
            let s = value
                .as_str()
                .ok_or_else(|| fail(source, "result", "expected a plain string"))?;
            charge(remaining, s.len())?;
            Ok(Value::String(s.into()))
        }
        "list" => {
            let items = value
                .items()
                .ok_or_else(|| fail(source, "result", "expected a plain list"))?;
            charge(remaining, items.len())?;
            let mut result = Vec::with_capacity(items.len());
            for item in items {
                result.push(convert(item, depth + 1, remaining, limits, source)?);
            }
            Ok(Value::Array(result))
        }
        "dict" => {
            let pairs = value
                .pairs()
                .ok_or_else(|| fail(source, "result", "expected a plain dictionary"))?;
            charge(remaining, pairs.len())?;
            let mut result = serde_json::Map::new();
            for (key, item) in pairs {
                let key = key
                    .as_str()
                    .ok_or_else(|| fail(source, "result", "declaration keys must be strings"))?;
                charge(remaining, key.len())?;
                if result
                    .insert(
                        key.into(),
                        convert(item, depth + 1, remaining, limits, source)?,
                    )
                    .is_some()
                {
                    return Err(fail(source, "result", "duplicate declaration field"));
                }
            }
            Ok(Value::Object(result))
        }
        other => Err(fail(
            source,
            "result",
            format!("{other} is not inert declaration data"),
        )),
    }
}
struct BoundedSink {
    remaining: usize,
}
impl std::io::Write for BoundedSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.remaining = self
            .remaining
            .checked_sub(buf.len())
            .ok_or_else(|| std::io::Error::other("serialized result byte limit exceeded"))?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
