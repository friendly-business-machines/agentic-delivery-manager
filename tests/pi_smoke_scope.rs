#![cfg(target_os = "linux")]
#[allow(dead_code)]
#[path = "../examples/support/docker_smoke_scope.rs"]
mod scope;
#[test]
fn smoke_scope_inventory_never_treats_extra_or_replaced_descendants_as_idle() {
    assert!(scope::local_idle_shape(&[(101, 100, "pi".into())], 100));
    for rows in [
        vec![],
        vec![(101, 100, "pi".into()), (102, 101, "bash".into())],
        vec![(101, 999, "pi".into())],
        vec![(100, 100, "pi".into())],
        vec![(101, 100, "other".into())],
    ] {
        assert!(!scope::local_idle_shape(&rows, 100));
    }
}
#[test]
fn smoke_scope_cannot_be_constructed_outside_the_explicit_guarded_namespace() {
    assert!(scope::DockerScope::new(std::env::temp_dir(), "invalid-container-id".into()).is_err());
}
