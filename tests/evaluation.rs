use agentic_delivery_manager::{
    evaluation::evaluate,
    model::{Limits, Node},
    sources::ModuleSource,
};
use std::{collections::BTreeMap, time::Duration};

const SIMPLE: &str = "from adm import workflow, terminal\nworkflow('simple', 'done', [terminal('done', 'Finished', 'succeeded')], [])";
#[test]
fn direct_embedding_returns_owned_graph_and_independent_loads() {
    let first = evaluate("one.py", SIMPLE, &BTreeMap::new(), &Limits::default()).unwrap();
    assert_eq!(first.id, "simple");
    assert!(matches!(first.nodes[0], Node::Terminal { .. }));
    let second = evaluate(
        "two.py",
        &SIMPLE.replace("simple", "second"),
        &BTreeMap::new(),
        &Limits::default(),
    )
    .unwrap();
    assert_eq!(first.id, "simple");
    assert_eq!(second.id, "second");
}
#[test]
fn supplied_helpers_and_ordinary_functions_work() {
    let modules = BTreeMap::from([
        (
            "lib".into(),
            ModuleSource {
                path: "/lib/__init__.py".into(),
                source: "".into(),
                origin: "lib/__init__.py".into(),
            },
        ),
        (
            "lib.helpers".into(),
            ModuleSource {
                path: "/lib/helpers.py".into(),
                source: "def identity(x):\n    return x\n".into(),
                origin: "lib/helpers.py".into(),
            },
        ),
    ]);
    let code = format!(
        "from lib.helpers import identity\n{}",
        SIMPLE.replace("'simple'", "identity('simple')")
    );
    assert_eq!(
        evaluate("a.py", &code, &modules, &Limits::default())
            .unwrap()
            .id,
        "simple"
    );
}
#[test]
fn syntax_diagnostics_have_source_and_location() {
    let err = evaluate("broken.py", "def x(:", &BTreeMap::new(), &Limits::default()).unwrap_err();
    assert_eq!(err.0[0].source, "broken.py");
    assert!(err.0[0].line.is_some());
}
#[test]
fn capabilities_and_dynamic_code_fail_closed() {
    for source in [
        "import os",
        "import random",
        "import time",
        "import socket",
        "import math",
        "import missing",
        "open('no-host-file')",
        "missing_callback()",
        "eval('1')",
        "exec('pass')",
        "async def x():\n    return 1\nx()",
        "class Data:\n    pass\nData()",
    ] {
        assert!(
            evaluate("denied.py", source, &BTreeMap::new(), &Limits::default()).is_err(),
            "accepted {source}"
        );
    }
}
#[test]
fn module_sources_get_the_same_capability_checks() {
    let modules = BTreeMap::from([(
        "lib".into(),
        ModuleSource {
            path: "/lib/__init__.py".into(),
            source: "import os".into(),
            origin: ".adm/workflows/lib/__init__.py".into(),
        },
    )]);
    let err = evaluate("main.py", "import lib", &modules, &Limits::default()).unwrap_err();
    assert_eq!(err.0[0].source, ".adm/workflows/lib/__init__.py");
}
#[test]
fn time_recursion_source_and_result_limits_are_real() {
    let limits = Limits {
        execution_time: Duration::from_millis(20),
        ..Limits::default()
    };
    let err = evaluate(
        "loop.py",
        "while True:\n    pass",
        &BTreeMap::new(),
        &limits,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("time limit"), "{err}");
    let limits = Limits {
        recursion: 8,
        ..Limits::default()
    };
    assert!(
        evaluate(
            "recur.py",
            "def f():\n    return f()\nf()",
            &BTreeMap::new(),
            &limits
        )
        .unwrap_err()
        .to_string()
        .contains("recursion")
    );
    let limits = Limits {
        source_bytes: 2,
        ..Limits::default()
    };
    assert!(evaluate("source.py", SIMPLE, &BTreeMap::new(), &limits).is_err());
    let limits = Limits {
        result_bytes: 8,
        ..Limits::default()
    };
    assert!(evaluate("result.py", SIMPLE, &BTreeMap::new(), &limits).is_err());
}
#[test]
fn nondata_cyclic_and_malformed_results_are_rejected() {
    for source in [
        "None",
        "42",
        "def f():\n    return 1\nf",
        "d = {}\nd['self'] = d\nd",
        "{'id': 'missing-fields'}",
    ] {
        assert!(
            evaluate("bad.py", source, &BTreeMap::new(), &Limits::default()).is_err(),
            "accepted {source}"
        );
    }
}
#[test]
fn repeated_declarations_survive_evaluation_for_validation() {
    let code = "from adm import workflow, terminal\nn = terminal('same', 'x', 'succeeded')\nworkflow('duplicate', 'same', [n, n], [])";
    assert_eq!(
        evaluate("dup.py", code, &BTreeMap::new(), &Limits::default())
            .unwrap()
            .nodes
            .len(),
        2
    );
}
#[test]
fn imports_have_a_separate_suspension_budget() {
    let modules = BTreeMap::from([(
        "lib".into(),
        ModuleSource {
            path: "/lib/__init__.py".into(),
            source: "".into(),
            origin: "lib/__init__.py".into(),
        },
    )]);
    let limits = Limits {
        suspensions: 1,
        ..Limits::default()
    };
    let error = evaluate(
        "budget.py",
        &format!("import lib\n{SIMPLE}"),
        &modules,
        &limits,
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("suspension budget"), "{error}");
    let defaults = Limits::default();
    assert_eq!(defaults.execution_time, Duration::from_secs(2));
    assert_eq!(defaults.recursion, 64);
    assert_eq!(defaults.source_bytes, 2 * 1024 * 1024);
    assert_eq!(defaults.result_bytes, 10 * 1024 * 1024);
}

#[test]
fn diagnostic_printing_is_disabled_and_does_not_replace_the_result() {
    let code = format!("print('not a validation success message')\n{SIMPLE}");
    assert_eq!(
        evaluate("prints.py", &code, &BTreeMap::new(), &Limits::default())
            .unwrap()
            .id,
        "simple"
    );
}
