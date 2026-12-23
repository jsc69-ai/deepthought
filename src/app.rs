//! Anwendungslogik für Statusabfragen und bestätigte Modellwechsel.
//!
//! Dieses Modul kennt weder HTTP noch UI. Der Router wird über
//! [`RouterBackend`] angebunden, Zeit über [`Clock`], sodass Abläufe mit
//! einem FakeRouter und einer virtuellen Uhr deterministisch testbar sind.

use std::fmt;
use std::time::{Duration, Instant};

/// Zustand eines Modells laut `GET /models` (llama.cpp b12977).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelState {
    Downloading,
    Incomplete,
    Downloaded,
    Unloaded,
    Loading,
    Loaded,
    Sleeping,
    Unknown(String),
}

impl ModelState {
    pub fn parse(raw: &str) -> Self {
        match raw {
            "downloading" => Self::Downloading,
            "incomplete" => Self::Incomplete,
            "downloaded" => Self::Downloaded,
            "unloaded" => Self::Unloaded,
            "loading" => Self::Loading,
            "loaded" => Self::Loaded,
            "sleeping" => Self::Sleeping,
            other => Self::Unknown(other.to_owned()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Downloading => "downloading",
            Self::Incomplete => "incomplete",
            Self::Downloaded => "downloaded",
            Self::Unloaded => "unloaded",
            Self::Loading => "loading",
            Self::Loaded => "loaded",
            Self::Sleeping => "sleeping",
            Self::Unknown(raw) => raw,
        }
    }

    /// Vom Router als laufend gezählt (`is_running()` in `server-models.h`).
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Loading | Self::Loaded | Self::Sleeping)
    }

    pub fn is_loaded(&self) -> bool {
        matches!(self, Self::Loaded)
    }
}

/// Ein Modell aus dem Router-Bestand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelEntry {
    pub id: String,
    pub aliases: Vec<String>,
    pub state: ModelState,
    pub failed: bool,
    pub exit_code: Option<i64>,
}

/// Bestand und Zustände aus einer erfolgreichen `GET /models`-Antwort.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub models: Vec<ModelEntry>,
}

impl Snapshot {
    pub fn new(models: Vec<ModelEntry>) -> Self {
        Self { models }
    }

    pub fn active_models(&self) -> Vec<&ModelEntry> {
        self.models
            .iter()
            .filter(|model| model.state.is_active())
            .collect()
    }

    pub fn unknown_models(&self) -> Vec<&ModelEntry> {
        self.models
            .iter()
            .filter(|model| matches!(model.state, ModelState::Unknown(_)))
            .collect()
    }

    pub fn has_unknown_states(&self) -> bool {
        self.models
            .iter()
            .any(|model| matches!(model.state, ModelState::Unknown(_)))
    }

    pub fn model(&self, id: &str) -> Option<&ModelEntry> {
        self.models.iter().find(|model| model.id == id)
    }

    /// Löst einen Modellnamen wie der Router auf: zuerst exakte ID, dann Aliase.
    pub fn resolve_target(&self, requested: &str) -> Result<&ModelEntry, ResolveError> {
        if let Some(model) = self.models.iter().find(|model| model.id == requested) {
            return Ok(model);
        }

        let matches: Vec<&ModelEntry> = self
            .models
            .iter()
            .filter(|model| model.aliases.iter().any(|alias| alias == requested))
            .collect();

        match matches.as_slice() {
            [] => Err(ResolveError::NotFound),
            [only] => Ok(only),
            many => Err(ResolveError::Ambiguous(
                many.iter().map(|model| model.id.clone()).collect(),
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    NotFound,
    Ambiguous(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendError {
    Timeout(String),
    Transport(String),
    Http {
        status: u16,
        message: Option<String>,
    },
    Protocol(String),
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout(detail) => write!(f, "Zeitüberschreitung: {detail}"),
            Self::Transport(detail) => write!(f, "Verbindungsfehler: {detail}"),
            Self::Http { status, message } => match message {
                Some(message) => write!(f, "HTTP {status}: {message}"),
                None => write!(f, "HTTP {status}"),
            },
            Self::Protocol(detail) => write!(f, "Unerwartete Router-Antwort: {detail}"),
        }
    }
}

impl std::error::Error for BackendError {}

/// Minimale Router-Schnittstelle, die die Anwendungslogik benötigt.
pub trait RouterBackend {
    fn fetch_snapshot(&self) -> Result<Snapshot, BackendError>;
    fn load_model(&self, model_id: &str) -> Result<(), BackendError>;
    fn unload_model(&self, model_id: &str) -> Result<(), BackendError>;
    /// Lässt den Router seine `models.ini` neu einlesen. Aktive Modelle, deren
    /// Einträge sich geändert haben, entlädt der Router dabei.
    fn reload_models(&self) -> Result<Snapshot, BackendError>;
}

/// Abstraktion über monotone Zeit und Warten für deterministische Tests.
pub trait Clock {
    fn now(&self) -> Duration;
    fn sleep(&self, duration: Duration);
}

#[derive(Debug)]
pub struct SystemClock {
    origin: Instant,
}

impl SystemClock {
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.origin.elapsed()
    }

    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwitchOptions {
    pub wait_timeout: Duration,
    pub poll_interval: Duration,
}

impl Default for SwitchOptions {
    fn default() -> Self {
        Self {
            wait_timeout: Duration::from_secs(300),
            poll_interval: Duration::from_millis(500),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Preflight,
    UnloadRequest,
    UnloadConfirm,
    LoadRequest,
    LoadConfirm,
    ReloadRequest,
    ReloadConfirm,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Preflight => "Vorprüfung",
            Self::UnloadRequest => "Entladen anfordern",
            Self::UnloadConfirm => "Entladen bestätigen",
            Self::LoadRequest => "Laden anfordern",
            Self::LoadConfirm => "Laden bestätigen",
            Self::ReloadRequest => "Neueinlesen anfordern",
            Self::ReloadConfirm => "Neueinlesen bestätigen",
        }
    }
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    UnknownTarget,
    StatusUnavailable,
    InvalidState,
    RequestFailed,
    Unconfirmed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchFailure {
    pub phase: Phase,
    pub kind: FailureKind,
    /// Menschenlesbare Beschreibung ohne Secrets.
    pub detail: String,
    /// Letzter vollständig bekannter Zustand aus einer erfolgreichen Abfrage.
    pub last_confirmed: Option<Snapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchOutcome {
    Switched {
        previous: Option<String>,
        target: String,
        snapshot: Snapshot,
    },
    AlreadyLoaded {
        target: String,
        snapshot: Snapshot,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnloadOutcome {
    Unloaded { target: String, snapshot: Snapshot },
    NotLoaded { target: String, snapshot: Snapshot },
}

/// Was nach dem Neueinlesen im Bestand zu sehen sein muss.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReloadExpectation {
    /// Das Modell ist neu und muss erscheinen.
    Listed(String),
    /// Das Modell wurde entfernt und darf nicht mehr erscheinen.
    Removed(String),
}

impl ReloadExpectation {
    fn mismatch(&self, snapshot: &Snapshot) -> Option<String> {
        match self {
            Self::Listed(id) if snapshot.model(id).is_none() => {
                Some(format!("Modell '{id}' fehlt weiterhin im Router-Bestand"))
            }
            Self::Removed(id) if snapshot.model(id).is_some() => {
                Some(format!("Modell '{id}' steht weiterhin im Router-Bestand"))
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReloadOutcome {
    pub snapshot: Snapshot,
    /// Modelle, die vorher aktiv waren und es danach nicht mehr sind.
    pub unloaded: Vec<String>,
}

struct ConfirmFailure {
    detail: String,
    last_confirmed: Option<Snapshot>,
}

/// Koordiniert Status und Modellwechsel auf Basis eines [`RouterBackend`].
pub struct Manager<'a, B: ?Sized, C: ?Sized> {
    backend: &'a B,
    clock: &'a C,
    options: SwitchOptions,
}

impl<'a, B: RouterBackend + ?Sized, C: Clock + ?Sized> Manager<'a, B, C> {
    pub fn new(backend: &'a B, clock: &'a C, options: SwitchOptions) -> Self {
        Self {
            backend,
            clock,
            options,
        }
    }

    /// Liest Bestand und Zustand direkt aus dem Router.
    pub fn status(&self) -> Result<Snapshot, BackendError> {
        self.backend.fetch_snapshot()
    }

    /// Wechselt bestätigt auf `requested`.
    ///
    /// Ablauf: Vorprüfung gegen den Router-Bestand, optional bisheriges Modell
    /// entladen und bestätigen, Ziel laden und Endzustand bestätigen. Nach
    /// einem Timeout einer zustandsändernden Anfrage wird nur beobachtet und
    /// die Anfrage nie wiederholt.
    pub fn switch(&self, requested: &str) -> Result<SwitchOutcome, SwitchFailure> {
        self.switch_observed(requested, |_| {})
    }

    /// Wie [`Manager::switch`], meldet aber jede beginnende [`Phase`] an `on_phase`.
    ///
    /// Die Rückrufe dienen nur der Anzeige (z. B. in der TUI) und ändern nichts
    /// an Ablauf, Validierung oder Bestätigungsregeln.
    pub fn switch_observed<F>(
        &self,
        requested: &str,
        mut on_phase: F,
    ) -> Result<SwitchOutcome, SwitchFailure>
    where
        F: FnMut(Phase),
    {
        on_phase(Phase::Preflight);
        let preflight = match self.backend.fetch_snapshot() {
            Ok(snapshot) => snapshot,
            Err(error) => {
                return Err(failure(
                    Phase::Preflight,
                    FailureKind::StatusUnavailable,
                    format!("Statusabfrage fehlgeschlagen: {error}"),
                    None,
                ));
            }
        };

        if preflight.has_unknown_states() {
            return Err(failure(
                Phase::Preflight,
                FailureKind::StatusUnavailable,
                format!(
                    "Router meldet unbekannte Modellzustände: {}",
                    describe_unknown(&preflight)
                ),
                None,
            ));
        }

        let mut last_confirmed = Some(preflight.clone());
        let target = match preflight.resolve_target(requested) {
            Ok(model) => model.clone(),
            Err(ResolveError::NotFound) => {
                return Err(failure(
                    Phase::Preflight,
                    FailureKind::UnknownTarget,
                    format!(
                        "Unbekanntes Zielmodell '{requested}'. Verfügbar: {}",
                        describe_available(&preflight)
                    ),
                    last_confirmed,
                ));
            }
            Err(ResolveError::Ambiguous(ids)) => {
                return Err(failure(
                    Phase::Preflight,
                    FailureKind::UnknownTarget,
                    format!(
                        "Zielbezeichnung '{requested}' ist mehrdeutig: {}",
                        ids.join(", ")
                    ),
                    last_confirmed,
                ));
            }
        };

        let active = preflight.active_models();
        if target.state.is_loaded() {
            if active.len() == 1 && active[0].id == target.id {
                return Ok(SwitchOutcome::AlreadyLoaded {
                    target: target.id,
                    snapshot: preflight,
                });
            }
            return Err(failure(
                Phase::Preflight,
                FailureKind::InvalidState,
                format!(
                    "Zielmodell '{}' ist geladen, aber es sind weitere Modelle aktiv ({}); nichts geändert.",
                    target.id,
                    describe_active(&preflight)
                ),
                last_confirmed,
            ));
        }

        if target.state != ModelState::Unloaded {
            return Err(failure(
                Phase::Preflight,
                FailureKind::InvalidState,
                format!(
                    "Zielmodell '{}' kann nicht geladen werden: Zustand ist '{}', erwartet wird 'unloaded' oder 'loaded'. Es wurde nichts geändert.",
                    target.id,
                    target.state.as_str()
                ),
                last_confirmed,
            ));
        }

        if active.len() > 1 {
            return Err(failure(
                Phase::Preflight,
                FailureKind::InvalidState,
                format!(
                    "Mehrere Modelle sind aktiv ({}); es wurde nichts geändert.",
                    describe_active(&preflight)
                ),
                last_confirmed,
            ));
        }

        let previous = active.first().map(|model| model.id.clone());

        if let Some(previous_id) = previous.clone() {
            self.unload_step(&previous_id, &mut last_confirmed, &mut on_phase)?;
        }

        on_phase(Phase::LoadRequest);
        match self.backend.load_model(&target.id) {
            Ok(()) => {
                on_phase(Phase::LoadConfirm);
                match self.confirm_loaded(&target.id, None) {
                    Ok(snapshot) => Ok(SwitchOutcome::Switched {
                        previous,
                        target: target.id,
                        snapshot,
                    }),
                    Err(confirm) => Err(failure(
                        Phase::LoadConfirm,
                        FailureKind::Unconfirmed,
                        confirm.detail,
                        confirm.last_confirmed.or(last_confirmed),
                    )),
                }
            }
            Err(BackendError::Timeout(detail)) => {
                let context = format!(
                    "Lade-Anfrage für '{}' lief in eine Zeitüberschreitung ({detail})",
                    target.id
                );
                on_phase(Phase::LoadConfirm);
                match self.confirm_loaded(&target.id, Some(&context)) {
                    Ok(snapshot) => Ok(SwitchOutcome::Switched {
                        previous,
                        target: target.id,
                        snapshot,
                    }),
                    Err(confirm) => Err(failure(
                        Phase::LoadConfirm,
                        FailureKind::Unconfirmed,
                        confirm.detail,
                        confirm.last_confirmed.or(last_confirmed),
                    )),
                }
            }
            Err(error) => {
                let refreshed = self.refreshed_snapshot(&mut last_confirmed);
                let suffix = if refreshed {
                    ""
                } else {
                    "; anschließende Statusabfrage lieferte keinen bestätigten Zustand"
                };
                Err(failure(
                    Phase::LoadRequest,
                    FailureKind::RequestFailed,
                    format!("Laden von '{}' fehlgeschlagen: {error}{suffix}", target.id),
                    last_confirmed,
                ))
            }
        }
    }

    /// Entlädt `model_id` bestätigt; ist das Modell nicht geladen, wird nichts geändert.
    pub fn unload(&self, model_id: &str) -> Result<UnloadOutcome, SwitchFailure> {
        self.unload_observed(model_id, |_| {})
    }

    /// Wie [`Manager::unload`], meldet aber jede beginnende [`Phase`] an `on_phase`.
    pub fn unload_observed<F>(
        &self,
        model_id: &str,
        mut on_phase: F,
    ) -> Result<UnloadOutcome, SwitchFailure>
    where
        F: FnMut(Phase),
    {
        on_phase(Phase::Preflight);
        let preflight = match self.backend.fetch_snapshot() {
            Ok(snapshot) => snapshot,
            Err(error) => {
                return Err(failure(
                    Phase::Preflight,
                    FailureKind::StatusUnavailable,
                    format!("Statusabfrage fehlgeschlagen: {error}"),
                    None,
                ));
            }
        };

        if preflight.has_unknown_states() {
            return Err(failure(
                Phase::Preflight,
                FailureKind::StatusUnavailable,
                format!(
                    "Router meldet unbekannte Modellzustände: {}",
                    describe_unknown(&preflight)
                ),
                None,
            ));
        }

        let mut last_confirmed = Some(preflight.clone());
        let target = match preflight.resolve_target(model_id) {
            Ok(model) => model.clone(),
            Err(ResolveError::NotFound) => {
                return Err(failure(
                    Phase::Preflight,
                    FailureKind::UnknownTarget,
                    format!(
                        "Unbekanntes Modell '{model_id}'. Verfügbar: {}",
                        describe_available(&preflight)
                    ),
                    last_confirmed,
                ));
            }
            Err(ResolveError::Ambiguous(ids)) => {
                return Err(failure(
                    Phase::Preflight,
                    FailureKind::UnknownTarget,
                    format!(
                        "Modellbezeichnung '{model_id}' ist mehrdeutig: {}",
                        ids.join(", ")
                    ),
                    last_confirmed,
                ));
            }
        };

        if !target.state.is_active() {
            return Ok(UnloadOutcome::NotLoaded {
                target: target.id,
                snapshot: preflight,
            });
        }

        let active = preflight.active_models();
        if active.len() > 1 {
            return Err(failure(
                Phase::Preflight,
                FailureKind::InvalidState,
                format!(
                    "Mehrere Modelle sind aktiv ({}); es wurde nichts geändert.",
                    describe_active(&preflight)
                ),
                last_confirmed,
            ));
        }

        let previous = target.id.clone();
        self.unload_step(&previous, &mut last_confirmed, &mut on_phase)?;
        let snapshot = last_confirmed.unwrap_or(preflight);
        Ok(UnloadOutcome::Unloaded {
            target: previous,
            snapshot,
        })
    }

    /// Entlädt ein Modell und bestätigt den entladenen Zustand. Bei Timeout wird
    /// nur beobachtet, nie erneut entladen.
    fn unload_step<F>(
        &self,
        model_id: &str,
        last_confirmed: &mut Option<Snapshot>,
        on_phase: &mut F,
    ) -> Result<(), SwitchFailure>
    where
        F: FnMut(Phase),
    {
        on_phase(Phase::UnloadRequest);
        match self.backend.unload_model(model_id) {
            Ok(()) => {
                on_phase(Phase::UnloadConfirm);
                match self.confirm_unloaded(model_id, None) {
                    Ok(snapshot) => *last_confirmed = Some(snapshot),
                    Err(confirm) => {
                        return Err(failure(
                            Phase::UnloadConfirm,
                            FailureKind::Unconfirmed,
                            confirm.detail,
                            confirm.last_confirmed.or(last_confirmed.clone()),
                        ));
                    }
                }
            }
            Err(BackendError::Timeout(detail)) => {
                let context = format!(
                    "Entlade-Anfrage für '{model_id}' lief in eine Zeitüberschreitung ({detail})"
                );
                on_phase(Phase::UnloadConfirm);
                match self.confirm_unloaded(model_id, Some(&context)) {
                    Ok(snapshot) => *last_confirmed = Some(snapshot),
                    Err(confirm) => {
                        return Err(failure(
                            Phase::UnloadConfirm,
                            FailureKind::Unconfirmed,
                            confirm.detail,
                            confirm.last_confirmed.or(last_confirmed.clone()),
                        ));
                    }
                }
            }
            Err(error) => {
                let refreshed = self.refreshed_snapshot(last_confirmed);
                let suffix = if refreshed {
                    ""
                } else {
                    "; anschließende Statusabfrage lieferte keinen bestätigten Zustand"
                };
                return Err(failure(
                    Phase::UnloadRequest,
                    FailureKind::RequestFailed,
                    format!("Entladen von '{model_id}' fehlgeschlagen: {error}{suffix}"),
                    last_confirmed.clone(),
                ));
            }
        }
        Ok(())
    }

    /// Lässt den Router seine Modellliste neu einlesen und bestätigt das Ergebnis
    /// mit einer frischen Abfrage. Jede beginnende [`Phase`] geht an `on_phase`.
    ///
    /// Der Router antwortet erst, wenn geänderte aktive Modelle entladen sind.
    /// Nach einer Zeitüberschreitung wird deshalb nur beobachtet, nie wiederholt.
    pub fn reload_observed<F>(
        &self,
        expected: Option<&ReloadExpectation>,
        mut on_phase: F,
    ) -> Result<ReloadOutcome, SwitchFailure>
    where
        F: FnMut(Phase),
    {
        on_phase(Phase::Preflight);
        let before = self.backend.fetch_snapshot().map_err(|error| {
            failure(
                Phase::Preflight,
                FailureKind::StatusUnavailable,
                format!("Statusabfrage fehlgeschlagen: {error}"),
                None,
            )
        })?;

        on_phase(Phase::ReloadRequest);
        let timed_out = match self.backend.reload_models() {
            Ok(_) => None,
            Err(BackendError::Timeout(detail)) => Some(format!(
                "Neueinlesen lief in eine Zeitüberschreitung ({detail})"
            )),
            Err(error) => {
                let mut last_confirmed = Some(before);
                self.refreshed_snapshot(&mut last_confirmed);
                return Err(failure(
                    Phase::ReloadRequest,
                    FailureKind::RequestFailed,
                    error.to_string(),
                    last_confirmed,
                ));
            }
        };

        on_phase(Phase::ReloadConfirm);
        self.confirm_reloaded(&before, expected, timed_out.as_deref())
            .map_err(|confirm| {
                failure(
                    Phase::ReloadConfirm,
                    FailureKind::Unconfirmed,
                    confirm.detail,
                    confirm.last_confirmed.or(Some(before)),
                )
            })
    }

    /// `timed_out` beschreibt eine Zeitüberschreitung der Anfrage; nur dann wird
    /// auf das Ergebnis gewartet, sonst muss es sofort stimmen.
    fn confirm_reloaded(
        &self,
        before: &Snapshot,
        expected: Option<&ReloadExpectation>,
        timed_out: Option<&str>,
    ) -> Result<ReloadOutcome, ConfirmFailure> {
        let start = self.clock.now();
        let mut last_success = None;
        loop {
            let (mismatch, last_read_error) = match self.backend.fetch_snapshot() {
                Ok(snapshot) => {
                    let unloaded = no_longer_active(before, &snapshot);
                    let mismatch = match expected {
                        Some(expected) => expected.mismatch(&snapshot),
                        // Ohne Erwartung zeigt nach einer Zeitüberschreitung nur
                        // ein entladenes Modell, dass der Router fertig wurde.
                        None if timed_out.is_some() && unloaded.is_empty() => {
                            Some("keine Änderung am Bestand beobachtet".to_owned())
                        }
                        None => None,
                    };
                    let Some(mismatch) = mismatch else {
                        return Ok(ReloadOutcome { snapshot, unloaded });
                    };
                    last_success = Some(snapshot);
                    if timed_out.is_none() {
                        return Err(ConfirmFailure {
                            detail: mismatch,
                            last_confirmed: last_success,
                        });
                    }
                    (mismatch, None)
                }
                Err(error) => (String::new(), Some(error.to_string())),
            };
            if let Some(detail) = self.check_timeout(
                start,
                timed_out,
                last_read_error.as_deref(),
                &mismatch,
                "Modellliste neu eingelesen",
            ) {
                return Err(ConfirmFailure {
                    detail,
                    last_confirmed: last_success,
                });
            }
            self.wait_step(start);
        }
    }

    /// Holt nach einem Anfragefehler einmal den Status, ohne die Aktion zu wiederholen.
    fn refreshed_snapshot(&self, last_confirmed: &mut Option<Snapshot>) -> bool {
        match self.backend.fetch_snapshot() {
            Ok(snapshot) if !snapshot.has_unknown_states() => {
                *last_confirmed = Some(snapshot);
                true
            }
            _ => false,
        }
    }

    fn confirm_unloaded(
        &self,
        previous_id: &str,
        context: Option<&str>,
    ) -> Result<Snapshot, ConfirmFailure> {
        let start = self.clock.now();
        let mut last_success: Option<Snapshot> = None;
        let mut last_read_error: Option<String>;
        let mut mismatch = String::from("noch kein Status beobachtet");

        loop {
            match self.backend.fetch_snapshot() {
                Ok(snapshot) => {
                    last_read_error = None;
                    if snapshot.has_unknown_states() {
                        mismatch = format!(
                            "Router meldet unbekannte Modellzustände: {}",
                            describe_unknown(&snapshot)
                        );
                    } else {
                        last_success = Some(snapshot.clone());
                        let active = snapshot.active_models();
                        if active.is_empty() {
                            return Ok(snapshot);
                        }
                        let unexpected: Vec<&ModelEntry> = active
                            .iter()
                            .copied()
                            .filter(|model| model.id != previous_id)
                            .collect();
                        if !unexpected.is_empty() {
                            let message = format!(
                                "Unerwartetes Modell nach dem Entladen aktiv: {}; es wird nichts weiter geändert.",
                                describe_entries(&unexpected)
                            );
                            return Err(ConfirmFailure {
                                detail: with_context(context, &message),
                                last_confirmed: Some(snapshot),
                            });
                        }
                        mismatch = format!(
                            "'{previous_id}' ist noch nicht entladen; aktiv: {}",
                            describe_active(&snapshot)
                        );
                    }
                }
                Err(error) => {
                    last_read_error = Some(error.to_string());
                }
            }

            if let Some(failure) = self.check_timeout(
                start,
                context,
                last_read_error.as_deref(),
                &mismatch,
                "kein Modell aktiv",
            ) {
                return Err(ConfirmFailure {
                    detail: failure,
                    last_confirmed: last_success,
                });
            }
            self.wait_step(start);
        }
    }

    fn confirm_loaded(
        &self,
        target_id: &str,
        context: Option<&str>,
    ) -> Result<Snapshot, ConfirmFailure> {
        let start = self.clock.now();
        let mut last_success: Option<Snapshot> = None;
        let mut last_read_error: Option<String>;
        let mut mismatch = String::from("noch kein Status beobachtet");

        loop {
            match self.backend.fetch_snapshot() {
                Ok(snapshot) => {
                    last_read_error = None;
                    if snapshot.has_unknown_states() {
                        mismatch = format!(
                            "Router meldet unbekannte Modellzustände: {}",
                            describe_unknown(&snapshot)
                        );
                    } else {
                        last_success = Some(snapshot.clone());
                        let active = snapshot.active_models();
                        let others: Vec<&ModelEntry> = active
                            .iter()
                            .copied()
                            .filter(|model| model.id != target_id)
                            .collect();
                        if !others.is_empty() {
                            let message = format!(
                                "Unerwartetes weiteres Modell aktiv: {}; kein Ausweichen, es wird nichts weiter geändert.",
                                describe_entries(&others)
                            );
                            return Err(ConfirmFailure {
                                detail: with_context(context, &message),
                                last_confirmed: Some(snapshot),
                            });
                        }

                        match snapshot.model(target_id) {
                            Some(entry) if entry.state.is_loaded() => return Ok(snapshot),
                            Some(entry) if entry.state == ModelState::Unloaded && entry.failed => {
                                let message = match entry.exit_code {
                                    Some(code) => format!(
                                        "Laden von '{target_id}' fehlgeschlagen (exit_code {code})."
                                    ),
                                    None => format!("Laden von '{target_id}' fehlgeschlagen."),
                                };
                                return Err(ConfirmFailure {
                                    detail: with_context(context, &message),
                                    last_confirmed: Some(snapshot),
                                });
                            }
                            Some(entry) => {
                                mismatch = format!(
                                    "Zielmodell '{target_id}' hat Zustand '{}', erwartet 'loaded'",
                                    entry.state.as_str()
                                );
                            }
                            None => {
                                mismatch = format!(
                                    "Zielmodell '{target_id}' ist nicht mehr im Router-Bestand"
                                );
                            }
                        }
                    }
                }
                Err(error) => {
                    last_read_error = Some(error.to_string());
                }
            }

            if let Some(failure) = self.check_timeout(
                start,
                context,
                last_read_error.as_deref(),
                &mismatch,
                &format!("'{target_id}' ist geladen"),
            ) {
                return Err(ConfirmFailure {
                    detail: failure,
                    last_confirmed: last_success,
                });
            }
            self.wait_step(start);
        }
    }

    fn check_timeout(
        &self,
        start: Duration,
        context: Option<&str>,
        last_read_error: Option<&str>,
        mismatch: &str,
        expected: &str,
    ) -> Option<String> {
        let elapsed = self.clock.now().saturating_sub(start);
        if elapsed < self.options.wait_timeout {
            return None;
        }

        let reason = match last_read_error {
            Some(error) => format!("letzte Statusabfrage fehlgeschlagen: {error}"),
            None => mismatch.to_owned(),
        };
        let message = format!(
            "Zustand '{expected}' wurde innerhalb von {} ms nicht bestätigt: {reason}",
            self.options.wait_timeout.as_millis()
        );
        Some(with_context(context, &message))
    }

    fn wait_step(&self, start: Duration) {
        let elapsed = self.clock.now().saturating_sub(start);
        let remaining = self.options.wait_timeout.saturating_sub(elapsed);
        if remaining.is_zero() {
            return;
        }
        let step = if self.options.poll_interval.is_zero() {
            Duration::from_millis(1)
        } else {
            self.options.poll_interval
        };
        self.clock.sleep(step.min(remaining));
    }
}

fn failure(
    phase: Phase,
    kind: FailureKind,
    detail: String,
    last_confirmed: Option<Snapshot>,
) -> SwitchFailure {
    SwitchFailure {
        phase,
        kind,
        detail,
        last_confirmed,
    }
}

fn no_longer_active(before: &Snapshot, after: &Snapshot) -> Vec<String> {
    before
        .active_models()
        .into_iter()
        .filter(|model| {
            after
                .model(&model.id)
                .is_none_or(|now| !now.state.is_active())
        })
        .map(|model| model.id.clone())
        .collect()
}

fn with_context(context: Option<&str>, message: &str) -> String {
    match context {
        Some(context) => format!("{context}; {message}"),
        None => message.to_owned(),
    }
}

fn describe_entries(entries: &[&ModelEntry]) -> String {
    entries
        .iter()
        .map(|model| format!("{} ({})", model.id, model.state.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn describe_active(snapshot: &Snapshot) -> String {
    let active = snapshot.active_models();
    if active.is_empty() {
        "keines".to_owned()
    } else {
        describe_entries(&active)
    }
}

fn describe_unknown(snapshot: &Snapshot) -> String {
    describe_entries(&snapshot.unknown_models())
}

fn describe_available(snapshot: &Snapshot) -> String {
    if snapshot.models.is_empty() {
        "(keine Modelle im Bestand)".to_owned()
    } else {
        snapshot
            .models
            .iter()
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}
