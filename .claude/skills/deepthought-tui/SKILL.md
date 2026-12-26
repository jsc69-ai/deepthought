---
name: deepthought-tui
description: Muster und Fallstricke der DeepThought-TUI (ratatui 0.30, ohne Async). Verwenden beim Ändern oder Ergänzen von Dateien unter src/tui/, etwa neue Ansicht, Dialog, Taste, Maus-Klickfläche, Hintergrund-Worker, Layout oder Render-Test.
---

# DeepThought-TUI

Ergänzt AGENTS.md; dortige Regeln gelten weiter.

## Grundregeln

- `ratatui` 0.30 mit crossterm aus `ratatui::crossterm`. Keine Async-Runtime. Neue Abhängigkeiten (auch Widget-Crates) nur, wenn wirklich erforderlich oder deutlich vereinfachend (Regel in AGENTS.md).
- Beim Zeichnen keine Datei-, Netz- oder Prozesszugriffe. Alles Langsame läuft in einem benannten `std::thread`.
- Oberflächentexte sind deutsch.
- Terminalmodi nur über einen Wächter einschalten (`terminal.rs`), damit sie auch nach einem Panic zurückgesetzt werden.
- Externe Zeichenketten (Router, HuggingFace, Konfigurationsdateien) vor der Anzeige durch `sanitize_cell` schicken. Keine Schlüssel oder Token anzeigen.

## Wo was liegt

| Ordner in `src/tui/` | Inhalt |
| --- | --- |
| `main_view/` | Modellliste, Aktionen, Modellwechsel, Tasten, Maus, Scrollbalken |
| `config/` | Parameterlisten, Bearbeiten, Entfernen, Auswahl neuer Parameter (`picker`) |
| `delete/` | Modell löschen |
| `download/` | HuggingFace; Tasten und Inhalt je Phase |
| `bench/` | Benchmark: Testauswahl, Lauf, Ergebnistabelle; `BenchKind` trennt Geschwindigkeit und Richtigkeit |
| `telemetry/` | Telemetrie-Ansicht |
| `simulation/` | alle Abweichungen mit `--simulation` |
| Wurzel | `screen`, `state`, `types`, `events`, `event_loop`, `tabs`, `layout`, `widgets`, `theme`, `worker`, `terminal` |

Neuen Code in den Ordner der Funktion legen. Aufgeteilt wird nach Aufgaben, nie wegen der Länge. `pub(super)` gilt im Ordner, `pub(in crate::tui)` für die übrige TUI. Ein neues Untermodul in dessen `mod.rs` eintragen.

## Erst nachsehen, dann selbst bauen

| Bedarf | Baustein |
| --- | --- |
| Stil mit fester Bedeutung | `theme::muted`, `accent_bold`, `warning`, `error_bold`, `highlight`, `button`, … |
| Rahmen, Rahmenfarbe | `panel_block`, `theme::border` |
| Balken, Verlaufsdiagramm | `draw_meter`, `draw_area_chart` |
| Zeile, „Beschriftung: Wert“, Fehlerzeile | `styled_line`, `labeled_line`, `push_error` |
| Tastenhinweise umbrechen und betonen, Zeilenbedarf eines Texts | `hint_lines`, `wrap_hints`, `estimate_wrapped_lines` |
| Fußzeile, Terminal zu klein | `draw_footer`, `draw_too_small` |
| Dialog mit zwei Schaltflächen | `draw_dialog_popup`, `popup_area`, `popup_button_rects` |
| Zeilen untereinander in einer Fläche | `RowStack` |
| Liste mit Pfeilen, `j`/`k`, `Pos1`, `Ende` | `moved_selection` |
| Scrollbalken, Klick darauf | `draw_table_scrollbar`, `scrollbar_jump` |
| Langer Text zum Blättern: umbrechen, Feld mit Scrollbalken | `wrap_text`, Muster in `bench/panel.rs` |
| Hintergrundthread | `spawn_worker` |
| Externe Zeichenketten | `sanitize_cell` |

- Ab der zweiten gleichen Stelle einen Baustein anlegen; für Einmalfälle keinen.
- Keine `Style::new().fg(..)` für Farben mit fester Bedeutung. Farben, die nur Bereiche unterscheiden, bleiben dort.
- Farben nur als Namen (`Color::Cyan` usw.) setzen: `theme::apply` ersetzt sie nach dem Zeichnen je nach Terminal durch 24-Bit- oder 256-Farben-Töne (`ColorDepth`). Verläufe nur über `theme::gradient`/`theme::shade`. Tests laufen mit 16 Farben und sehen die Namen.
- Eigene `Widget`-Typen nur, wenn ein Teil eigenen Zustand oder einen klaren Vertrag hat; sonst genügt eine Zeichenfunktion.

## Bedienung

- Jede genannte Taste muss funktionieren; Fußzeilen kurz und passend zum Zustand.
- Auswahl und Fehler nicht nur durch Farbe kennzeichnen.
- Leere, ladende und fehlerhafte Zustände ausdrücklich darstellen.

## Datenfluss

Taste/Maus → `TuiState` ändert Zustand und liefert `UiAction` → `event_loop.rs` führt die Aktion aus und startet ggf. einen Worker → Worker sendet `WorkerEvent` → `handle_worker_event` (`events.rs`) übernimmt das Ergebnis.

- Handler in `TuiState` starten selbst keine Threads. So bleiben sie ohne Terminal testbar.
- Abfragen tragen eine Sequenznummer (`seq`). Ergebnisse mit veralteter Nummer oder zu einer überholten Phase werden verworfen. Download und Benchmark laufen bei geschlossenem Tab weiter; ihre Ergebnisse nie von `view` abhängig machen.
- Scheitert der Thread-Start, muss der Zustand aus „läuft“ zurück (Fehlermeldung anzeigen).
- Modellwechsel und Entladen laufen nur über `Manager` mit `SwitchLock`, nach Bestätigungsdialog. Löschen hält dieselbe Sperre (`spawn_delete`). Solange `input_blocked` gilt (`active_operation` oder `deleting`), werden Eingaben ignoriert.

- Messwerte laufen in Hauptfenster und Telemetrie-Ansicht (`telemetry_visible`); `/slots` im Hauptfenster nur während laufender Anfragen, weil es schlafende Modelle weckt. `/metrics` zählt erzeugte Token erst am Ende einer Antwort; laufender Durchsatz kommt aus den Slots.
- Ein laufender Benchmark (`bench.busy()`) sperrt Modellwechsel, Löschen und Neueinlesen (`blocked_by_bench`); er hält die Wechselsperre. Solange er läuft, auch bei der Richtigkeitsprüfung, keine Anfrage an den Router senden (`TelemetryScope::HostOnly`).
- Nach jeder Änderung an `models.ini` `request_reload` aufrufen; den Rest erledigen Ereignisschleife und `apply_reload_result`. Worker geben die Sperre frei, bevor sie ihr Ergebnis senden, sonst scheitert der Folgevorgang.

## Tabs (`tabs.rs`)

- Zeile 0 gehört der Tab-Leiste; Ansichten lassen sie frei und liefern nur `Screen::status`.
- Ansicht nur über `switch_view` wechseln. `modal_open` nennt die Dialoge der sichtbaren Ansicht, `tabs_locked` zusätzlich laufende Vorgänge.
- Ansichten liefern `UiAction::Quit`; `request_quit` fragt nach, solange `unfinished_work` etwas meldet. Neue Hintergrundarbeit dort, in `tab_badge` und mit `mark_finished` eintragen.

## Neue Vollbild-Ansicht

1. Variante in `ActiveView` (`types.rs`), Eintrag in `TABS` (`tabs.rs`).
2. Typ mit `impl Screen` und Auswahl in `active_screen` (`screen.rs`).
3. `*_open()`-Abfrage ergänzen und prüfen, ob `auto_refresh_allowed` (`state.rs`) die Ansicht ausschließen muss.
4. Wartezeit (`timeout`) in `event_loop.rs` prüfen.
5. Zu-klein-Fall behandeln: global gilt `MIN_WIDTH` x `MIN_HEIGHT`, eine Ansicht kann mehr verlangen (siehe Telemetrie).
6. Footer mit Tasten, `Esc` führt zurück, `Ctrl+C` wird behandelt.

## Neuer Dialog

Ein Dialog muss an allen Stellen berücksichtigt werden, sonst reagiert dahinter die Hauptansicht:

- Tasten: eigener Zweig oben in `handle_main_key`, vor den globalen Tasten.
- Klick: eigener Zweig oben in `handle_mouse_click`.
- `dialog_open` (`state.rs`) im Hauptfenster, sonst `modal_open` (`tabs.rs`): steuert Aktualisierung, Wartezeit, Mausrad und Ziehen. Fehlt ein Dialog dort, dreht die Schleife ohne Pause.
- Tasten und Klicks des Dialogs gehören in sein eigenes Modul.

Mausrad: Hat der Dialog eine Liste, braucht er einen Zweig in `handle_mouse_scroll` vor der `dialog_open`-Abfrage. Liegt ein zweiter Dialog darüber (Werteingabe über der Parameterauswahl), kommt der obere in Tasten, Klicks und Zeichnen zuerst; `Esc` führt zum unteren zurück.

In Fenstern mit Suchfeld gehören alle Buchstaben der Suche, auch `j`/`k`; dort deshalb kein `moved_selection`.

Zeichnen mit `draw_dialog_popup`. Löschendes braucht eine Bestätigung mit `y` oder Klick, nie mit Enter. Für die Klickflächen `popup_button_rects` mit **denselben** Label-Konstanten verwenden wie beim Zeichnen.

## Maus und Layout

- Zeichnen und Hit-Testing rechnen aus derselben Funktion (`UiLayout::compute`, `*_popup_area`, `*_button_rect`). Nie Koordinaten doppelt pflegen.
- `table_row_at` setzt Rahmen plus Kopfzeile voraus.
- Jede Mausaktion braucht auch einen Tastaturweg.
- Reaktionszeit: Die Ereignisschleife arbeitet wartende Eingaben gemeinsam ab und zeichnet danach einmal; nur vor Klicks muss das Bild aktuell sein (`needs_current_frame`). `EnableMouse` statt `EnableMouseCapture` verwenden, sonst kommt jede Mausbewegung an. `crossterm` liest nur 1024 Byte auf einmal, der Rest wartet auf die nächste Eingabe; Eingaben also nie anstauen lassen.
- `ratatui` braucht das Feature `layout-cache`: Ohne kostet jedes `UiLayout::compute` Millisekunden.

## Simulation (`--simulation`)

- Die Betriebsart ist `RunMode` (`TuiOptions::mode`, `TuiState::mode`). Ansichten verzweigen nicht selbst: Titel, Meldungen und Texte kommen aus `tui/simulation/mod.rs` (`title`, `file_change_notice`, `download_texts`, `spawn_download`). Neue Abweichungen dort ergänzen.
- Neue Funktionen, die schreiben, löschen, herunterladen oder den Router ändern, brauchen eine Simulation oder eine Sperre; Titel und Meldungen nennen „SIMULATION“.
- Die Wechselsperre kommt aus `RunMode::acquire_switch_lock`, nie direkt aus `SwitchLock`.
- HuggingFace-Suche und Dateiliste sind in der Simulation absichtlich echt.
- Parameteransicht, Bearbeiten und Löschen laufen auf Beispieldateien der `SimulationSandbox` (`src/simulation/`). Weitere Dateien dort ergänzen; nie auf echte Pfade zeigen.
- Tests dazu in `tui/simulation/tests.rs`.

## Tests

Im `tests.rs` des jeweiligen Ordners; gemeinsame Helfer aus `src/tui/tests.rs` nutzen: `key`, `click`, `click_in`, `run_delete`, `render` (Text), `render_buffer` (Stile), `state_with`.

- Zustand: Taste senden, `UiAction` und Zustand prüfen.
- Darstellung: mit `render` prüfen, auch bei Mindestgröße und knapp darunter.
- Maus: Klickfläche aus der Layoutfunktion holen, keine festen Koordinaten.
- Worker-Ergebnisse direkt als `WorkerEvent` einspeisen, auch mit veralteter `seq`.
- Kein echtes Netz, kein echter Router.
- Gezielt prüfen, was für die Bedienung zählt; keine Abbilder ganzer Ansichten (Snapshot-Dateien).

Abschluss: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`. Ob etwas am echten Terminal gut aussieht, zeigt nur `cargo run -- --simulation tui`; wurde das nicht gemacht, so sagen.
