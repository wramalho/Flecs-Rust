use crate::common_test::*;

/// Runs every script in `examples/flecs/script`, so that they stay valid for the
/// Flecs version in use. Some need the `flecs_script_math` feature, with which
/// `scripts/check.sh` and CI run this test as well.
#[test]
fn script_examples_run() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/flecs/script");
    let mut failed = Vec::new();
    let mut count = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "flecs") {
            continue;
        }
        let code = std::fs::read_to_string(&path).unwrap();
        if !cfg!(feature = "flecs_script_math")
            && (code.contains("math.") || code.contains("random("))
        {
            continue;
        }
        count += 1;
        let world = World::new();
        #[cfg(feature = "flecs_script_math")]
        world.import::<flecs_ecs::addons::script::ScriptMath>();
        #[cfg(feature = "flecs_units")]
        world.import::<flecs_ecs::addons::units::Units>();
        if !world.run_file(path.to_str().unwrap()) {
            failed.push(path.file_name().unwrap().to_owned());
            continue;
        }
        // Runs the async blocks of the script.
        world.progress();
    }
    assert!(count > 0, "no scripts in {dir}");
    assert!(failed.is_empty(), "scripts failed: {failed:?}");
}

#[cfg(feature = "flecs_script_platform")]
#[test]
fn script_platform_module() {
    let world = World::new();
    world.import::<flecs_ecs::addons::script::ScriptPlatform>();
    assert!(world.try_lookup("flecs::script::platform").is_some());
}
