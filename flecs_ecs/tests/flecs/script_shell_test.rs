use crate::common_test::*;

#[test]
fn script_shell_runs_commands_in_session_scope() {
    let world = World::new();
    let parent = world.entity_named("parent");
    world.entity_named("child").child_of(parent);
    let session = world.script_shell_session();

    let result = world.run_script_shell(session, "cd parent; ls");
    assert!(result.errors.is_empty(), "{result:?}");
    assert_eq!(result.results.len(), 2);
    assert!(result.results[1].as_ref().unwrap().contains("child"));

    // The scope is kept in the session.
    let result = world.run_script_shell(session, "ls");
    assert!(result.results[0].as_ref().unwrap().contains("child"));
}

#[test]
fn script_shell_reports_errors() {
    let world = World::new();
    let session = world.script_shell_session();
    let result = world.run_script_shell(session, "no_such_command; ls");
    assert_eq!(result.results, [None], "stops at the first error");
    assert!(result.errors[0].contains("no_such_command"), "{result:?}");

    let not_a_session = world.entity();
    let result = world.run_script_shell(not_a_session, "ls");
    assert!(result.results.is_empty());
    assert!(result.errors[0].contains("session"), "{result:?}");
}

#[test]
fn script_shell_resources() {
    let world = World::new();
    let session = world.script_shell_session();
    assert!(world.running_script_shell_session().is_none());

    let resource = world
        .create_script_shell_resource(session, Some("text/plain"), b"hello")
        .expect("created");
    assert!(!resource.name.is_empty());
    assert_eq!(resource.content_type.as_deref(), Some("text/plain"));

    let (data, content_type) = world
        .read_script_shell_resource(session, &resource.name)
        .expect("read back");
    assert_eq!(data, b"hello");
    assert_eq!(content_type.as_deref(), Some("text/plain"));

    assert!(
        world
            .read_script_shell_resource(session, "missing")
            .is_none()
    );
    assert!(
        world
            .create_script_shell_resource(world.entity(), None, b"x")
            .is_none(),
        "not a session"
    );

    // Deleting the session deletes its resource files.
    session.destruct();
}
