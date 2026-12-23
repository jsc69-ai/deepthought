mod common;

use std::time::Duration;

use common::{Call, FakeClock, FakeRouter, entry, failed_entry, simple_snap, snap, with_alias};
use deepthought::app::{
    BackendError, Clock, FailureKind, Manager, ModelState, Phase, ReloadExpectation, ReloadOutcome,
    Snapshot, SwitchFailure, SwitchOptions, SwitchOutcome, UnloadOutcome,
};

fn options() -> SwitchOptions {
    SwitchOptions {
        wait_timeout: Duration::from_millis(100),
        poll_interval: Duration::from_millis(10),
    }
}

fn run_switch(
    router: &FakeRouter,
    target: &str,
) -> (Result<SwitchOutcome, SwitchFailure>, FakeClock) {
    let clock = FakeClock::new();
    let manager = Manager::new(router, &clock, options());
    (manager.switch(target), clock)
}

fn expect_failure(result: Result<SwitchOutcome, SwitchFailure>) -> SwitchFailure {
    match result {
        Ok(outcome) => panic!("Wechsel hätte fehlschlagen müssen: {outcome:?}"),
        Err(failure) => failure,
    }
}

fn transport_error(message: &str) -> BackendError {
    BackendError::Transport(message.to_owned())
}

fn timeout_error() -> BackendError {
    BackendError::Timeout("keine Antwort".to_owned())
}

#[test]
fn switch_unloads_previous_then_loads_target_and_confirms() {
    let router = FakeRouter::new()
        .fetch(simple_snap(&[
            ("a", ModelState::Loaded),
            ("b", ModelState::Unloaded),
        ]))
        .unload_ok()
        .fetch(simple_snap(&[
            ("a", ModelState::Unloaded),
            ("b", ModelState::Unloaded),
        ]))
        .load_ok()
        .fetch(simple_snap(&[
            ("a", ModelState::Unloaded),
            ("b", ModelState::Loaded),
        ]));

    let (result, clock) = run_switch(&router, "b");
    let outcome = result.expect("Wechsel sollte bestätigt sein");

    match outcome {
        SwitchOutcome::Switched {
            previous,
            target,
            snapshot,
        } => {
            assert_eq!(previous.as_deref(), Some("a"));
            assert_eq!(target, "b");
            assert_eq!(
                snapshot
                    .active_models()
                    .iter()
                    .map(|m| m.id.as_str())
                    .collect::<Vec<_>>(),
                vec!["b"]
            );
        }
        other => panic!("unerwartetes Ergebnis: {other:?}"),
    }
    assert_eq!(
        router.state_calls(),
        vec![Call::Unload("a".to_owned()), Call::Load("b".to_owned())]
    );
    assert_eq!(router.fetch_count(), 3);
    assert_eq!(clock.now(), Duration::ZERO);
}

#[test]
fn switch_from_empty_inventory_skips_unload() {
    let router = FakeRouter::new()
        .fetch(simple_snap(&[("b", ModelState::Unloaded)]))
        .load_ok()
        .fetch(simple_snap(&[("b", ModelState::Loaded)]));

    let (result, _) = run_switch(&router, "b");
    match result.expect("Wechsel sollte bestätigt sein") {
        SwitchOutcome::Switched {
            previous,
            target,
            snapshot,
        } => {
            assert_eq!(previous, None);
            assert_eq!(target, "b");
            assert!(snapshot.model("b").unwrap().state.is_loaded());
        }
        other => panic!("unerwartetes Ergebnis: {other:?}"),
    }
    assert_eq!(router.state_calls(), vec![Call::Load("b".to_owned())]);
}

#[test]
fn switch_to_loaded_target_is_a_noop() {
    let initial = simple_snap(&[("a", ModelState::Loaded), ("b", ModelState::Unloaded)]);
    let router = FakeRouter::new().fetch(initial.clone());

    let (result, _) = run_switch(&router, "a");
    match result.expect("bereits geladen ist Erfolg") {
        SwitchOutcome::AlreadyLoaded { target, snapshot } => {
            assert_eq!(target, "a");
            assert_eq!(snapshot, initial);
        }
        other => panic!("unerwartetes Ergebnis: {other:?}"),
    }
    assert!(router.state_calls().is_empty());
    assert_eq!(router.fetch_count(), 1);
}

#[test]
fn switch_resolves_alias_to_canonical_model_id() {
    let target = with_alias(entry("b", ModelState::Unloaded), "b-alias");
    let router = FakeRouter::new()
        .fetch(snap(vec![entry("a", ModelState::Loaded), target]))
        .unload_ok()
        .fetch(simple_snap(&[
            ("a", ModelState::Unloaded),
            ("b", ModelState::Unloaded),
        ]))
        .load_ok()
        .fetch(simple_snap(&[
            ("a", ModelState::Unloaded),
            ("b", ModelState::Loaded),
        ]));

    let (result, _) = run_switch(&router, "b-alias");
    match result.expect("Alias sollte aufgelöst werden") {
        SwitchOutcome::Switched { target, .. } => assert_eq!(target, "b"),
        other => panic!("unerwartetes Ergebnis: {other:?}"),
    }
    assert_eq!(
        router.state_calls(),
        vec![Call::Unload("a".to_owned()), Call::Load("b".to_owned())]
    );
}

#[test]
fn switch_unknown_target_fails_before_any_change() {
    let initial = simple_snap(&[("a", ModelState::Loaded), ("b", ModelState::Unloaded)]);
    let router = FakeRouter::new()
        .fetch(initial.clone())
        .fetch(initial.clone());

    let (result, _) = run_switch(&router, "missing");
    let failure = expect_failure(result);
    assert_eq!(failure.phase, Phase::Preflight);
    assert_eq!(failure.kind, FailureKind::UnknownTarget);
    assert!(failure.detail.contains("missing"));
    assert!(failure.detail.contains("a, b"));
    assert_eq!(failure.last_confirmed, Some(initial));
    assert!(router.state_calls().is_empty());

    let (result, _) = run_switch(&router, "A");
    let failure = expect_failure(result);
    assert_eq!(failure.kind, FailureKind::UnknownTarget);
    assert!(router.state_calls().is_empty());
}

#[test]
fn switch_rejects_ambiguous_alias() {
    let initial = snap(vec![
        with_alias(entry("a", ModelState::Unloaded), "shared"),
        with_alias(entry("b", ModelState::Unloaded), "shared"),
    ]);
    let router = FakeRouter::new().fetch(initial);

    let failure = expect_failure(run_switch(&router, "shared").0);
    assert_eq!(failure.phase, Phase::Preflight);
    assert_eq!(failure.kind, FailureKind::UnknownTarget);
    assert!(failure.detail.contains("mehrdeutig"));
    assert_eq!(router.state_calls(), Vec::<Call>::new());
}

#[test]
fn switch_rejects_multiple_active_models_without_changes() {
    let initial = simple_snap(&[
        ("a", ModelState::Loaded),
        ("b", ModelState::Loaded),
        ("c", ModelState::Unloaded),
    ]);
    let router = FakeRouter::new().fetch(initial.clone());

    let failure = expect_failure(run_switch(&router, "c").0);
    assert_eq!(failure.phase, Phase::Preflight);
    assert_eq!(failure.kind, FailureKind::InvalidState);
    assert!(failure.detail.contains("Mehrere Modelle"));
    assert_eq!(failure.last_confirmed, Some(initial));
    assert!(router.state_calls().is_empty());
}

#[test]
fn switch_target_loaded_with_other_active_is_neither_success_nor_change() {
    let initial = simple_snap(&[("a", ModelState::Loaded), ("b", ModelState::Loaded)]);
    let router = FakeRouter::new().fetch(initial.clone());

    let failure = expect_failure(run_switch(&router, "a").0);
    assert_eq!(failure.phase, Phase::Preflight);
    assert_eq!(failure.kind, FailureKind::InvalidState);
    assert_eq!(failure.last_confirmed, Some(initial));
    assert!(router.state_calls().is_empty());
}

#[test]
fn switch_rejects_non_loadable_target_states_before_changes() {
    for state in [
        ModelState::Downloading,
        ModelState::Incomplete,
        ModelState::Downloaded,
        ModelState::Loading,
        ModelState::Sleeping,
    ] {
        let initial = simple_snap(&[("a", state.clone())]);
        let router = FakeRouter::new().fetch(initial.clone());
        let failure = expect_failure(run_switch(&router, "a").0);
        assert_eq!(failure.phase, Phase::Preflight, "Zustand {state:?}");
        assert_eq!(failure.kind, FailureKind::InvalidState, "Zustand {state:?}");
        assert!(
            failure.detail.contains(state.as_str()),
            "Detail für {state:?}: {}",
            failure.detail
        );
        assert_eq!(failure.last_confirmed, Some(initial));
        assert!(router.state_calls().is_empty());
    }
}

#[test]
fn switch_unloads_sleeping_previous_model() {
    let router = FakeRouter::new()
        .fetch(simple_snap(&[
            ("a", ModelState::Sleeping),
            ("b", ModelState::Unloaded),
        ]))
        .unload_ok()
        .fetch(simple_snap(&[
            ("a", ModelState::Unloaded),
            ("b", ModelState::Unloaded),
        ]))
        .load_ok()
        .fetch(simple_snap(&[
            ("a", ModelState::Unloaded),
            ("b", ModelState::Loaded),
        ]));

    let outcome = run_switch(&router, "b").0.expect("Wechsel sollte klappen");
    assert!(matches!(
        outcome,
        SwitchOutcome::Switched { previous: Some(ref previous), .. } if previous == "a"
    ));
    assert_eq!(
        router.state_calls(),
        vec![Call::Unload("a".to_owned()), Call::Load("b".to_owned())]
    );
}

#[test]
fn switch_unload_error_fails_without_loading_and_refreshes_state() {
    let initial = simple_snap(&[("a", ModelState::Loaded), ("b", ModelState::Unloaded)]);
    let router = FakeRouter::new()
        .fetch(initial)
        .unload_error(BackendError::Http {
            status: 500,
            message: Some("Entladen abgelehnt".to_owned()),
        })
        .fetch(simple_snap(&[
            ("a", ModelState::Loaded),
            ("b", ModelState::Unloaded),
        ]));

    let failure = expect_failure(run_switch(&router, "b").0);
    assert_eq!(failure.phase, Phase::UnloadRequest);
    assert_eq!(failure.kind, FailureKind::RequestFailed);
    assert!(failure.detail.contains("Entladen abgelehnt"));
    assert_eq!(
        failure
            .last_confirmed
            .as_ref()
            .unwrap()
            .active_models()
            .iter()
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>(),
        vec!["a"]
    );
    assert_eq!(router.state_calls(), vec![Call::Unload("a".to_owned())]);
    assert_eq!(router.fetch_count(), 2);
}

#[test]
fn switch_unload_error_with_failed_refresh_keeps_prior_confirmed_state() {
    let initial = simple_snap(&[("a", ModelState::Loaded), ("b", ModelState::Unloaded)]);
    let router = FakeRouter::new()
        .fetch(initial.clone())
        .unload_error(transport_error("Verbindung weg"))
        .fetch_error(transport_error("immer noch weg"));

    let failure = expect_failure(run_switch(&router, "b").0);
    assert_eq!(failure.phase, Phase::UnloadRequest);
    assert!(failure.detail.contains("keinen bestätigten Zustand"));
    assert_eq!(failure.last_confirmed, Some(initial));
    assert_eq!(router.state_calls(), vec![Call::Unload("a".to_owned())]);
    assert_eq!(router.fetch_count(), 2);
}

#[test]
fn switch_unload_timeout_confirms_then_loads_without_retrying_unload() {
    let router = FakeRouter::new()
        .fetch(simple_snap(&[
            ("a", ModelState::Loaded),
            ("b", ModelState::Unloaded),
        ]))
        .unload_error(timeout_error())
        .fetch(simple_snap(&[
            ("a", ModelState::Unloaded),
            ("b", ModelState::Unloaded),
        ]))
        .load_ok()
        .fetch(simple_snap(&[
            ("a", ModelState::Unloaded),
            ("b", ModelState::Loaded),
        ]));

    let outcome = run_switch(&router, "b").0.expect("bestätigter Wechsel");
    assert!(matches!(outcome, SwitchOutcome::Switched { .. }));
    assert_eq!(
        router.state_calls(),
        vec![Call::Unload("a".to_owned()), Call::Load("b".to_owned())]
    );
}

#[test]
fn switch_unload_timeout_unconfirmed_aborts_without_loading() {
    let still_loaded = simple_snap(&[("a", ModelState::Loaded), ("b", ModelState::Unloaded)]);
    let router = FakeRouter::new()
        .fetch(still_loaded.clone())
        .unload_error(timeout_error())
        .fallback_fetch(still_loaded.clone());

    let (result, clock) = run_switch(&router, "b");
    let failure = expect_failure(result);
    assert_eq!(failure.phase, Phase::UnloadConfirm);
    assert_eq!(failure.kind, FailureKind::Unconfirmed);
    assert!(failure.detail.contains("Zeitüberschreitung"));
    assert!(failure.detail.contains("nicht bestätigt"));
    assert_eq!(failure.last_confirmed, Some(still_loaded));
    assert_eq!(router.state_calls(), vec![Call::Unload("a".to_owned())]);
    assert!(clock.now() >= options().wait_timeout);
    assert!(router.fetch_count() <= 20, "Polling muss endlich sein");
}

#[test]
fn switch_unload_timeout_with_status_errors_keeps_last_confirmed_state() {
    let initial = simple_snap(&[("a", ModelState::Loaded), ("b", ModelState::Unloaded)]);
    let router = FakeRouter::new()
        .fetch(initial.clone())
        .unload_error(timeout_error())
        .fallback_fetch_error(transport_error("Status nicht erreichbar"));

    let (result, clock) = run_switch(&router, "b");
    let failure = expect_failure(result);
    assert_eq!(failure.phase, Phase::UnloadConfirm);
    assert_eq!(failure.kind, FailureKind::Unconfirmed);
    assert!(
        failure
            .detail
            .contains("letzte Statusabfrage fehlgeschlagen")
    );
    assert!(failure.detail.contains("Status nicht erreichbar"));
    assert_eq!(failure.last_confirmed, Some(initial));
    assert_eq!(router.state_calls(), vec![Call::Unload("a".to_owned())]);
    assert!(clock.now() >= options().wait_timeout);
}

#[test]
fn switch_unload_unexpected_foreign_model_aborts_immediately() {
    let unexpected = simple_snap(&[
        ("a", ModelState::Unloaded),
        ("b", ModelState::Unloaded),
        ("c", ModelState::Loaded),
    ]);
    let router = FakeRouter::new()
        .fetch(simple_snap(&[
            ("a", ModelState::Loaded),
            ("b", ModelState::Unloaded),
            ("c", ModelState::Unloaded),
        ]))
        .unload_ok()
        .fetch(unexpected.clone());

    let failure = expect_failure(run_switch(&router, "b").0);
    assert_eq!(failure.phase, Phase::UnloadConfirm);
    assert_eq!(failure.kind, FailureKind::Unconfirmed);
    assert!(failure.detail.contains("Unerwartetes Modell"));
    assert!(failure.detail.contains("c (loaded)"));
    assert_eq!(failure.last_confirmed, Some(unexpected));
    assert_eq!(router.state_calls(), vec![Call::Unload("a".to_owned())]);
    assert_eq!(router.fetch_count(), 2);
}

#[test]
fn switch_load_error_fails_without_repeating_load() {
    let empty = simple_snap(&[("b", ModelState::Unloaded)]);
    let router = FakeRouter::new()
        .fetch(empty.clone())
        .load_error(BackendError::Http {
            status: 500,
            message: Some("Modelllimit erreicht".to_owned()),
        })
        .fetch(empty.clone());

    let failure = expect_failure(run_switch(&router, "b").0);
    assert_eq!(failure.phase, Phase::LoadRequest);
    assert_eq!(failure.kind, FailureKind::RequestFailed);
    assert!(failure.detail.contains("Modelllimit erreicht"));
    assert_eq!(failure.last_confirmed, Some(empty));
    assert_eq!(router.state_calls(), vec![Call::Load("b".to_owned())]);
    assert_eq!(router.fetch_count(), 2);
}

#[test]
fn switch_load_timeout_confirms_eventual_success_without_retrying_load() {
    let router = FakeRouter::new()
        .fetch(simple_snap(&[("b", ModelState::Unloaded)]))
        .load_error(timeout_error())
        .fetch(simple_snap(&[("b", ModelState::Loading)]))
        .fetch(simple_snap(&[("b", ModelState::Loaded)]));

    let (result, clock) = run_switch(&router, "b");
    match result.expect("Laden wurde bestätigt") {
        SwitchOutcome::Switched {
            target, snapshot, ..
        } => {
            assert_eq!(target, "b");
            assert!(snapshot.model("b").unwrap().state.is_loaded());
        }
        other => panic!("unerwartetes Ergebnis: {other:?}"),
    }
    assert_eq!(router.state_calls(), vec![Call::Load("b".to_owned())]);
    assert_eq!(clock.now(), Duration::from_millis(10));
}

#[test]
fn switch_load_timeout_with_mismatched_end_state_fails() {
    let loading = simple_snap(&[("a", ModelState::Unloaded), ("b", ModelState::Loading)]);
    let router = FakeRouter::new()
        .fetch(simple_snap(&[
            ("a", ModelState::Unloaded),
            ("b", ModelState::Unloaded),
        ]))
        .load_error(timeout_error())
        .fallback_fetch(loading.clone());

    let (result, clock) = run_switch(&router, "b");
    let failure = expect_failure(result);
    assert_eq!(failure.phase, Phase::LoadConfirm);
    assert_eq!(failure.kind, FailureKind::Unconfirmed);
    assert!(failure.detail.contains("nicht bestätigt"));
    assert!(failure.detail.contains("'b' hat Zustand 'loading'"));
    assert_eq!(failure.last_confirmed, Some(loading));
    assert_eq!(router.state_calls(), vec![Call::Load("b".to_owned())]);
    assert!(clock.now() >= options().wait_timeout);
    assert!(router.fetch_count() <= 20, "Polling muss endlich sein");
}

#[test]
fn switch_load_timeout_with_unknown_status_keeps_last_confirmed_state() {
    let empty = simple_snap(&[("b", ModelState::Unloaded)]);
    let router = FakeRouter::new()
        .fetch(empty.clone())
        .load_error(timeout_error())
        .fallback_fetch_error(transport_error("Status nicht erreichbar"));

    let (result, clock) = run_switch(&router, "b");
    let failure = expect_failure(result);
    assert_eq!(failure.phase, Phase::LoadConfirm);
    assert_eq!(failure.kind, FailureKind::Unconfirmed);
    assert!(
        failure
            .detail
            .contains("letzte Statusabfrage fehlgeschlagen")
    );
    assert!(failure.detail.contains("Status nicht erreichbar"));
    assert_eq!(failure.last_confirmed, Some(empty));
    assert_eq!(router.state_calls(), vec![Call::Load("b".to_owned())]);
    assert!(clock.now() >= options().wait_timeout);
}

#[test]
fn switch_load_failure_state_aborts_confirmation_early() {
    let failed_b = snap(vec![failed_entry("b", 1), entry("a", ModelState::Unloaded)]);
    let router = FakeRouter::new()
        .fetch(snap(vec![
            entry("a", ModelState::Unloaded),
            entry("b", ModelState::Unloaded),
        ]))
        .load_ok()
        .fetch(failed_b.clone());

    let failure = expect_failure(run_switch(&router, "b").0);
    assert_eq!(failure.phase, Phase::LoadConfirm);
    assert_eq!(failure.kind, FailureKind::Unconfirmed);
    assert!(failure.detail.contains("exit_code 1"));
    assert_eq!(failure.last_confirmed, Some(failed_b));
    assert_eq!(router.state_calls(), vec![Call::Load("b".to_owned())]);
    assert_eq!(router.fetch_count(), 2);
}

#[test]
fn switch_load_confirmation_does_not_fall_back_to_foreign_loaded_model() {
    let mismatched = simple_snap(&[("a", ModelState::Loaded), ("b", ModelState::Loading)]);
    let router = FakeRouter::new()
        .fetch(simple_snap(&[
            ("a", ModelState::Unloaded),
            ("b", ModelState::Unloaded),
        ]))
        .load_ok()
        .fetch(mismatched.clone());

    let failure = expect_failure(run_switch(&router, "b").0);
    assert_eq!(failure.phase, Phase::LoadConfirm);
    assert_eq!(failure.kind, FailureKind::Unconfirmed);
    assert!(
        failure
            .detail
            .contains("Unerwartetes weiteres Modell aktiv")
    );
    assert!(failure.detail.contains("a (loaded)"));
    assert!(failure.detail.contains("kein Ausweichen"));
    assert_eq!(failure.last_confirmed, Some(mismatched));
    assert_eq!(router.state_calls(), vec![Call::Load("b".to_owned())]);
    assert_eq!(router.fetch_count(), 2);
}

#[test]
fn switch_load_without_state_change_times_out_instead_of_succeeding() {
    let unloaded = simple_snap(&[("b", ModelState::Unloaded)]);
    let router = FakeRouter::new()
        .fetch(unloaded.clone())
        .load_ok()
        .fallback_fetch(unloaded.clone());

    let (result, clock) = run_switch(&router, "b");
    let failure = expect_failure(result);
    assert_eq!(failure.phase, Phase::LoadConfirm);
    assert_eq!(failure.kind, FailureKind::Unconfirmed);
    assert_eq!(failure.last_confirmed, Some(unloaded));
    assert_eq!(router.state_calls(), vec![Call::Load("b".to_owned())]);
    assert!(clock.now() >= options().wait_timeout);
}

#[test]
fn switch_confirmation_tolerates_transient_status_read_error() {
    let router = FakeRouter::new()
        .fetch(simple_snap(&[("b", ModelState::Unloaded)]))
        .load_ok()
        .fetch_error(transport_error("kurz nicht erreichbar"))
        .fetch(simple_snap(&[("b", ModelState::Loaded)]));

    let outcome = run_switch(&router, "b")
        .0
        .expect("zweite Abfrage bestätigt");
    assert!(matches!(outcome, SwitchOutcome::Switched { .. }));
    assert_eq!(router.state_calls(), vec![Call::Load("b".to_owned())]);
    assert_eq!(router.fetch_count(), 3);
}

#[test]
fn switch_preflight_status_error_is_status_unavailable() {
    let router = FakeRouter::new().fetch_error(transport_error("Router nicht erreichbar"));

    let failure = expect_failure(run_switch(&router, "b").0);
    assert_eq!(failure.phase, Phase::Preflight);
    assert_eq!(failure.kind, FailureKind::StatusUnavailable);
    assert!(failure.detail.contains("Router nicht erreichbar"));
    assert_eq!(failure.last_confirmed, None);
    assert!(router.state_calls().is_empty());
}

#[test]
fn switch_preflight_unknown_state_is_status_unavailable() {
    let router =
        FakeRouter::new().fetch(simple_snap(&[("a", ModelState::Unknown("neu".to_owned()))]));

    let failure = expect_failure(run_switch(&router, "a").0);
    assert_eq!(failure.phase, Phase::Preflight);
    assert_eq!(failure.kind, FailureKind::StatusUnavailable);
    assert!(failure.detail.contains("unbekannte Modellzustände"));
    assert!(failure.detail.contains("a (neu)"));
    assert_eq!(failure.last_confirmed, None);
    assert!(router.state_calls().is_empty());
}

#[test]
fn status_returns_router_error_unchanged() {
    let router = FakeRouter::new().fetch_error(BackendError::Protocol("kaputt".to_owned()));
    let clock = FakeClock::new();
    let manager = Manager::new(&router, &clock, options());
    assert_eq!(
        manager.status(),
        Err(BackendError::Protocol("kaputt".to_owned()))
    );
}

#[test]
fn switch_observed_reports_phases_in_order_without_changing_the_flow() {
    let router = FakeRouter::new()
        .fetch(simple_snap(&[
            ("a", ModelState::Loaded),
            ("b", ModelState::Unloaded),
        ]))
        .unload_ok()
        .fetch(simple_snap(&[
            ("a", ModelState::Unloaded),
            ("b", ModelState::Unloaded),
        ]))
        .load_ok()
        .fetch(simple_snap(&[
            ("a", ModelState::Unloaded),
            ("b", ModelState::Loaded),
        ]));
    let clock = FakeClock::new();
    let manager = Manager::new(&router, &clock, options());
    let phases = std::cell::RefCell::new(Vec::new());

    let outcome = manager
        .switch_observed("b", |phase| phases.borrow_mut().push(phase))
        .expect("Wechsel sollte bestätigt sein");

    assert!(matches!(outcome, SwitchOutcome::Switched { .. }));
    assert_eq!(
        *phases.borrow(),
        vec![
            Phase::Preflight,
            Phase::UnloadRequest,
            Phase::UnloadConfirm,
            Phase::LoadRequest,
            Phase::LoadConfirm,
        ]
    );
    assert_eq!(
        router.state_calls(),
        vec![Call::Unload("a".to_owned()), Call::Load("b".to_owned())]
    );
}

#[test]
fn switch_observed_reports_preflight_only_for_already_loaded_target() {
    let router = FakeRouter::new().fetch(simple_snap(&[("a", ModelState::Loaded)]));
    let clock = FakeClock::new();
    let manager = Manager::new(&router, &clock, options());
    let phases = std::cell::RefCell::new(Vec::new());

    let outcome = manager
        .switch_observed("a", |phase| phases.borrow_mut().push(phase))
        .expect("bereits geladen ist Erfolg");

    assert!(matches!(outcome, SwitchOutcome::AlreadyLoaded { .. }));
    assert_eq!(*phases.borrow(), vec![Phase::Preflight]);
    assert!(router.state_calls().is_empty());
}

fn run_unload(
    router: &FakeRouter,
    target: &str,
) -> (Result<UnloadOutcome, SwitchFailure>, FakeClock) {
    let clock = FakeClock::new();
    let manager = Manager::new(router, &clock, options());
    (manager.unload(target), clock)
}

fn expect_unload_failure(result: Result<UnloadOutcome, SwitchFailure>) -> SwitchFailure {
    match result {
        Ok(outcome) => panic!("Entladen hätte fehlschlagen müssen: {outcome:?}"),
        Err(failure) => failure,
    }
}

#[test]
fn unload_loaded_model_confirms_and_leaves_no_active_model() {
    let router = FakeRouter::new()
        .fetch(simple_snap(&[
            ("a", ModelState::Loaded),
            ("b", ModelState::Unloaded),
        ]))
        .unload_ok()
        .fetch(simple_snap(&[
            ("a", ModelState::Unloaded),
            ("b", ModelState::Unloaded),
        ]));

    let (result, clock) = run_unload(&router, "a");
    match result.expect("Entladen sollte bestätigt sein") {
        UnloadOutcome::Unloaded { target, snapshot } => {
            assert_eq!(target, "a");
            assert!(snapshot.active_models().is_empty());
        }
        other => panic!("unerwartetes Ergebnis: {other:?}"),
    }
    assert_eq!(router.state_calls(), vec![Call::Unload("a".to_owned())]);
    assert_eq!(router.fetch_count(), 2);
    assert_eq!(clock.now(), Duration::ZERO);
}

#[test]
fn unload_not_loaded_model_is_a_noop() {
    let initial = simple_snap(&[("a", ModelState::Unloaded)]);
    let router = FakeRouter::new().fetch(initial.clone());

    let (result, _) = run_unload(&router, "a");
    match result.expect("nicht geladen ist kein Fehler") {
        UnloadOutcome::NotLoaded { target, snapshot } => {
            assert_eq!(target, "a");
            assert_eq!(snapshot, initial);
        }
        other => panic!("unerwartetes Ergebnis: {other:?}"),
    }
    assert!(router.state_calls().is_empty());
    assert_eq!(router.fetch_count(), 1);
}

#[test]
fn unload_resolves_alias_to_canonical_model_id() {
    let router = FakeRouter::new()
        .fetch(snap(vec![with_alias(
            entry("a", ModelState::Loaded),
            "alias-a",
        )]))
        .unload_ok()
        .fetch(simple_snap(&[("a", ModelState::Unloaded)]));

    let (result, _) = run_unload(&router, "alias-a");
    match result.expect("Entladen über Alias sollte bestätigt sein") {
        UnloadOutcome::Unloaded { target, .. } => assert_eq!(target, "a"),
        other => panic!("unerwartetes Ergebnis: {other:?}"),
    }
    assert_eq!(router.state_calls(), vec![Call::Unload("a".to_owned())]);
}

#[test]
fn unload_unknown_target_fails_in_preflight() {
    let initial = simple_snap(&[("a", ModelState::Loaded)]);
    let router = FakeRouter::new().fetch(initial.clone());

    let failure = expect_unload_failure(run_unload(&router, "missing").0);
    assert_eq!(failure.phase, Phase::Preflight);
    assert_eq!(failure.kind, FailureKind::UnknownTarget);
    assert!(failure.detail.contains("Unbekanntes Modell 'missing'"));
    assert_eq!(failure.last_confirmed, Some(initial));
    assert!(router.state_calls().is_empty());
}

#[test]
fn unload_rejects_multiple_active_models_without_changes() {
    let initial = simple_snap(&[("a", ModelState::Loaded), ("b", ModelState::Sleeping)]);
    let router = FakeRouter::new().fetch(initial.clone());

    let failure = expect_unload_failure(run_unload(&router, "a").0);
    assert_eq!(failure.phase, Phase::Preflight);
    assert_eq!(failure.kind, FailureKind::InvalidState);
    assert!(failure.detail.contains("Mehrere Modelle sind aktiv"));
    assert_eq!(failure.last_confirmed, Some(initial));
    assert!(router.state_calls().is_empty());
}

#[test]
fn unload_request_error_refreshes_without_retrying() {
    let initial = simple_snap(&[("a", ModelState::Loaded)]);
    let router = FakeRouter::new()
        .fetch(initial.clone())
        .unload_error(transport_error("Verbindung weg"))
        .fetch(initial.clone());

    let failure = expect_unload_failure(run_unload(&router, "a").0);
    assert_eq!(failure.phase, Phase::UnloadRequest);
    assert_eq!(failure.kind, FailureKind::RequestFailed);
    assert!(failure.detail.contains("Entladen von 'a' fehlgeschlagen"));
    assert_eq!(failure.last_confirmed, Some(initial));
    assert_eq!(router.state_calls(), vec![Call::Unload("a".to_owned())]);
    assert_eq!(router.fetch_count(), 2);
}

#[test]
fn unload_timeout_confirms_eventual_success_without_retrying() {
    let loaded = simple_snap(&[("a", ModelState::Loaded)]);
    let unloaded = simple_snap(&[("a", ModelState::Unloaded)]);
    let router = FakeRouter::new()
        .fetch(loaded)
        .unload_error(timeout_error())
        .fallback_fetch(unloaded);

    let (result, clock) = run_unload(&router, "a");
    match result.expect("spätere Bestätigung ist Erfolg") {
        UnloadOutcome::Unloaded { target, .. } => assert_eq!(target, "a"),
        other => panic!("unerwartetes Ergebnis: {other:?}"),
    }
    assert_eq!(router.state_calls(), vec![Call::Unload("a".to_owned())]);
    assert!(clock.now() < options().wait_timeout);
}

#[test]
fn unload_timeout_without_confirmation_fails_unconfirmed() {
    let loaded = simple_snap(&[("a", ModelState::Loaded)]);
    let router = FakeRouter::new()
        .fetch(loaded.clone())
        .unload_error(timeout_error())
        .fallback_fetch(loaded.clone());

    let (result, clock) = run_unload(&router, "a");
    let failure = expect_unload_failure(result);
    assert_eq!(failure.phase, Phase::UnloadConfirm);
    assert_eq!(failure.kind, FailureKind::Unconfirmed);
    assert!(
        failure
            .detail
            .contains("innerhalb von 100 ms nicht bestätigt")
    );
    assert_eq!(failure.last_confirmed, Some(loaded));
    assert_eq!(router.state_calls(), vec![Call::Unload("a".to_owned())]);
    assert!(clock.now() >= options().wait_timeout);
}

#[test]
fn unload_observed_reports_phases_in_order() {
    let router = FakeRouter::new()
        .fetch(simple_snap(&[("a", ModelState::Loaded)]))
        .unload_ok()
        .fetch(simple_snap(&[("a", ModelState::Unloaded)]));
    let clock = FakeClock::new();
    let manager = Manager::new(&router, &clock, options());
    let phases = std::cell::RefCell::new(Vec::new());

    let outcome = manager
        .unload_observed("a", |phase| phases.borrow_mut().push(phase))
        .expect("Entladen sollte bestätigt sein");

    assert!(matches!(outcome, UnloadOutcome::Unloaded { .. }));
    assert_eq!(
        *phases.borrow(),
        vec![Phase::Preflight, Phase::UnloadRequest, Phase::UnloadConfirm]
    );
}

#[test]
fn unload_observed_reports_preflight_only_for_not_loaded_model() {
    let router = FakeRouter::new().fetch(simple_snap(&[("a", ModelState::Unloaded)]));
    let clock = FakeClock::new();
    let manager = Manager::new(&router, &clock, options());
    let phases = std::cell::RefCell::new(Vec::new());

    let outcome = manager
        .unload_observed("a", |phase| phases.borrow_mut().push(phase))
        .expect("nicht geladen ist kein Fehler");

    assert!(matches!(outcome, UnloadOutcome::NotLoaded { .. }));
    assert_eq!(*phases.borrow(), vec![Phase::Preflight]);
    assert!(router.state_calls().is_empty());
}

fn run_reload(
    router: &FakeRouter,
    expected: Option<&ReloadExpectation>,
) -> Result<ReloadOutcome, SwitchFailure> {
    let clock = FakeClock::new();
    Manager::new(router, &clock, options()).reload_observed(expected, |_| {})
}

fn loaded_a(others: &[&str]) -> Snapshot {
    let mut entries = vec![("a", ModelState::Loaded)];
    entries.extend(others.iter().map(|id| (*id, ModelState::Unloaded)));
    simple_snap(&entries)
}

#[test]
fn reload_confirms_new_and_removed_models_with_a_fresh_status() {
    let listed = ReloadExpectation::Listed("neu".to_owned());
    let router = FakeRouter::new()
        .fetch(loaded_a(&[]))
        .reload(Ok(loaded_a(&["neu"])))
        .fetch(loaded_a(&["neu"]));
    let outcome = run_reload(&router, Some(&listed)).expect("bestätigt");
    assert!(outcome.unloaded.is_empty());
    assert!(outcome.snapshot.model("neu").is_some());
    assert_eq!(router.calls(), vec![Call::Fetch, Call::Reload, Call::Fetch]);

    // Falscher Bestand trotz Erfolgsantwort ist kein Erfolg.
    for (expected, others) in [
        (listed, &[][..]),
        (ReloadExpectation::Removed("alt".to_owned()), &["alt"][..]),
    ] {
        let router = FakeRouter::new()
            .fetch(loaded_a(others))
            .reload(Ok(loaded_a(others)))
            .fetch(loaded_a(others));
        let failure = run_reload(&router, Some(&expected)).expect_err("unbestätigt");
        assert_eq!(failure.phase, Phase::ReloadConfirm);
        assert_eq!(failure.kind, FailureKind::Unconfirmed);
    }
}

#[test]
fn reload_reports_models_the_router_unloaded() {
    let router = FakeRouter::new()
        .fetch(loaded_a(&[]))
        .reload(Ok(simple_snap(&[("a", ModelState::Unloaded)])))
        .fetch(simple_snap(&[("a", ModelState::Unloaded)]));
    let outcome = run_reload(&router, None).expect("bestätigt");
    assert_eq!(outcome.unloaded, vec!["a".to_owned()]);
}

#[test]
fn reload_timeout_only_observes_and_never_repeats() {
    let router = FakeRouter::new()
        .fetch(loaded_a(&[]))
        .reload(Err(timeout_error()))
        .fetch(loaded_a(&[]))
        .fetch_error(transport_error("kurz weg"))
        .fetch(simple_snap(&[("a", ModelState::Unloaded)]));
    let outcome = run_reload(&router, None).expect("nach Beobachtung bestätigt");
    assert_eq!(outcome.unloaded, vec!["a".to_owned()]);
    assert_eq!(router.state_calls(), vec![Call::Reload]);

    let router = FakeRouter::new()
        .fallback_fetch(loaded_a(&[]))
        .reload(Err(timeout_error()));
    let failure = run_reload(&router, None).expect_err("nie bestätigt");
    assert_eq!(failure.phase, Phase::ReloadConfirm);
    assert!(failure.detail.contains("Zeitüberschreitung"));
    assert_eq!(router.state_calls(), vec![Call::Reload]);
}

#[test]
fn reload_errors_keep_the_last_state_and_an_unreachable_router_changes_nothing() {
    let router = FakeRouter::new()
        .fetch(loaded_a(&[]))
        .reload(Err(BackendError::Http {
            status: 500,
            message: Some("ini kaputt".to_owned()),
        }))
        .fetch(loaded_a(&[]));
    let failure = run_reload(&router, None).expect_err("Routerfehler");
    assert_eq!(failure.phase, Phase::ReloadRequest);
    assert!(failure.detail.contains("ini kaputt"));
    assert!(failure.last_confirmed.is_some());

    let router = FakeRouter::new().fetch_error(transport_error("weg"));
    let failure = run_reload(&router, None).expect_err("nicht erreichbar");
    assert_eq!(failure.phase, Phase::Preflight);
    assert!(router.state_calls().is_empty());
}
