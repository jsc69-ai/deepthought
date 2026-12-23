use super::*;

#[test]
fn load_becomes_loaded_after_simulated_delay_and_unload_is_immediate() {
    let router = SimulatedRouter::new();
    router.load_model("sim-qwen3-8b").unwrap();
    let loading = router.fetch_snapshot().unwrap();
    assert_eq!(
        loading.model("sim-qwen3-8b").unwrap().state,
        ModelState::Loading
    );

    {
        // Simulierten Ablauf der Ladezeit erzwingen, ohne zu warten.
        let mut state = router.lock();
        state.models[0].ready_at = Some(Instant::now() - Duration::from_millis(1));
    }
    let loaded = router.fetch_snapshot().unwrap();
    assert_eq!(
        loaded.model("sim-qwen3-8b").unwrap().state,
        ModelState::Loaded
    );

    router.unload_model("sim-qwen3-8b").unwrap();
    let unloaded = router.fetch_snapshot().unwrap();
    assert_eq!(
        unloaded.model("sim-qwen3-8b").unwrap().state,
        ModelState::Unloaded
    );
}

#[test]
fn alias_resolves_to_simulated_model() {
    let snapshot = SimulatedRouter::new().fetch_snapshot().unwrap();
    assert_eq!(snapshot.resolve_target("qwen").unwrap().id, "sim-qwen3-8b");
}

#[test]
fn unknown_model_is_rejected() {
    let router = SimulatedRouter::new();
    assert!(router.load_model("gibt-es-nicht").is_err());
    assert!(router.unload_model("gibt-es-nicht").is_err());
}

#[test]
fn telemetry_requires_loaded_model() {
    let router = SimulatedRouter::new();
    assert!(router.fetch_router_metrics("sim-qwen3-8b").is_err());
    assert!(router.fetch_slots("sim-qwen3-8b").is_err());
}

#[test]
fn sandbox_matches_router_models_and_is_removed_on_drop() {
    let parent = tempfile::TempDir::new().unwrap();
    let sandbox = SimulationSandbox::create_in(parent.path()).unwrap();
    let root = sandbox.root.clone();
    let ini = fs::read_to_string(sandbox.models_dir().join("models.ini")).unwrap();
    let opencode = fs::read_to_string(sandbox.opencode_jsonc()).unwrap();

    for model in SimulatedRouter::new().fetch_snapshot().unwrap().models {
        let value = crate::models_ini::get(&ini, "models.ini", &model.id, "model").unwrap();
        assert!(Path::new(&value).is_file(), "{value}");
        let pointer = format!("/provider/DeepThought/models/{}/name", model.id);
        assert!(
            crate::opencode::list_entries(&opencode, "opencode.jsonc")
                .unwrap()
                .iter()
                .any(|entry| entry.pointer == pointer),
            "{pointer}"
        );
    }

    drop(sandbox);
    assert!(!root.exists());
}

#[test]
fn sandbox_model_can_be_removed_like_a_real_one() {
    let parent = tempfile::TempDir::new().unwrap();
    let sandbox = SimulationSandbox::create_in(parent.path()).unwrap();
    let models_dir = sandbox.models_dir();
    let plan = crate::remove::plan_removal(
        "sim-gemma-27b",
        false,
        &models_dir,
        &models_dir.join("models.ini"),
        &sandbox.opencode_jsonc(),
    )
    .unwrap();
    let outcome = crate::remove::execute_removal(&plan).unwrap();
    assert!(outcome.removed_ini_section);
    assert_eq!(outcome.removed_pointers, 1);
    assert_eq!(outcome.removed_files, 2);
    assert!(!models_dir.join("sim-gemma-27b").exists());
}

#[test]
fn simulation_takes_no_switch_lock_and_labels_the_router() {
    assert!(matches!(
        RunMode::Simulation.acquire_switch_lock(),
        Ok(None)
    ));
    assert_eq!(
        RunMode::Simulation.router_label("http://router"),
        "Simulationsmodus"
    );
    assert_eq!(RunMode::Live.router_label("http://router"), "http://router");
}
