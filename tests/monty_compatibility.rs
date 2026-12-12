//! Compatibility gate against the exact released Monty dependency.
//!
//! These tests exercise the interpreter API, not the future factory loader.
//! No snapshot restoration or host delivery capability is supplied.
use std::{collections::BTreeMap, time::Duration};

use monty::{MontyRun, RunProgress};
use monty_types::{
    CompileOptions, ExtFunctionResult, ModuleFile, MontyObject, OsFunctionCall, PrintWriter,
    ResourceLimits, ResourceTracker,
};

type Modules<'a> = BTreeMap<&'a str, (&'a str, &'a str)>;

fn evaluate(code: &str, modules: &Modules<'_>) -> Result<MontyObject, String> {
    let runner = MontyRun::new(
        code.into(),
        "compatibility.py",
        vec![],
        CompileOptions::default(),
    )
    .map_err(|e| e.to_string())?;
    let limits = ResourceLimits {
        max_feed_duration: Some(Duration::from_millis(100)),
        max_recursion_depth: 32,
        ..ResourceLimits::default()
    };
    let mut progress = runner
        .start(vec![], ResourceTracker::new(limits), PrintWriter::Disabled)
        .map_err(|e| e.to_string())?;
    for _ in 0..32 {
        progress = match progress {
            RunProgress::Complete(value) => return Ok(value),
            RunProgress::OsCall(call) => {
                let OsFunctionCall::Import(import) = &call.function_call else {
                    return Err("non-import host operation is unavailable".into());
                };
                let Some((path, source)) = modules.get(import.module.as_str()) else {
                    return Err(format!("module unavailable: {}", import.module));
                };
                call.resume(
                    ExtFunctionResult::ModuleFile(ModuleFile {
                        path: (*path).into(),
                        source: (*source).into(),
                    }),
                    PrintWriter::Disabled,
                )
                .map_err(|e| e.to_string())?
            }
            _ => return Err("live host or asynchronous continuation is unavailable".into()),
        };
    }
    Err("suspension budget exceeded".into())
}

fn declaration(code: &str) -> Result<MontyObject, String> {
    let value = evaluate(code, &Modules::new())?;
    if value.as_ref().type_name() != "dict" {
        return Err("a completed inert workflow declaration is required".into());
    }
    Ok(value)
}

#[test]
fn final_expression_is_a_host_value() {
    let value = evaluate(
        "def twice(n):\n    return n * 2\ntwice(21)",
        &Modules::new(),
    )
    .unwrap();
    assert_eq!(value.as_ref().as_int(), Some(42));
}

#[test]
fn supplied_declaration_module_builds_inert_data() {
    let modules = Modules::from([(
        "adm",
        (
            "/adm.py",
            "def workflow(name):\n    return {'id': name, 'nodes': []}\n",
        ),
    )]);
    let value = evaluate("from adm import workflow\nworkflow('delivery')", &modules).unwrap();
    assert_eq!(
        value,
        MontyObject::dict([
            (MontyObject::string("id"), MontyObject::string("delivery")),
            (MontyObject::string("nodes"), MontyObject::list([])),
        ])
    );
}

#[test]
fn supplied_package_helpers_are_importable_without_host_files() {
    let modules = Modules::from([
        ("lib", ("/lib/__init__.py", "")),
        (
            "lib.helpers",
            ("/lib/helpers.py", "def label():\n    return 'delivery'\n"),
        ),
    ]);
    let value = evaluate("from lib.helpers import label\n{'id': label()}", &modules).unwrap();
    assert_eq!(
        value,
        MontyObject::dict([(MontyObject::string("id"), MontyObject::string("delivery"))])
    );
}

#[test]
fn uncompleted_functions_and_coroutines_are_not_declarations() {
    for code in [
        "def build():\n    return {'id': 'delivery'}\nbuild",
        "async def build():\n    return {'id': 'delivery'}\nbuild()",
    ] {
        assert!(declaration(code).is_err(), "accepted live result: {code}");
    }
}

#[test]
fn host_operations_are_not_serviced() {
    assert!(evaluate("open('not-a-host-file').read()", &Modules::new()).is_err());
    assert!(evaluate("missing_delivery_callback()", &Modules::new()).is_err());
    assert!(evaluate("import unavailable_module", &Modules::new()).is_err());
}

#[test]
fn normal_interpreter_loop_obeys_its_time_budget() {
    let error = evaluate("while True:\n    pass", &Modules::new()).unwrap_err();
    assert!(error.contains("time limit"), "unexpected error: {error}");
}
