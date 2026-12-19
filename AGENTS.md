# DeepThought – Projektkontext

## Zweck

Rust-Werkzeug zur Verwaltung des lokalen llama.cpp-Servers „DeepThought“ (headless, GTX 1080 Ti, nur ein Modell gleichzeitig). Umgesetzt sind ein Bibliothekskern mit dünnem CLI, eine SSH-TUI, eine lokale Tool-Konfiguration sowie das Anzeigen und formatwahrende Bearbeiten der konfigurierten `models.ini` und `opencode.jsonc`; geplant ist Telemetrie. Das Werkzeug läuft nur bei Bedarf; es gibt keinen dauerhaften Verwaltungsdienst, kein Webfrontend und keinen Proxy.

## Stand

- Meilenstein 1 umgesetzt: Cargo-Projekt mit Bibliothekskern (`src/app.rs`, `src/router.rs`), dünnem CLI (`src/cli.rs`, `src/main.rs`), `status`, `switch` und `unload`.
- Meilenstein 2 umgesetzt: SSH-TUI mit `ratatui` (`src/tui.rs`) auf derselben `app`-Logik und gemeinsamer Wechselsperre (`src/lock.rs`); Start nur an einem Terminal, Hintergrund-Worker ohne Async-Runtime. Ein Hauptfenster zeigt links die Modellliste (geladenes Modell mit `●` gekennzeichnet und vorausgewählt) mit den Schaltflächen Laden/Wechseln und Entladen, rechts Infos zum ausgewählten Modell sowie die Parameter aus `models.ini` (llama) und `opencode.jsonc` (OpenCode) für dieses Modell; Fokussteuerung per `Tab`/`Umschalt+Tab`, Mausbedienung (Klick auf Modell-/Parameterzeilen, Aktions- und Dialogschaltflächen, Mausrad); überlaufende Listen zeigen einen per Klick und Ziehen bedienbaren Scrollbar.
- Meilenstein 5 umgesetzt: Die Parameterbereiche der zusammengeführten TUI zeigen `models.ini`/`opencode.jsonc` maskiert und auf das ausgewählte Modell gefiltert (llama inklusive globaler `[*]`-Sektion), bearbeiten nicht sensible Werte mit Bestätigung und prüfen vor dem Schreiben auf externe Änderungen; überlaufende Listen zeigen einen per Klick und Ziehen bedienbaren Scrollbar.
- Meilenstein 3 umgesetzt: lokale Tool-Konfigurationsdatei (`src/config.rs`, `--config`, Standard `$XDG_CONFIG_HOME/deepthought/config.toml` bzw. `~/.config/deepthought/config.toml`) mit `api_key`, `models_ini` und `opencode_jsonc`; `deepthought config` zeigt die wirksame Konfiguration ohne Schlüsselwert. Im Repository liegt nur die schlüsselfreie Vorlage `config.example.toml`.
- Meilenstein 4 umgesetzt: `deepthought models <show|get|set|unset>` und `deepthought opencode <show|get|set|unset>` zeigen die konfigurierten Dateien an und bearbeiten sie formatwahrend. `src/models_ini.rs` folgt der llama.cpp-INI-Grammatik (`default`-Sektion für Schlüssel vor der ersten Sektion, `[*]` global); `src/opencode.rs` nutzt den CST von `jsonc-parser` mit JSON-Pointern. Kommentare, Leerzeichen, Zeilenenden, Einrückung und Dateirechte bleiben erhalten; Schreiben erfolgt atomar. Sensible Werte werden bei `show`/`get` maskiert und bei `set` nur über `--stdin` angenommen. Die Befehle brauchen weder API-Key noch HTTP. Produktive `models.ini`/`opencode.jsonc` wurden dafür nicht gelesen oder verändert; Live-Abnahme steht aus.
- Tests unter `tests/` (FakeRouter mit virtueller Uhr, lokale synthetische HTTP-Stubs, CLI-End-to-End inklusive synthetischer INI-/JSONC-Dateien in Temporärverzeichnissen und Tests für `unload`) sowie Unit-/Render-/Worker-Tests in `src/tui.rs`, `src/lock.rs`, `src/config.rs`, `src/edit.rs`, `src/models_ini.rs` und `src/opencode.rs`; Abnahmeunterlagen (`README.md`, `docs/abnahme.md`) vorhanden.
- Abnahme am echten Router durchgeführt: Milestone-1-CLI (`status`, `switch` inklusive unbekanntem und bereits geladenem Ziel sowie bestätigtem Wechsel), bestätigter Modellwechsel in der TUI und Konfigurationsnutzung (`deepthought config`, `status` mit API-Key aus der Konfigurationsdatei inklusive `~/`-Pfadauflösung). Details und optionale weitere Prüfpunkte stehen in `docs/abnahme.md`; offen ist die Live-Abnahme von Meilenstein 4 und der schreibenden Bearbeitung aus Meilenstein 5 an den konfigurierten Dateien (nur mit ausdrücklicher Freigabe).
- `telemetry` ist noch nicht angelegt.
- Rust ist benutzerseitig per rustup installiert: Stable 1.100.1 mit `rustfmt` und Clippy unter `~/.cargo/bin`. `~/.bashrc` und `~/.profile` laden `~/.cargo/env`; nicht-interaktive Shells gegebenenfalls mit `$HOME/.cargo/bin/cargo` aufrufen.

## Architektur

- `app`: koordiniert Statusabfragen und Modellwechsel; enthält keine HTTP- oder UI-Details.
- `router`: kapselt HTTP, JSON und die Eigenheiten des llama.cpp-Routers mit `reqwest::blocking` und `serde`. Die Anwendungslogik muss über ein Backend-Trait mit einem FakeRouter ohne GPU und ohne Produktivdienst testbar sein.
- CLI: Argumente parsen, Ergebnisse formatieren, sinnvolle Exitcodes liefern.
- `config`: lädt die lokale TOML-Tool-Konfiguration (`api_key`, `models_ini`, `opencode_jsonc`), löst Pfade absolut, relativ zur Konfigurationsdatei oder mit führendem `~/` gegen `HOME` auf und verlangt bei gesetztem `api_key` Rechte ohne Gruppen-/Andere-Zugriff (`0600`). Fehlermeldungen und Debug-Ausgaben enthalten keine Dateiinhalte oder Schlüssel.
- `models_ini` / `opencode` / `edit`: formatwahrende Anzeige und Bearbeitung der konfigurierten Dateien ohne API-Key und HTTP. `show`/`get` maskieren sensible Schlüssel (`api_key`, `apiKey`, `token`, `secret`, `password` usw.), ggf. auch ganze Container/Pfade darunter; `set` verlangt bei sensiblen Zielen `--stdin` und gibt Werte nie aus. Schreiben erfolgt nur bei Änderung atomar mit erhaltenen Dateirechten. Fehlermeldungen nennen Datei/Zeile, nie Inhalte oder Schlüssel. Exitcode `7` für fehlende Einträge.
- `tui`: `ratatui`-Oberfläche mit Zustandsmaschine und Hintergrundthreads für Statusabfrage und Modellwechsel; nutzt denselben `Manager` und dieselbe `SwitchLock` wie das CLI, zeigt Phasen/Rückmeldungen an und blockiert Beenden während eines Wechsels. Bestätigungsdialog vor jedem Wechsel; Statusfehler als „Status unbekannt“ mit letztem bekanntem Bestand.
- `lock`: gemeinsame prozessübergreifende Sperrdatei für eigene Wechsel von CLI und TUI; fremde Clients wie Open WebUI werden nicht gesperrt.
- `telemetry` erst anlegen, wenn die Funktion umgesetzt wird. TUI und spätere Benchmark-/Testläufe verwenden dieselbe Verwaltungslogik wie das CLI.
- Keine eigene Async-Runtime für den Einstieg oder die TUI, kein Plugin-System, keine allgemeine Job-Engine.

## Router und Umgebung

- Relevanter Build: llama.cpp `b12977`, Commit `1579b0254`, installiert unter `/opt/llm/bin/llama-b12977`.
- Router-Endpunkte, JSON-Felder und Zustände vor Verhaltensannahmen am Quellstand dieses Commits prüfen (`tools/server/server-models.*`, `server.cpp`, `server-http.cpp`). API eines anderen Builds nicht ungeprüft übertragen.
- Router läuft auf `http://192.168.178.72:8080`; Modellnamen nicht fest verdrahten. Bestand und Zustand kommen aus dem Router, nicht aus einer geratenen Konfigurationskopie.
- API-Key-Quellen in dieser Reihenfolge: `--api-key-file`, `api_key` in der lokalen Tool-Konfigurationsdatei, `LLAMA_API_KEY` aus der Umgebung. `/etc/llm/llama.env` (nur für root lesbar) nicht ungefragt lesen oder ausgeben; Schlüssel nur zur Laufzeit für die lokale Authentifizierung verwenden. In Git darf nur die schlüsselfreie Vorlage `config.example.toml` liegen, niemals eine echte Konfigurationsdatei mit API-Key.
- Dienst und produktive Konfiguration nicht eigenmächtig ändern oder neu starten. Zustandsändernde Aufrufe gegen den laufenden Server sowie Lesen/Ändern der produktiven `models.ini` und `opencode.jsonc` nur nach ausdrücklicher Freigabe.

## Modellwechsel

- Zielmodell vor dem Entladen gegen den Router-Bestand validieren.
- Ist das Ziel bereits geladen, nichts ändern. Sonst bisheriges Modell entladen, entladenen Zustand bestätigen, erst dann das Ziel laden und den Endzustand erneut bestätigen.
- Erfolg nur bei bestätigtem Endzustand melden. Nach einem Timeout einer zustandsändernden Operation den Status neu abfragen; Laden oder Entladen nie blind wiederholen. Bei nicht bestätigtem Entladen abbrechen.
- Eigene Modellwechsel nicht parallel ausführen. Open WebUI nicht aussperren; parallele fremde Anfragen dürfen Fehler verursachen. Weder auf ein anderes Modell ausweichen noch einen unbestätigten Wechsel als Erfolg melden.
- Fehlschläge müssen Phase und zuletzt bestätigten Zustand nennen.

## Sicherheit und Prüfung

- Keine Secrets in Quellcode, Logs, Fehlermeldungen, Tests, Argumenten, Commits oder GitHub-Inhalten. Echte Tool-Konfigurationen mit `api_key` nie einchecken; lokale Konfigurationsdateien sind durch `.gitignore` ausgeschlossen und müssen bei gesetztem Schlüssel `chmod 600` haben. Keine Prompts oder produktiven Konfigurationsinhalte an Cloud-Dienste senden, kein Cloud-Fallback.
- Kein neues GitHub-Repository veröffentlichen, nichts pushen und keine Issues oder Pull Requests anlegen ohne ausdrückliche Freigabe. CI darf nicht auf DeepThought zugreifen.
- Automatisierte Tests nutzen FakeRouter beziehungsweise lokale synthetische Stubs und keine echten Dienste oder Zugangsdaten.
- Für umgesetzten Code: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` und `cargo test`.
