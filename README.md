# DeepThought

Rust-Werkzeug zur Verwaltung des lokalen llama.cpp-Routers **DeepThought**
(headless, GTX 1080 Ti, ein Modell gleichzeitig). Das Werkzeug läuft nur bei
Bedarf: ein Bibliothekskern mit dünnem CLI, kein Verwaltungsdienst, kein
Webfrontend und kein Proxy.

**Stand (25.12.2026):** Meilensteine 1 bis 6 sind umgesetzt. Dazu kommen in der
TUI der HuggingFace-Modell-Download (`d`/`D`, seit 21.12.2026 im Einsatz) mit
Detailangaben aus der Suche, Ranking der Dateien für den eigenen Rechner und
MTP, das Löschen von Modellen, das automatische Neueinlesen der Modellliste
sowie der Simulationsmodus. Seit dem 24.12.2026 zeigt das Hauptfenster laufende
Messwerte, und Parameter lassen sich hinzufügen, verschieben und entfernen. Neu
ist der Benchmark (`b`) mit Geschwindigkeitsmessung und Richtigkeitsprüfung
(`m`). Alles ist automatisiert geprüft und vom Nutzer freigegeben; ausgenommen
sind die schweren Aufgaben der Richtigkeitsprüfung und die Angabe, warum eine
Antwort abgeschnitten wurde (27.12.2026). Benchmark und Richtigkeitsprüfung
liefen auf DeepThought mit Build 13723, der Benchmark auch mit MTP (Build 12977).

Am echten Router geprüft sind `deepthought status`,
`deepthought switch <MODELL>`, das bestätigte Entladen mit `deepthought unload <MODELL>`, die interaktive SSH-TUI `deepthought tui`
(`ratatui`, mit Modellliste, Lade-/Entlade-Schaltflächen, Maus- und
Scrollbar-Bedienung sowie integrierter Parameteranzeige) und eine lokale
Tool-Konfigurationsdatei mit API-Key und Pfaden (`deepthought config`;
`status` nutzt den Schlüssel aus der Konfigurationsdatei). `deepthought
models ...` und `deepthought opencode ...` (Meilenstein 4) sowie die
Parameteranzeige und -bearbeitung in der TUI (Meilenstein 5) sind umgesetzt,
automatisiert geprüft und vom Nutzer getestet und freigegeben.
`deepthought telemetry` und die Telemetrie-Ansicht der TUI (Meilenstein 6)
sind umgesetzt, automatisiert geprüft, am 20.12.2026 live am echten Router
gelesen (mit `--metrics` und `--slots`) und vom Nutzer getestet und
freigegeben. Die Modell-Laufzeit wird seit dem Fix vom 21.12.2026 angezeigt:
Der Header `Process-Start-Time-Unix` enthält in b12977 monotone
Mikrosekunden (`ggml_time_us()`), die über die lokale Host-Uptime aus
`/proc/uptime` in Laufzeit-Sekunden umgerechnet werden. Einzelheiten zur
Abnahme stehen in [docs/abnahme.md](docs/abnahme.md).

## Sicherheits- und Verhaltensregeln

- Bestand und Zustand kommen ausschließlich aus `GET /models` des Routers,
  nicht aus einer geratenen Kopie von `models.ini`.
- Ein Modellwechsel validiert das Ziel vor dem Entladen, entlädt ein anderes
  aktives Modell, bestätigt den entladenen Zustand, lädt erst dann das Ziel
  und bestätigt den Endzustand.
- Erfolg wird nur bei bestätigtem Endzustand gemeldet. Nach einem Timeout
  einer zustandsändernden Anfrage wird nur der Status erneut abgefragt; Laden
  oder Entladen werden nie blind wiederholt. Bei nicht bestätigtem Entladen
  wird abgebrochen.
- Es gibt keinen Ausweich- auf ein anderes Modell. Fehlschläge nennen Phase und
  zuletzt bestätigten Zustand.
- Eigene Wechsel sind über eine lokale, prozessübergreifende Sperrdatei
  serialisiert (`$XDG_RUNTIME_DIR/deepthought/switch.lock`, ersatzweise
  `~/.cache/deepthought/switch.lock`, Verzeichnis `0700`, Datei `0600`). Der
  Router und Open WebUI werden nicht gesperrt.
- Der API-Key wird nur zur Laufzeit für den `Authorization: Bearer`-Header
  gelesen. Er erscheint nicht in Argumenten, Ausgaben oder Fehlermeldungen.
  Auth-Fehlerantworten werden nicht wiedergegeben; Router-Fehlermeldungen
  werden zusätzlich um den Schlüssel bereinigt.
- Der API-Key kann aus `--api-key-file`, aus `api_key` in der lokalen
  Tool-Konfigurationsdatei oder aus `LLAMA_API_KEY` stammen. Enthält die
  Konfigurationsdatei `api_key` oder `hf_token`, muss sie für Gruppe und Andere
  unzugänglich sein (`chmod 600`), sonst wird sie abgelehnt. `hf_token` wird
  nur für HuggingFace-Anfragen verwendet und nie ausgegeben oder geloggt.
- Der HuggingFace-Download ist ausschließlich über die TUI erreichbar (kein
  CLI-Downloadbefehl). Der `hf_token` wird ausschließlich an
  `https://huggingface.co` gesendet, niemals an Weiterleitungsziele; Downloads
  prüfen vor der Nutzung die von HuggingFace gemeldete SHA256-Prüfsumme.
  Automatisierte Tests kontaktieren weder HuggingFace noch den echten Router.
- In Git liegt nur die schlüsselfreie Vorlage `config.example.toml`. Eine
  echte Konfigurationsdatei mit API-Key wird niemals eingecheckt; lokale
  Dateien wie `config.toml` sind zusätzlich in `.gitignore` ausgeschlossen.
  Standardmäßig liegt die Konfiguration außerhalb des Repositories unter
  `$XDG_CONFIG_HOME/deepthought/config.toml` bzw.
  `~/.config/deepthought/config.toml`.
- Router-Anfragen folgen keinen Redirects und verwenden keine HTTP-Proxys.
  HuggingFace-Weiterleitungen verfolgt DeepThought manuell und streift dabei
  den Token ab; er wird nur an die ursprüngliche HTTPS-Anfrage an
  `huggingface.co` gehängt.
- `models` und `opencode` benötigen weder API-Key noch HTTP. Sensible Werte
  (z. B. `api_key`, `apiKey`, `token`, `secret`, `password`) werden bei `show`
  und `get` maskiert und bei `set` nur über `--stdin` angenommen, nie als
  Argument oder in Ausgaben. Änderungen erfolgen atomar und bewahren
  Dateirechte sowie Kommentare, Leerzeilen und Zeilenenden; JSONC behält
  Kommentare, Einrückung und Reihenfolge der übrigen Felder.

## Voraussetzungen

- Linux, Rust-Toolchain (entwickelt mit Stable 1.100.1) inklusive `rustfmt` und
  Clippy.
- Erreichbarer llama.cpp-Router. Geprüfter Build: `b13723`, Commit
  `a08d6ab72` (`/opt/llm/bin/llama-b13723`); der Router-Vertrag unten wurde am
  Quellstand von `b12977` (`1579b0254`) erhoben und mit `b13723` erprobt.
- API-Key über `--api-key-file` (z. B. `/etc/llm/llama.env`), über `api_key`
  in der lokalen Tool-Konfigurationsdatei oder als `LLAMA_API_KEY` in der
  Umgebung. Die Datei `/etc/llm/llama.env` wird nur bei ausdrücklicher Angabe
  gelesen; da sie nur für root lesbar ist, kann dafür `sudo` nötig sein.
- Für den TUI-Download: Schreibbares `models_dir` (in der Tool-Konfiguration
  oder per `--models-dir`) sowie für gated/private Repositories optional
  `hf_token` in der Tool-Konfigurationsdatei. Internetzugang zu
  `https://huggingface.co` und dessen Download-Hosts ist erforderlich.

## Bauen und prüfen

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Das Binary liegt danach unter `target/release/deepthought`.

## Verwendung

```text
deepthought [OPTIONEN] status
deepthought [OPTIONEN] switch <MODELL>
deepthought [OPTIONEN] unload <MODELL>
deepthought [OPTIONEN] telemetry
deepthought [OPTIONEN] tui
deepthought [OPTIONEN] config
deepthought [OPTIONEN] models <show|get|set|unset> ...
deepthought [OPTIONEN] opencode <show|get|set|unset> ...
```

| Option | Standard | Bedeutung |
| --- | --- | --- |
| `--url <URL>` | `url` aus der Konfigurationsdatei, sonst `http://192.168.178.42:8080` | Basis-URL des Routers |
| `--config <PFAD>` | `$XDG_CONFIG_HOME/deepthought/config.toml` bzw. `~/.config/deepthought/config.toml` | Tool-Konfigurationsdatei; fehlt die Standarddatei, läuft das Tool ohne sie |
| `--api-key-file <PFAD>` | – | Datei mit `LLAMA_API_KEY=...`; hat Vorrang vor `api_key` in der Konfigurationsdatei und der Umgebungsvariable |
| `--models-dir <PFAD>` | – | Überschreibt `models_dir` aus der Tool-Konfigurationsdatei (für den TUI-Download); Pfad absolut, relativ zum Arbeitsverzeichnis oder mit `~/` |
| `--connect-timeout <S>` | `3` | Verbindungs-Timeout in Sekunden (1–86400) |
| `--request-timeout <S>` | `10` | Timeout einer einzelnen HTTP-Anfrage in Sekunden (1–86400) |
| `--wait-timeout <S>` | `300` | Maximale Wartezeit auf bestätigte Entlade-/Ladezustände in Sekunden (1–86400) |
| `--poll-interval-ms <MS>` | `500` | Abstand der Statusabfragen beim Warten in Millisekunden (1–60000) |

Beispiele (der Schlüssel kommt aus einer geschützten Quelle, nie aus dem
Klartext der Shell-Historie oder einem Argument):

```bash
# Key in der Umgebung
deepthought status

# Key aus ausdrücklich genannter Datei (root-only Datei ggf. per sudo)
deepthought --api-key-file /etc/llm/llama.env status

# Modellwechsel mit denselben Optionen
deepthought --api-key-file /etc/llm/llama.env switch qwen3-8b

# Geladenes Modell bestätigt entladen
deepthought --api-key-file /etc/llm/llama.env unload qwen3-8b

# Telemetrie-Momentaufnahme (Router und lokaler Host, nur lesend)
deepthought --api-key-file /etc/llm/llama.env telemetry

# Interaktive TUI (benötigt stdin und stdout an einem Terminal, z. B. per SSH)
deepthought --api-key-file /etc/llm/llama.env tui

# TUI mit abweichendem Download-Zielverzeichnis
deepthought --config ~/.config/deepthought/config.toml --models-dir ~/modelle tui

# Lokale Tool-Konfiguration als Vorlage anlegen und schützen
mkdir -p ~/.config/deepthought
cp config.example.toml ~/.config/deepthought/config.toml
chmod 600 ~/.config/deepthought/config.toml
# api_key, models_dir und opencode_jsonc in der Kopie eintragen; danach:
deepthought config
deepthought status
```

### Simulationsmodus (zum Ausprobieren)

`--simulation` startet ohne Konfigurationsdatei, ohne API-Key und ohne Netzwerk.
Modelle, Lade-/Entladevorgänge und Telemetrie werden im Speicher simuliert
(Ladevorgänge dauern etwa 1,5 s). Der Zustand gilt nur für den laufenden
Prozess und wird nicht gespeichert. Die HuggingFace-Suche und das Abrufen der
Repository-Dateiliste in der TUI sind echt (öffentlicher Zugriff ohne Token).
Ein Download wird nur simuliert: Er zählt in etwa vier Sekunden auf 100 %,
prüft nichts, schreibt keine Datei und ändert weder `models.ini` noch
`opencode.jsonc`. Alle Meldungen kennzeichnen ihn als SIMULATION. `config`,
`models` und `opencode` sind im Simulationsmodus nicht verfügbar. Die Host-Telemetrie
(`/proc`, `nvidia-smi`) bleibt echt.

Die TUI legt im Simulationsmodus ein Wegwerf-Verzeichnis
(`deepthought-simulation-…` im temporären Systemverzeichnis) mit Beispiel-`models.ini`,
-`opencode.jsonc` und Platzhalterdateien an. Parameter ansehen, bearbeiten und
Modelle löschen funktioniert dort wie im echten Betrieb, als SIMULATION
gekennzeichnet; auch der Benchmark speichert dort seine erfundenen Werte. Das
Verzeichnis wird beim Beenden entfernt (nach einem harten Abbruch, etwa beim
Schließen des Terminals, kann es liegen bleiben).
`--config` und `--models-dir` werden mit `--simulation` nicht beachtet.

```bash
cargo run -- --simulation status
cargo run -- --simulation switch qwen
cargo run -- --simulation tui
```

### Konfigurationsdatei

Die lokale Tool-Konfiguration ist eine TOML-Datei im Standardpfad oder unter
dem mit `--config` angegebenen Pfad:

```toml
url = "http://192.168.178.42:8080"  # Adresse des Routers (dies ist der Standard)
api_key = "..."                     # niemals in Git einchecken
models_dir = "/pfad/zu/modellen"    # enthält models.ini; Zielort für TUI-Downloads
opencode_jsonc = "/pfad/zu/opencode.jsonc"
llama_server = "/pfad/zu/llama-server"  # optional; Programm für die Parameterliste der TUI
benchmark_dir = "/pfad/zum/ordner"  # optional; für testprompts/ und die Ergebnisse (Standard: neben dem Programm)
opencode_provider = "DeepThought"  # optional; Provider-Schlüssel in opencode.jsonc (Standard: DeepThought)
hf_token = "..."                    # optional, nur für HuggingFace (gated/privat)
```

Alle Felder sind optional; unbekannte Felder und falsche Typen werden
abgelehnt. `models_ini` wird automatisch als `<models_dir>/models.ini` ermittelt.
Pfade für `models_dir`, `opencode_jsonc`, `llama_server` und `benchmark_dir` können absolut, relativ zur Konfigurationsdatei
oder mit führendem `~/` (gegen `HOME` aufgelöst) angegeben werden. `--models-dir` überschreibt
`models_dir` und löst einen relativen Pfad gegen das aktuelle Arbeitsverzeichnis auf. Aus
`llama_server` liest die TUI mit `--help` die möglichen llama-Parameter; ohne
Angabe sucht sie `llama-server` im `PATH`. Eine fehlende
Standarddatei ist kein Fehler; eine ausdrücklich mit `--config` angegebene
fehlende oder ungültige Datei führt zu Exitcode `2`. `--url` überschreibt `url`;
die Adresse darf keine Zugangsdaten enthalten, weil sie angezeigt wird. Fehlermeldungen geben
keine Dateiinhalte oder Schlüssel wieder.

API-Key-Reihenfolge: `--api-key-file` hat Vorrang vor `api_key` in der
Konfigurationsdatei, danach gilt die Umgebungsvariable `LLAMA_API_KEY`. Die
Konfigurationsdatei enthält Schlüssel im Klartext und muss deshalb bei
gesetztem `api_key` oder `hf_token` für Gruppe und Andere unzugänglich sein
(`chmod 600`). `hf_token` ist die einzige Token-Quelle für HuggingFace; der Wert
wird weder in `deepthought config` noch in Debug-Ausgaben, Fehlern oder Logs
angezeigt.

### `config`

Gibt die geladene Konfigurationsdatei, die Adresse des Routers, die Quelle des API-Keys (ohne dessen
Wert), die aufgelösten Pfade zu `models_dir` und `models.ini` (automatisch aus
`models_dir`), und `opencode_jsonc` (bei `--models-dir` mit Überschreibhinweis), `llama_server`, `benchmark_dir`
sowie den gesetzten Zustand von `hf_token` ohne Wert aus. Das Kommando benötigt
keinen API-Key und sendet keine HTTP-Anfrage; ohne Konfigurationsdatei meldet
es die Felder als nicht konfiguriert.

### `models` und `opencode`

Bearbeiten die in der Tool-Konfiguration gesetzten Pfade `models_dir/models.ini`
bzw. `opencode_jsonc`; ohne konfigurierten Pfad oder bei ungültiger Datei endet
das Kommando mit Exitcode `2`. Es wird kein API-Key benötigt und keine HTTP-Anfrage
gesendet. Fehlermeldungen enthalten keine Dateiinhalte oder Schlüsselwerte.

```bash
deepthought models show
deepthought models get <SEKTION> <SCHLÜSSEL>
deepthought models set <SEKTION> <SCHLÜSSEL> <WERT>
deepthought models set <SEKTION> <SCHLÜSSEL> --stdin
deepthought models unset <SEKTION> <SCHLÜSSEL>

deepthought opencode show
deepthought opencode get <JSON-POINTER>
deepthought opencode set <JSON-POINTER> <WERT>
deepthought opencode set <JSON-POINTER> --stdin
deepthought opencode unset <JSON-POINTER>
```

- **`models`**: Die llama.cpp-INI-Grammatik (`common/preset.cpp` des geprüften
  `b12977`) wird formatwahrend gelesen und bearbeitet. Kommentare mit `;` oder
  `#`, Leerzeilen, Leerzeichen um `=`, Inline-Kommentare und CRLF/LF/CR bleiben
  erhalten. Schlüssel vor der ersten Sektion gehören zur Sektion `default`
  (z. B. `version`), `[*]` ist die globale Sektion. `set` ändert nur den Wert
  einer vorhandenen Zeile oder fügt Schlüssel beziehungsweise eine neue Sektion
  am passenden Ende hinzu; `unset` entfernt die Schlüsselzeile. Doppelte
  Schlüssel werden als mehrdeutig abgelehnt (Exitcode `2`), statt still eine
  Zeile zu ändern. Werte dürfen keine Zeilenumbrüche, Steuerzeichen, `;` oder
  `#` enthalten (für `#`/`;` gibt es in der INI-Grammatik keine Escapes).
- **`opencode`**: Die JSONC-Datei wird mit Kommentaren und abschließenden Kommas
  akzeptiert; JSON-Pointer adressieren Felder und Array-Indizes (z. B.
  `/provider/llama/models/qwen3-8b/name`, `~0` für `~`, `~1` für `/`). Ein
  fehlendes Objektfeld wird angelegt; Array-Elemente lassen sich ersetzen oder
  am Ende anhängen, nicht über die Länge hinaus setzen. Bei `set` wird das
  Argument als JSON-Wert interpretiert, wenn es gültiges JSON ist (`true`,
  `16384`, `"text"`, `{...}`), sonst als Zeichenkette; mit `--stdin` wird immer
  eine Zeichenkette gelesen. Änderungen laufen über den JSONC-CST und erhalten
  Kommentare, Einrückung und die übrigen Felder; neu angelegte Objekte werden
  mehrzeilig formatiert.
- **Geheimnisschutz**: `show` und `get` ersetzen Werte sensibler Schlüssel durch
  `<redacted>`. `get` maskiert außerdem Container, die sensible Felder enthalten,
  und Pfade unterhalb eines sensiblen Pfadsegments. Bei `set` auf sensible
  Schlüssel ist `--stdin` Pflicht; der Wert erscheint weder in Argumenten noch in
  Ausgaben, Erfolgsmeldungen oder Fehlern. `unset` ist auch für sensible
  Schlüssel erlaubt.
- **Schreiben**: Nur bei tatsächlicher Änderung wird die Datei atomar über eine
  temporäre Datei im selben Verzeichnis ersetzt; Dateirechte bleiben erhalten,
  symbolische Links werden auf ihr Ziel aufgelöst. Vor dem Schreiben wird die
  geänderte JSONC-Datei erneut als gültiges JSONC geparst.

Modellnamen sind nicht fest verdrahtet. Als Ziel werden exakte Modell-IDs und
Aliase aus `GET /models` akzeptiert; der Router-Aufruf verwendet die kanonische
ID.

### `status`

Gibt den Bestand mit Zustand, Aliassen und gegebenenfalls Fehlerinformationen
aus und fasst den aktiven Zustand zusammen:

- `Status: Kein Modell geladen` bei erfolgreicher Abfrage ohne aktives Modell.
- `Status: Geladen: <ID>` bei genau einem geladenen Modell.
- `Status unbekannt: ...` auf `stderr` mit Exitcode `3`, wenn der Router nicht
  erreichbar ist, ungültig antwortet, Authentifizierung fehlschlägt oder einen
  unbekannten Modellzustand meldet.

### `switch <MODELL>`

Ablauf und Fehlerphasen:

1. **Vorprüfung** – Status lesen, Ziel gegen den Bestand auflösen, aktive
   Modelle prüfen. Unbekanntes oder mehrdeutiges Ziel: Exitcode `4`, keine
   Änderung. Mehr als ein aktives Modell oder ein nicht ladbarer Zielzustand
   (erwartet `unloaded` oder bereits `loaded`): Exitcode `5`, keine Änderung.
2. Ist das Ziel bereits geladen und kein weiteres Modell aktiv: Erfolg ohne
   Änderung.
3. **Entladen anfordern** – falls ein anderes Modell aktiv ist, `POST
   /models/unload` mit dessen ID. Bei einem Fehler wird der Status einmal neu
   gelesen und abgebrochen; es wird nie erneut entladen.
4. **Entladen bestätigen** – solange pollen, bis kein Modell mehr aktiv ist.
   Läuft die Entlade-Anfrage in einen Timeout, wird nur beobachtet und bei
   Bestätigung normal weitergeladen. Ohne Bestätigung innerhalb von
   `--wait-timeout` wird abgebrochen; ein unerwartetes anderes aktives Modell
   führt sofort zum Abbruch.
5. **Laden anfordern** – `POST /models/load` mit der kanonischen Ziel-ID. Bei
   Fehler oder Timeout gelten dieselben Regeln: kein blinder Wiederholungsaufruf,
   nach Timeout nur Statusbeobachtung.
6. **Laden bestätigen** – Erfolg nur, wenn das Ziel `loaded` und kein anderes
   Modell aktiv ist. Ein gemeldeter Ladefehler (`failed`, `exit_code`) oder ein
   unerwartet aktives anderes Modell bricht sofort ab; ein abweichender oder
   unbekannter Endzustand läuft in den Timeout.

### `unload <MODELL>`

Entlädt ein geladenes Modell bestätigt und entspricht im Ablauf dem
Entlade-Schritt von `switch`:

1. **Vorprüfung** – Status lesen und das Ziel gegen den Bestand auflösen
   (Modell-ID oder Alias). Unbekanntes oder mehrdeutiges Ziel: Exitcode `4`,
   keine Änderung. Ist das Modell nicht geladen, wird ohne Änderung Erfolg
   gemeldet („nichts geändert“). Sind mehrere Modelle aktiv: Exitcode `5`,
   keine Änderung.
2. **Entladen anfordern** – `POST /models/unload` mit der kanonischen ID. Bei
   einem Fehler wird der Status einmal neu gelesen und abgebrochen; es wird nie
   erneut entladen.
3. **Entladen bestätigen** – solange pollen, bis kein Modell aktiv ist. Nach
   einem Timeout der Anfrage wird nur beobachtet und nie blind wiederholt.
   Ohne Bestätigung innerhalb von `--wait-timeout` oder bei einem unerwarteten
   anderen aktiven Modell: Exitcode `5` mit Phase und zuletzt bestätigtem
   Zustand. Erfolg wird nur bei bestätigter Entladung gemeldet.

### `telemetry`

Gibt einen kurzen Bericht als JSON aus, gedacht zum Weitergeben an Claude oder
an Skripte: Warum lädt ein Modell nicht, was macht es langsam? Der Befehl liest
nur und ändert weder Modelle noch Dateien.

```bash
deepthought telemetry
deepthought telemetry | claude -p "Warum lädt Modell X nicht?"
```

Für Fragen zum Tempo am besten aufrufen, während das Modell antwortet; im
Leerlauf sagen die Auslastung von GPU und CPU nichts aus.

| Feld | Inhalt |
| --- | --- |
| `models` | Je Modell eine Zeile: Zustand, `failed` und `exit_code` des Routers, Startargumente (`settings`), Dateigröße, geschätzter VRAM-Bedarf (`vram_need_is_minimum`: ohne Kontext gerechnet), nicht lesbare Dateien, Architektur, Schichten, MoE, Kontext laut Modell |
| `active` | Das aktive Modell: Laufzeit, Token/s über die gesamte Laufzeit, Token- und Anfragezähler, Slots; `null` ohne aktives Modell. Bei mehreren stehen nur die Namen da |
| `host` | CPU, RAM, Swap und GPU des Rechners, auf dem DeepThought läuft |
| `last_starts` | Letzter Start je Modell aus dem Protokoll des Routers: Exitcode, Warnungen und Fehler; unauffällige Starts und nicht mehr vorhandene Modelle entfallen |
| `*_error` | Was nicht gelesen werden konnte und warum |

Fehlende Angaben entfallen. Einheiten stehen im Feldnamen (`_mib`, `_pct`,
`_per_s`).

- **Grund eines Fehlschlags:** Über HTTP nennt der Router nur den Exitcode. Den
  Grund liest DeepThought aus dem Protokoll des systemd-Dienstes, unter dem
  `llama-server` läuft: aus der Datei, die `StandardOutput=append:…` nennt (die
  letzten 8 MiB), sonst aus dem Journal. Dafür muss es auf demselben Rechner
  laufen und der Benutzer die Datei beziehungsweise das Journal lesen dürfen
  (Gruppe `systemd-journal` oder `adm`). Sonst nennt `log_error` den Befehl, der
  als root dasselbe zeigt.
- **Verteilung auf GPU und RAM:** Zeilen wie „offloaded 20/33 layers to GPU“
  schreibt llama.cpp nur mit `--verbosity 4` ins Protokoll; dann erscheinen sie
  in `last_starts`.
- **Datenschutz:** API-Key, sensible Argumente sowie Prompt- und Antworttexte
  werden nicht ausgegeben; Protokollzeilen zu fehlerhaften Anfragen entfallen,
  weil sie Eingaben zitieren können. Enthalten sind Modellnamen, Einstellungen,
  Dateipfade aus Fehlermeldungen und Hardwaredaten. DeepThought selbst sendet
  nichts; vor dem Weitergeben kurz ansehen.
- **Exitcodes:** `0`, sobald `/models` gelesen wurde. Antwortet der Router nicht,
  endet der Befehl mit `3`; der Bericht enthält dann `router_error`, Host-Werte
  und Protokoll.

### `tui`

Startet eine interaktive Terminal-Oberfläche für denselben Bestand, dieselben
bestätigten Modellwechsel und dasselbe Entladen wie das CLI. Sie verweigert den
Start mit Exitcode `2`, wenn `stdin` oder `stdout` kein Terminal ist; diese
Prüfung erfolgt vor der API-Key-Auflösung und vor jeder HTTP-Anfrage.

- Die oberste Zeile zeigt vier Tabs: Modelle, Telemetrie, Download und
  Benchmark. Gewechselt wird per Klick oder mit `1` bis `4` (`t`, `d` und `b`
  gehen im Hauptfenster weiter; im Suchfeld des Downloads gehören Ziffern zum
  Text). Jeder Tab behält seinen Stand.
  - Benchmark und Download laufen beim Wechseln weiter; der Tab zeigt den
    Fortschritt und danach `✓` oder `✗`, bis er geöffnet wird. Abbrechen lassen
    sie sich nur im eigenen Tab oder beim Beenden.
  - Ein offener Dialog sowie Laden, Entladen, Löschen und Neueinlesen sperren
    die Tabs.
  - Während Benchmark und Richtigkeitsprüfung fragt die TUI den Router nicht ab,
    damit die Werte stimmen: Hauptfenster und Telemetrie zeigen dann nur GPU und
    CPU. Solange ein Benchmark läuft, sind Laden, Entladen und Löschen gesperrt.
  - Beenden fragt nach, solange ein Benchmark oder Download läuft oder
    Ergebnisse noch nicht gespeichert sind.
- Status und Modellbestand werden im Hintergrund geladen und im Leerlauf
  regelmäßig aktualisiert; die Oberfläche bleibt während Netzwerk- und
  Wechselarbeit bedienbar.
- Das Hauptfenster zeigt oben den Status und laufende Messwerte mit Verlauf:
  Durchsatz, GPU und CPU/RAM. Sie werden etwa jede Sekunde gelesen, solange
  Hauptfenster oder Telemetrie-Ansicht offen sind. Bei wenig Höhe schrumpft
  dieser Bereich oder entfällt; Listen und Meldungen gehen vor.
- Das Hauptfenster fragt dafür `/models` und `/metrics` ab und nur während einer
  laufenden Anfrage zusätzlich `/slots`: llama.cpp zählt erzeugte Token in
  `/metrics` erst am Ende einer Antwort, der laufende Durchsatz steht nur in den
  Slots. Im Leerlauf bleibt `/slots` aus, weil die Abfrage die Leerlaufzeit
  (`--sleep-idle-seconds`) zurücksetzt und schlafende Modelle weckt. Die
  Telemetrie-Ansicht (`t`) und `deepthought telemetry` lesen die Slots immer.
  Ohne `--slots` am Router erscheint der Durchsatz erst am Ende einer Antwort.
- Darunter steht links die Auswahlliste der Modelle mit
  Zustand und Kennzeichnung `●` für das geladene Modell; das geladene Modell
  ist beim Start vorausgewählt. Bei genug Breite folgen Dateigröße und
  geschätzter VRAM-Bedarf in Prozent des gesamten VRAM (Dateien samt `mmproj`
  und `model-draft`, Kontext laut `ctx-size` und Cache-Typ, Reserve). Die
  Schätzung nimmt an, dass alles im VRAM liegt. `≥` heißt: Kontext nicht
  eingerechnet, weil `ctx-size` fehlt oder der Dateikopf nicht lesbar ist.
  Unter der Liste steht der belegte VRAM, unter den Listen die Schaltflächen
  `[ Laden/Wechseln ]`, `[ Entladen ]` und `[ Löschen (x) ]`. Rechts stehen die Infos zum
  ausgewählten Modell, darunter die eingestellten llama-Parameter aus
  `models.ini` (Modellsektion und globale Sektion `[*]`) und darunter die
  OpenCode-Parameter aus `opencode.jsonc` für genau dieses Modell.
- Fokus: `Tab`/`Umschalt+Tab` wechseln zwischen Modellliste, Lade-, Entlade-
  Schaltfläche, llama-Parametern und OpenCode-Parametern. In der Modellliste
  wählen `↑`/`↓` oder `j`/`k`, `Seite auf`/`Seite ab`, `Pos1`/`Ende`; `Enter`
  öffnet für das ausgewählte Modell den Lade-/Wechseldialog, `u` den
  Entladedialog. Auf den Schaltflächen lösen `Enter` oder Leertaste die
  jeweilige Aktion aus, `←`/`→` (oder `↑`/`↓`) wechseln zwischen beiden.
- Mausbedienung: Ein Linksklick auf eine Modellzeile wählt sie aus und
  fokussiert die Liste; ein Klick auf `[ Laden/Wechseln ]` beziehungsweise
  `[ Entladen ]` öffnet den jeweiligen Bestätigungsdialog. In den
  Parameterlisten wählt ein Klick die Zeile und fokussiert den Bereich; ein
  weiterer Klick auf die bereits ausgewählte Zeile öffnet die Bearbeitung. Das
  Mausrad scrollt in Modell- und Parameterlisten. Die Schaltflächen in
  Bestätigungs- und Bearbeitungsdialogen sind ebenfalls anklickbar. Die
  Maussteuerung wird beim Beenden oder bei einem Fehler wieder deaktiviert.
  In der Parameterauswahl springt ein Klick auf den Scrollbar an die Stelle,
  Ziehen und Mausrad (drei Zeilen je Stufe) blättern.
- Reicht die Höhe einer Auflistung (Modelle, llama-Parameter,
  OpenCode-Parameter) nicht für alle Einträge, erscheint rechts ein
  Scrollbar mit aktuellem Ausschnitt; passt alles hinein, bleibt er
  ausgeblendet. Der Scrollbar lässt sich mit der Maus bedienen: Ein Klick auf
  die Schiene springt an die entsprechende Stelle, und der Daumen lässt sich
  bei gedrückter linker Maustaste ziehen.
- Farben: Mit `COLORTERM=truecolor` nutzt die TUI 24-Bit-Farben, bei einem
  `TERM` mit `256color` 256 Farben, sonst die 16 Farben des Terminals. SSH
  reicht `COLORTERM` meist nicht weiter; dann hilft
  `COLORTERM=truecolor deepthought tui`.
- Feste Hinweis- und Hilfstexte (insbesondere die Fußzeile) werden in hellem
  Weiß beziehungsweise hellem Grau statt dunkelgrau dargestellt.
- `r` oder `F5` aktualisiert Router-Status und Konfigurationsdateien sofort,
  `t` öffnet die Telemetrie-Ansicht, `q`/`Esc` beendet (außer während eines
  laufenden Vorgangs oder Dialogs).
- Die Telemetrie-Ansicht (`t`) zeigt dieselbe Momentaufnahme aus Router- und
  Host-Werten, die auch `deepthought telemetry` nutzt, als grafisches Dashboard im
  Stil von `btop`: zwei gleich breite Spalten; links stehen Modell/Router oben,
  GPU darunter über die restliche Höhe und Slots unten links unter der GPU;
  rechts CPU oben über die verfügbare Höhe und CPU-Threads darunter in
  kompakter, für breite Balken ausreichender Höhe. Das CPU-Panel zeigt wie das
  GPU-Panel den Prozessornamen aus `/proc/cpuinfo` als erste Zeile. Im
  GPU-Panel stehen Temperatur, Leistung und Takt in einer Zeile (ausgeschrieben,
  wenn die Breite reicht, sonst `Temp.`/`Leist.`); Slot-Zeilen passen Status,
  Kontext und Token in eine Zeile ohne Trennpunkte. Balkenanzeigen gibt es für
  CPU, CPU-Threads, RAM, Swap, GPU-Auslastung, VRAM und Slot-Kontext;
  Sparklines für CPU, GPU und den Prompt-/Generierungsdurchsatz je Messintervall
  (aus dem Fortschritt der Slots, sonst aus Zählerdeltas), eine Spalte je
  Sekunde über die ganze Breite, neuester Wert rechts. Im
  Router stehen die beiden Durchsatz-Sparklines kompakt in je einer Zeile neben
  ihrer Beschriftung. GPU- und CPU-Sparkline füllen die verfügbare Höhe im
  jeweiligen Panel; der CPU-Bereich wächst dabei mit der Terminalhöhe.
  Prozent-Sparklines (CPU, GPU) sind fest auf 0–100 % skaliert, damit der
  Füllstand absolut ablesbar bleibt; nur die Durchsatz-Sparklines skalieren auf
  den sichtbaren Maximalwert. Thread- und Slot-Balken füllen die ganze Breite;
  das Thread-Raster nutzt so wenige Spalten, wie die Höhe zulässt. Die Verläufe
  existieren nur im Speicher der laufenden TUI und laufen im Hauptfenster
  weiter; es werden keine Verlaufsdaten persistiert. Auf schmalen oder
  niedrigen Terminals wechselt das Layout in eine gestapelte Anordnung
  (Modell/Router, GPU, CPU, CPU-Threads, Slots in voller Breite); bei knapper
  Höhe entfallen die Sparklines, damit alle Threads sichtbar bleiben. Ein
  Statusfeld oben zeigt `LIVE`, `LÄDT` oder
  `FEHLER`. Beim Öffnen wird sofort eine erste Probe gestartet und danach ohne
  Überlappung im Abstand von einer Sekunde aktualisiert; es gibt keine
  Countdown-Anzeige. `r`/`F5` löst eine sofortige Aktualisierung aus,
  `t`/`Esc` schließt die Ansicht wieder, `q` beendet die TUI. Schlägt eine
  Aktualisierung fehl, bleibt der letzte Stand sichtbar und der Fehler wird
  ausgewiesen. Während eines Modellwechsels oder Entladens gibt es keine
  Abfragen.
- Jede Aktion öffnet zuerst einen Bestätigungsdialog mit Ziel, Zustand und
  geplanter Aktion. `y`/`Enter` startet den Wechsel beziehungsweise das
  Entladen, `n`/`Esc` bricht ohne Änderung ab. Erst diese ausdrückliche
  Bestätigung ruft zustandsändernde Endpunkte auf.
- Wechsel und Entladen laufen in Hintergrundthreads über dieselbe
  `Manager`-Logik und dieselbe prozessübergreifende Wechselsperre wie das CLI.
  Ein laufender Vorgang zeigt Ziel, aktuelle Phase und Laufzeit und kann nicht
  durch Tastatur abgebrochen oder beendet werden; das Ergebnis wird nach
  bestätigtem Endzustand angezeigt.
- Nach Statusfehlern bleibt der letzte bekannte Bestand sichtbar, wird aber
  deutlich als `Status unbekannt` gekennzeichnet; eine Aktion ist dann erst
  nach erfolgreicher Aktualisierung wieder möglich. Fehlschläge nennen Phase
  und zuletzt bestätigten Zustand. Ein bereits geladenes Ziel beziehungsweise
  ein nicht geladenes Modell wird als „nichts geändert“ gemeldet.
- Terminal-/Laufzeitfehler der TUI führen zu Exitcode `2`; das Terminal wird
  beim Beenden wiederhergestellt. Es wird keine eigene Async-Runtime verwendet.
- Die Parameterlisten werden ohne API-Key und ohne HTTP aus den in der
  Tool-Konfiguration gesetzten Dateien gelesen; sensible Werte erscheinen als
  `<redacted>`. Nicht konfigurierte oder ungültige Dateien werden mit Hinweis
  angezeigt.
- In einer Parameterliste bewegen `↑`/`↓`, `j`/`k`, `Seite auf`/`Seite ab`,
  `Pos1`/`Ende` die Auswahl; `Enter` oder `e` bearbeitet einen nicht sensiblen
  Eintrag. Der Dialog zeigt darunter die Erklärung des Parameters; `←`/`→` oder
  das Mausrad blättern in langen Texten, bekannte Werte sind mit `↑`/`↓`
  wählbar. Nach `Enter` im Eingabedialog folgt eine Bestätigung; erst `y`/`Enter`
  schreibt die Datei. Vor dem Schreiben wird der Dateiinhalt erneut gelesen:
  wurde die Datei extern geändert, wird nichts geschrieben. Das Schreiben ist
  atomar und erhält Kommentare, Format und Dateirechte. Sensible Werte werden
  in der TUI nicht bearbeitet; dafür das CLI mit `--stdin` verwenden.
- `n` oder ein Klick auf `[ + Neu ]` in einer Parameterliste öffnet die Auswahl
  für neue Parameter: links die möglichen Parameter (häufige zuerst, `✓` = schon
  gesetzt, `[*]` = gilt über die globale Sektion), rechts die Erklärung, bei
  schmalen Terminals darunter. Tippen sucht in Namen und Erklärungen, `↑`/`↓`,
  `Bild auf`/`Bild ab`, `Pos1`/`Ende` wählen aus, `←`/`→` blättern in langen
  Erklärungen. `Tab` wechselt bei llama zwischen diesem Modell und allen
  Modellen (`[*]`). `Enter` geht zur Werteingabe; bekannte Werte sind dort mit
  `↑`/`↓` wählbar. Ist der Parameter schon gesetzt, wird er bearbeitet. Danach
  folgt dieselbe Bestätigung wie beim Bearbeiten.
- Die llama-Parameter samt englischem Originaltext stammen aus
  `llama-server --help` des Programms aus `llama_server` und passen damit zur
  installierten Version. Optionen, die der Router selbst setzt oder die nicht je
  Modell gelten (etwa Port und API-Key), fehlen. Die Felder für OpenCode folgen
  dessen Schema (`provider` oder `providers`, je nach Datei) mit eigenen kurzen
  Erklärungen. Einen Namen, der nicht in der Liste steht, bietet die Suche mit
  einer Warnung zum Eintragen an.
- `v` verschiebt in der llama-Liste den ausgewählten Parameter zwischen `[*]`
  (alle Modelle) und dem ausgewählten Modell, nach Bestätigung mit `y` oder
  Klick. Der Dialog nennt die Folgen für andere Modelle und einen Wert, der am
  Ziel ersetzt wird, auch in anderer Schreibweise (`temp`/`temperature`).
  Dateiangaben wie `model` lassen sich nicht nach `[*]` verschieben, sensible
  Werte gar nicht.
- `Entf` entfernt in einer Parameterliste den ausgewählten Parameter nach
  Bestätigung mit `y` oder Klick (nicht mit Enter). In `opencode.jsonc` bleibt
  ein dadurch leeres Objekt stehen.

- **Benchmark (`b`):** Misst die Geschwindigkeit des geladenen Modells; `m`
  wechselt zur Richtigkeitsprüfung (siehe unten). Oben links stehen die Tests,
  rechts der Prompt, unten dauerhaft die letzten Ergebnisse als Tabelle mit den
  Einzelheiten der gewählten Zeile.
  - Tests: sieben Fragen aus MT-Bench (englisches Original) und eine lange
    Eingabe. Eigene Prompts sind `.txt`-Dateien (UTF-8, höchstens 1 MiB) im
    Unterordner `testprompts`; `r` liest sie neu ein.
  - `Leertaste` oder ein Klick auf das Kästchen schaltet einen Test an oder
    aus, `a` alle. `+`/`-` ändert die Zahl der Läufe je Test (Standard 3),
    `←`/`→` die größte Antwortlänge (Standard 256 Token). `Tab` wechselt
    zwischen Tests, rechtem Feld und Ergebnissen; lange Prompts lassen sich dort
    mit `↑`/`↓`, `Bild↑`/`Bild↓`, Mausrad oder Scrollbalken blättern.
  - `Enter` fragt nach einem Kommentar und warnt, wenn dabei Ergebnisse
    überschrieben werden. Danach folgen ein Warmlauf, der nicht zählt, und die
    Tests. Der Startwert ist fest, der Prompt-Cache aus; Temperatur und andere
    Einstellungen bleiben die des Modells.
  - Gemessen werden Erzeugen und Einlesen in Token/s (Mittelwert und
    Standardabweichung), Wartezeit bis zum ersten Token, Gesamtdauer,
    MTP-Trefferquote, belegter VRAM der Grafikkarte und Tokenzahlen.
  - `Esc` bricht ab; fertige Tests lassen sich trotzdem speichern. Beim Lauf
    gilt die Wechselsperre. Andere Anfragen, etwa aus Open WebUI, verfälschen
    die Werte; bemerkt DeepThought welche (über `/metrics`), steht `!` am
    Ergebnis. Kurze Anfragen können unbemerkt bleiben.
  - `benchmarks.csv` (Semikolon, Dezimalkomma) hat eine Zeile je Test. Key sind
    Modell-ID, Einstellungen und Kommentar. Bei gleichem Key ersetzt ein neuer
    Lauf die Zeilen der erneut gelaufenen Tests. Die Einstellungen meldet der
    Router für das laufende Modell; Adresse, Port und Schlüssel fehlen darin.
    Eine Datei mit fremden oder unlesbaren Zeilen wird nie überschrieben.
  - Die Ergebnistabelle zeigt in beiden Arten zuerst nur das geladene Modell;
    ohne geladenes Modell alle. `f` wechselt zu allen und dann zu jedem
    einzelnen Modell mit Ergebnissen. `/` sucht zusätzlich in Modell, Kommentar,
    Test, Einstellungen und Datum; alle Wörter müssen vorkommen, `Esc` leert die
    Suche.
  - `x`/`Entf` löscht das ausgewählte Ergebnis, `X` alle angezeigten. Die
    Rückfrage nennt Zahl und Filter; bestätigt wird mit `y` oder Klick.
    Gelöscht wird endgültig aus der CSV-Datei, während eines Laufs gar nicht.
    Für alles gibt es Schaltflächen unter der Tabelle.
  - **Richtigkeitsprüfung (`m` oder `[ Modus ]`):** 29 Aufgaben mit eindeutiger
    Lösung, auf Englisch: 15 leichte (drei aus MT-Bench, zwölf eigene) und 14
    schwere, davon zwölf zum Programmieren (Ausgabe vorhersagen, Fehler und
    Race Condition untersuchen; Python, JavaScript, Rust, C, SQL) und zwei aus
    BIG-Bench Extra Hard. Code des Modells wird nie ausgeführt. Das Modell soll mit
    der Zeile `ANSWER: <Lösung>` enden; DeepThought vergleicht sie mit der
    Lösung, Formatierung und Einheiten hinter Zahlen stören nicht. Fehlt die
    Zeile, zählt die Antwort als falsch. „Daten auslesen“ wird stattdessen als
    JSON geprüft.
    - Nebenbei werden die Token/s gemessen: je Aufgabe in der Liste (ab etwa 80
      Spalten), je Antwort bei der Ausgabe („Tempo“) und als Mittelwert mit
      Streuung in der Ergebnistabelle. `!` heißt wie beim Benchmark, dass andere
      Anfragen mitliefen. Einen Warmlauf gibt es nicht, und die Antworten sind
      verschieden lang; zum genauen Vergleich dient der Benchmark.
    - Standard ist ein Lauf mit höchstens 8192 Token je Antwort. Die schweren
      Aufgaben brauchen oft mehrere tausend Token; eine Prüfung mit allen
      Aufgaben kann deshalb eine Stunde und länger dauern. Jeder weitere
      Lauf hat einen anderen Startwert. Wer die Höchstlänge erreicht, zählt als
      abgeschnitten („gekürzt“), nicht als falsch; bei Modellen mit langen
      Überlegungen die Länge mit `→` erhöhen.
    - Eigene Aufgaben: zu `testprompts/aufgabe.txt` die Lösung in
      `testprompts/aufgabe.antwort.txt` legen, je Zeile eine erlaubte Antwort.
      Die Bitte um die Schlusszeile ergänzt DeepThought selbst.
    - `richtigkeit.csv` hat eine Zeile je Prüfung mit den Namen der falschen und
      der abgeschnittenen Aufgaben und den Token/s. Ältere Dateien ohne diese
      Spalten bleiben lesbar und werden beim nächsten Speichern ergänzt. Gleiches Modell, gleiche Einstellungen und
      gleicher Kommentar ersetzen die alte Zeile, auch wenn andere Aufgaben
      gewählt waren. Eine abgebrochene Prüfung wird nicht gespeichert.
    - Bei einer abgeschnittenen Antwort steht der Grund in der Liste (bei einem
      Lauf) und ausführlich bei der Ausgabe: `Loop`, wenn am Ende immer wieder
      derselbe Text steht (mehr Länge hilft dann nicht), `Limit`, wenn der
      Server vor der eingestellten Länge aufhörte (`ctx-size` voll oder
      `n-predict` kleiner), sonst „gekürzt“. Kreist ein Modell mit wechselnden
      Worten, erkennt DeepThought das nicht. Kommt die Lösung im Text schon vor,
      wird das bei der Ausgabe als Hinweis genannt.
    - Die Aufgabenliste zeigt je Aufgabe „richtig“, „falsch“ oder „gekürzt“.
      Rechts steht nach jeder fertigen Antwort die Ausgabe des Modells, auch
      schon während der Prüfung: Bewertung, `Lösung` (das richtige Ergebnis),
      `Antwort` (was das Modell in der Schlusszeile meldet), gedämpft die
      Überlegungen und der Text. `p` wechselt zwischen Prompt und Ausgabe,
      `←`/`→` im rechten Feld zwischen den Läufen. Die Ausgaben bleiben nur im
      Speicher, bis eine neue Prüfung beginnt oder das Programm endet.
    - Das Ergebnis zeigt, ob eine Quantisierung oder Einstellung ein Modell
      merklich verschlechtert; eine Rangliste von Modellen ergeben 29 Aufgaben
      nicht. Ergebnisse mit anderer Aufgabenzahl oder Antwortlänge sind nicht
      vergleichbar; beides steht in der Tabelle und in `richtigkeit.csv`.
  - Alles liegt neben dem Programm, bei `cargo run` also in `target/debug` (von
    `cargo clean` gelöscht), oder im Ordner aus `benchmark_dir`. Liegt dieser im
    Projektordner, bleiben `testprompts/` und alle `*.csv` durch `.gitignore`
    außerhalb von Git. Vorhandene Dateien zieht DeepThought nicht um.

- **HuggingFace-Download (`d`/`D`):** Öffnet eine eigene Ansicht nur in der
  TUI; es gibt bewusst keinen CLI-Downloadbefehl. `Esc` führt aus der
  Sucheingabe zurück ins Hauptfenster, `Strg+C` verwirft die Suche; während eines laufenden Downloads fordert `Esc`/`q`/`Strg+C`
  einen Abbruch an (bereits geladene `.part`-Dateien bleiben für Range-Resume
  erhalten). Ablauf:
  1. Suchbegriff eingeben und `Enter` drücken; die Suche fragt die
     HuggingFace-Models-API mit GGUF-Filter ab. Die Trefferliste zeigt je
     Repository eine einzeilige Zeile mit ID, Pipeline/Bibliothek, kompakten
     Downloads/Likes und Hinweisen auf gated/privat; alle
     weiteren Angaben stehen darunter für die ausgewählte Zeile: Architektur,
     Parameterzahl, Kontextlänge, Tools laut Chat-Vorlage, `mmproj`,
     Quantisierungen laut Dateinamen, Zugang, Lizenz, Sprachen, Basismodell,
     Autor, Downloads (30 Tage und gesamt), Likes, Änderungs- und
     Erstellungsdatum und übrige Tags. Alles kommt aus der einen Suchanfrage
     (`expand[]`); Blättern löst keine Anfragen aus. Zu lange Zeilen werden
     gekürzt, bei wenig Höhe entfallen die unteren. `↑`/`↓` beziehungsweise Mausrad wählt, `Enter`
     lädt die Dateiliste des Repositories.
     Eine Zeile schätzt aus Parameterzahl und üblichen Bits je Quantisierung,
     bis zu welcher Quantisierung das Modell auf diesen Rechner passt.
  2. Die Dateiliste ist nach Eignung für diesen Rechner sortiert; die besten fünf
     sind nummeriert, der erste Platz ist vorausgewählt. Berücksichtigt werden
     gesamter VRAM (ein geladenes Modell wird beim Wechsel ohnehin entladen),
     verfügbarer RAM, exakte Dateigröße, gewählte `mmproj`, Kontext (bis 64k,
     mindestens 16k), Cache-Typ aus `[*]` der `models.ini`, MoE und MTP. Es
     bedeuten `GPU` ganz im VRAM, `GPU+RAM` aufgeteilt (bei Modellen ohne MoE
     langsam), „zu groß“ und „keine Einschätzung“ bei fehlenden Angaben. Unter
     der Liste steht der geschätzte Bedarf. Es sind Schätzungen; sie sperren
     nichts. Den Modellaufbau liest DeepThought aus dem Kopf einer einzigen Datei
     (meist eine Anfrage mit 64 KB). Bietet das
     Modell MTP (Vorhersage mehrerer Token, schnellere Antworten), ist es
     vorausgewählt: eingebaut oder als separate Datei (`mtp-*.gguf` oder Ordner
     `MTP/`, die kleinste zuerst). `t` schaltet um, der Bedarf rechnet es mit ein.
     Die Liste gruppiert GGUF-Shards (`...-00001-of-0000N.gguf`) als eine
     Quantisierung mit Name, Gesamtgröße und Shard-Anzahl; `mmproj`-Dateien
     sind getrennt und werden nicht als Quantisierung angeboten. `m` wechselt
     die optionale `mmproj`-Auswahl, `Enter` geht zur Bestätigung.
  3. Vor dem Download liest DeepThought die Kontextlänge per HTTP-Range aus
     dem GGUF-Kopf (Fallback auf HuggingFace-Metadaten, sonst `4096`). Der
     Bestätigungsdialog erlaubt das Bearbeiten von Model-ID (Standard aus dem
     Dateinamen ohne `.gguf`-/Shard-Suffix), Anzeigename, Kontextlimit,
     Ausgabelimit (Standard `4096`) und optionaler `mmproj`; er zeigt die
     geplanten Einträge für `models.ini` und `opencode.jsonc` als Vorschau.
     Model-ID, Dateinamen und Zielordner werden auf Sicherheit geprüft;
     bestehende Sektionen/Einträge werden abgelehnt.
  4. Nach Bestätigung lädt der Hintergrund-Worker alle Shards und optional
     `mmproj` nach `<models_dir>/<Model-ID>/<Dateiname>` (flach im
     Modellordner). Repository-Dateien dürfen in sicheren Unterordnern liegen
     (z. B. je Quantisierung ein Ordner); gespeichert wird nur der einfache
     Basisname, versteckte Ordner werden ignoriert, doppelte Basisnamen und
     Traversal-Pfade abgelehnt. Vorhandene `.part`-Dateien werden
     per HTTP-Range fortgesetzt (ein `200` vom Server setzt neu an), jede Datei
     wird gegen die von HuggingFace gemeldete SHA256-Prüfsumme geprüft und erst
     dann atomar zum endgültigen Namen umbenannt. Vorhandene endgültige Dateien
     werden nur nach erfolgreicher Prüfsummenprüfung wiederverwendet, sonst
     abgelehnt. Scheitert nur die Registrierung (etwa wegen einer externen
     Änderung), genügt ein erneuter Download mit derselben Model-ID: Die fertigen
     Dateien werden geprüft und registriert, nicht neu geladen. Schweigt die
     Verbindung 60 s, endet der Download mit einem Fehler; ein Abbruch wirkt
     während der Übertragung auch bei hängender Verbindung sofort. Der Token wird nur an `https://huggingface.co` gesendet, nie an
     Weiterleitungsziele oder andere Hosts.
  5. Erst nach erfolgreicher Prüfung aller Dateien und erneuter Prüfung auf
     externe Änderungen werden `models.ini` (`[<ID>]`, `model = <absoluter
     Pfad>`, optional `mmproj = <absoluter Pfad>`, bei MTP `spec-type =
     draft-mtp` und für eine separate Datei `model-draft = <absoluter Pfad>`) und `opencode.jsonc`
     (`/providers/<opencode_provider>/models/<ID>` (oder `/provider/…`, je nach Datei) mit `name` und `limit.context`/
     `limit.output`) formatwahrend und atomar ergänzt. Danach liest der Router
     seine Modellliste automatisch neu ein (siehe unten), und das neue Modell
     ist im Hauptfenster ausgewählt. Fehler nennen
     Phase und Ursache ohne Token oder Dateiinhalte; Fortschritt zeigt Datei,
     Bytes, Balken und Phase. Abbrechen oder Fehler melden nie Erfolg.

### Exitcodes

| Code | Bedeutung |
| --- | --- |
| `0` | Erfolg (Status gelesen, Telemetrie gelesen, Wechsel/Entladen bestätigt, Ziel bereits geladen oder Modell nicht geladen) |
| `2` | Ungültige Argumente oder Konfiguration (z. B. fehlender API-Key, ungültige URL) |
| `3` | Status unbekannt (einschließlich unbekannter Modellzustände oder nicht erreichbarer Telemetrie-Status) |
| `4` | Zielmodell unbekannt oder mehrdeutig |
| `5` | Modellwechsel/Entladen nicht bestätigt bzw. ungültiger Ausgangszustand |
| `6` | Ein eigener Modellwechsel läuft bereits |
| `7` | Angegebener Eintrag in `models.ini` oder `opencode.jsonc` nicht gefunden |

Bei Fehlern im Wechsel erscheinen `Fehler in Phase <Phase>: <Detail>` und
`Zuletzt bestätigter Zustand: <Zusammenfassung>` auf `stderr`.

## Router-Vertrag (llama.cpp `b12977`, Commit `1579b0254`)

Geprüft in `tools/server/server-models.*`, `server.cpp` und `server-http.cpp`:

- `GET /models` liefert `data[]` mit `id`, `aliases`, `status.value` sowie im
  `status`-Objekt optional `failed` und `exit_code`. Zustände: `downloading`,
  `incomplete`, `downloaded`, `unloaded`, `loading`, `loaded`, `sleeping`.
  Als aktiv gelten `loading`, `loaded` und `sleeping`.
- `POST /models/load` und `POST /models/unload` erwarten `{"model":"..."}` und
  antworten mit `{"success":true}`, sobald die Aktion angenommen ist – nicht,
  wenn der Zielzustand erreicht ist. Deshalb wird anschließend bestätigt.
- Alle drei Endpunkte verlangen `Authorization: Bearer ...`; `/health` und UI
  sind öffentlich.
- Für die Telemetrie liefert `GET /metrics?model=<ID>&autoload=false` Prometheus-Text mit den
  ungelabelten `llamacpp:`-Metriken (u. a. `prompt_tokens_seconds`,
  `predicted_tokens_seconds`, `requests_processing`, `requests_deferred`,
  `n_busy_slots_per_decode`, Token-Zähler, `prompt_seconds_total`,
  `tokens_predicted_seconds_total` und `n_tokens_max`) und im Header
  `Process-Start-Time-Unix` die Startzeit des Modellprozesses als monotone
  Mikrosekunden (`ggml_time_us()`/`CLOCK_MONOTONIC`, keine Unix-Sekunden). `GET
  /slots?model=<ID>&autoload=false` liefert JSON mit numerischen Slot-Feldern (`id`, `n_ctx`,
  `is_processing`, `n_prompt_tokens`, `n_prompt_tokens_processed`,
  `n_prompt_tokens_cache`, `next_token[].n_decoded`); Prompt- und
  Generierungstexte werden ignoriert. Beide Endpunkte setzen eine laufende
  Modellinstanz und die Router-Optionen `--metrics` beziehungsweise `--slots`
  voraus.
- Der Router erzwingt ohne weitere Konfiguration nicht zwingend ein einzelnes
  Modell (`models_max`). Das Werkzeug prüft die Ein-Modell-Invariante deshalb
  selbst und verändert bei mehreren aktiven Modellen nichts.

## Architektur

| Datei | Aufgabe |
| --- | --- |
| `src/app.rs` | Domänentypen, `RouterBackend`-Trait, `Clock`-Trait, Status-, Wechsel- und Entladeorchestrierung inklusive optionaler Phasenmeldung; kein HTTP, keine UI |
| `src/router.rs` | `HttpRouter` mit `reqwest::blocking` und `serde`; kapselt Endpunkte, JSON-Vertrag und Fehlerabbildung |
| `src/config.rs` | Tool-Konfiguration (TOML), Standardpfad, Pfadauflösung (absolut, relativ, `~/`), `--models-dir`-Auflösung, `models_dir`/`hf_token`, Rechteprüfung und schlüsselgeschützte Fehlerausgaben |
| `src/edit.rs` | Gemeinsame Helfer für Dateibearbeitung: sensibler Schlüsselabgleich, Lesen/Schreiben mit erhaltenen Dateirechten und atomarem Ersetzen, `stdin`-Wert |
| `src/models_ini.rs` | Formatwahrendes INI-Lesen/-Bearbeiten gemäß llama.cpp `b12977` inklusive Sektionen, Kommentaren und Maskierung |
| `src/params/` | Mögliche Parameter mit Erklärung: `llama` (liest `llama-server --help`), `opencode` (Felder nach dem Schema von OpenCode) |
| `src/opencode.rs` | JSONC-Lesen/-Bearbeiten über den CST (`jsonc-parser`), JSON-Pointer, Typinterpretation und Maskierung sensibler Felder |
| `src/cli/` | `args` (clap-Argumente), `runner` (Einstieg, Befehlsverteilung), `commands` (Router-Befehle und TUI-Start), `simulation` (Einstieg für `--simulation`), `files` (`models`/`opencode`), `report` (Ausgaben, Statusformatierung), `apikey` (API-Key-Quellen) und Exitcodes |
| `src/bench/` | Benchmark: `prompts` (Standardtests, `testprompts/`), `stream` (Antwortstrom), `run` (Zeitmessung, Mittelwerte), `check` (Richtigkeitsprüfung), `tasks` (Aufgaben mit Lösung), `judge` (Vergleich der Antworten), `cut` (warum eine Antwort abgeschnitten wurde), `store` (CSV-Dateien), `model` (Typen, `BenchBackend`); `mt_bench/` enthält Fragen aus MT-Bench unter Apache-2.0, `bbeh/` Aufgaben aus BIG-Bench Extra Hard unter CC BY 4.0, `coding/` die eigenen schweren Programmieraufgaben |
| `src/simulation/` | Simulationsmodus: `mode` (`RunMode`), `router` (simulierter Router), `sandbox` (Beispieldateien), `models` (gemeinsame Modelldaten) |
| `src/lock.rs` | Gemeinsame, nicht blockierende Wechselsperre für CLI und TUI |
| `src/tui/` | `ratatui`-Oberfläche, nach Funktionen gegliedert: `main_view/` (Modellliste, Aktionen, Modellwechsel, Maus und Scrollbalken), `config/` (Parameter anzeigen, hinzufügen, bearbeiten und entfernen), `delete/`, `download/`, `bench/`, `telemetry/`, `simulation/` (alle Abweichungen mit `--simulation`); gemeinsam `screen` (Trait `Screen`, Verteilung von Tasten, Maus und Zeichnen), `state`, `types`, `events`, `event_loop`, `layout`, `widgets`, `theme`, `worker`, `terminal` |
| `src/hf/` | `http` (Token-Hostschutz, Redirects), `types`, `client` (Suche, Dateilisten, GGUF-Metadaten), `repo` (Parsing, Shard-Gruppierung), `gguf` (Kopfparser), `fit` (Einschätzung und Ranking für diesen Rechner), `plan` (Validierung), `download` (Range-Resume, SHA256), `register` (formatwahrende Registrierung) |
| `src/telemetry/` | Lesende Telemetrie: `model` (Datentypen), `collector` (Momentaufnahme), `parse` (Prometheus/Slots), `host` (`/proc`, `nvidia-smi`), `log` (Startfehler aus dem Journal), `report` (JSON-Bericht für das CLI), `format` (Textbausteine der TUI) |
| `src/main.rs` | Dünner Einstieg |
| `config.example.toml` | Eingecheckte, schlüsselfreie Vorlage für die lokale Tool-Konfiguration |

TUI und Benchmark verwenden dieselbe Verwaltungslogik
(`app`) und denselben Telemetrie-Collector wie das CLI.

### Modell löschen (TUI)

Im Hauptfenster löscht `x` oder `Entf` (in den Parameterlisten nur `x`; oder die Schaltfläche „Löschen (x)“) das
ausgewählte Modell nach Bestätigung mit `y` oder Klick (bewusst nicht mit Enter): Sektion in `models.ini`, Einträge in
`opencode.jsonc` (`/providers/*/models/<ID>` bzw. `/provider/*/models/<ID>`) und
die Dateien im Ordner `<models_dir>/<ID>/`. Geladene oder ladende Modelle werden
abgelehnt (zuerst entladen). Nach der Bestätigung fragt DeepThought den Router
unmittelbar vor dem Löschen erneut ab und hält dabei die Wechselsperre; ist das
Modell inzwischen aktiv oder der Zustand unbekannt, wird nichts gelöscht. Nutzt
eine andere Sektion Dateien aus dem Ordner (auch über Links), wird das Löschen
abgelehnt. Das gilt vorsichtshalber auch, wenn dort ein relativer Pfad mit
gleichem Dateinamen steht, weil das Arbeitsverzeichnis des Routers unbekannt ist;
ein absoluter Pfad löst das auf. Dateien außerhalb dieses Ordners (etwa lose in
`models_dir`) bleiben erhalten, dann werden nur die Einträge entfernt.

## Modellliste neu einlesen (TUI)

Ein Neustart des Routers ist nach Änderungen an `models.ini` nicht nötig. Die TUI
lässt ihn die Datei mit `GET /models?reload=1` automatisch neu einlesen, und zwar
nach einem erfolgreichen Download, nach dem bestätigten Speichern, Verschieben oder
Entfernen eines `models.ini`-Parameters und nach dem Löschen eines Modells. Das Ergebnis steht in
der Meldung und wird mit einer frischen Statusabfrage bestätigt.

- Neue Modelle erscheinen, gelöschte verschwinden, geänderte Parameter gelten ab
  dem nächsten Laden.
- Ein geladenes Modell bleibt geladen, außer seine eigenen oder die globalen
  Einträge (`[*]`) haben sich geändert: Dann entlädt es der Router und lädt es
  nicht von selbst wieder. Der Speichern-Dialog weist vorher darauf hin.
- Scheitert das Einlesen (Router nicht erreichbar, Wechselsperre belegt, ungültiger
  Eintrag in `models.ini`), bleibt die Änderung gespeichert. Die Meldung nennt den
  Grund; `r` versucht es erneut.
- `r` allein, Änderungen an `opencode.jsonc`, Änderungen außerhalb der TUI und
  `deepthought models set/unset` lösen kein Neueinlesen aus.

## Tests

Automatisierte Tests nutzen ausschließlich Fakes und lokale synthetische Stubs
auf `127.0.0.1`; sie kontaktieren weder DeepThought noch andere echte Dienste
und benötigen keine Zugangsdaten:

- `tests/app_tests.rs`: Skriptbarer `FakeRouter` mit virtueller Uhr für Erfolg,
  bereits geladenes Ziel, Alias-Auflösung, unbekanntes/mehrdeutiges Ziel,
  bestätigtes Entladen, Entlade-/Ladefehler, Timeouts mit anschließender
  Bestätigung, unbekanntem oder abweichendem Endzustand, fremden aktiven
  Modellen und Mehrfachzuständen.
- `tests/router_tests.rs`: HTTP-Vertrag gegen lokale Stubs inklusive Pfaden,
  Methoden, JSON-Körpern, Bearer-Header, Fehlerabbildung, Timeout, ungültiger
  Antworten, Redaktion des API-Keys sowie `/metrics?model=...` mit
  `Process-Start-Time-Unix` und `/slots?model=...`.
- `tests/cli_tests.rs`: End-to-End-Aufrufe des Binaries mit synthetischem
  Router, API-Key-Datei, Exitcodes, Ausgabe, eigener Wechselsperre,
  Nicht-Terminal-Prüfung der TUI sowie `models`-/`opencode`-Bearbeitung mit
  synthetischen Dateien (Format-/Rechteerhalt, Maskierung, `--stdin`) und
  `telemetry` inklusive Host-Werten, fehlendem `nvidia-smi`, nicht verfügbaren
  Router-Endpunkten, keinem/mehreren aktiven Modellen und Statusfehler.
- Unit-Tests in `src/telemetry/tests.rs`: Prometheus- und Slot-Parser (ohne
  Prompt-/Generierungstexte), `/proc`-Parser, `nvidia-smi`-Zeilenparser,
  Collector mit injizierter Host-Probe sowie Auswertung des Router-Protokolls.
- Unit-Tests in `src/models_ini.rs`, `src/opencode.rs` und `src/edit.rs`:
  INI-Grammatik und Sektionen, JSONC-Pointer und CST-Erhalt, Maskierung und
  Erkennung sensibler Schlüssel.
- Unit-Tests je TUI-Modul (`src/tui/*/tests.rs`, Helfer in `src/tui/tests.rs`):
  Zustandsmaschine, Tastatur-, Maus- und
  Fokussteuerung (Klick, Mausrad, Dialog-Schaltflächen), Bestätigungs-/
  Fortschrittsdialoge, Statusfehler, veraltete Refresh-Antworten, Darstellung
  des zusammengeführten Fensters mit `TestBackend` inklusive heller Fußzeile
  und Scrollbar bei überlaufenden Listen inklusive Klick- und Ziehbedienung,
  Filterung der Parameter nach ausgewähltem Modell, Maskierung, Bearbeiten mit
  Bestätigung, grafische Telemetrie-Ansicht per `t`/`Esc` mit Balken,
  CPU-Thread-Raster, Sparkline-Verlauf (im Speicher), Mindestgröße des Hauptfensters 60×22 und der
  Telemetrie-Ansicht 60×34, 1-s-Aktualisierung ohne Countdown sowie
  Hintergrund-Worker für Status, Telemetrie, Wechsel und Entladen mit
  Fake-Backend.
- Tests der Tab-Leiste: Wechsel per Maus und Taste, Sperren, Fortschritt im
  Hintergrund, Rückfrage beim Beenden und Pause der Router-Abfragen während
  einer Messung.
- Unit-Tests in `src/lock.rs`: gegenseitiger Ausschluss, Freigabe und private
  Dateirechte.
- Unit-Tests in `src/config.rs` und CLI-Tests: Konfigurationsdatei, Vorlage
  ohne aktiven Schlüssel, absolute/relative/`~/`-Pfade, `models_dir`,
  `--models-dir`-Überschreibung, `hf_token` (Rechteprüfung, Maskierung),
  API-Key-Reihenfolge und Fehlerausgaben ohne Schlüsselinhalt.
- Unit-Tests in `src/hf/tests.rs`: synthetische HTTP-Antworten für Suche, Dateiliste,
  Shard-Gruppierung, `mmproj`-Trennung und GGUF-Kopf-Parsing; Token wird nur an
  `https://huggingface.co` gesendet und bei Redirects entfernt; Range-Resume,
  Status-`200`-Neustart, SHA256-Prüfung/Wiederverwendung/Abweichung,
  Abbruch mit erhaltenem `.part` auch bei hängender Verbindung, mehrseitige
  Dateilisten, erneute Registrierung fertiger Dateien, Ablehnung doppelter/unsicherer Ziele,
  externe Konfigurationsänderung und formatwahrende Registrierung in
  synthetischen `models.ini`-/`opencode.jsonc`-Dateien.
- Unit-Tests in `src/bench/tests.rs` und `src/tui/bench/tests.rs`: Ablauf und
  Mittelwerte, Antwortstrom, Vergleich der Antworten mit den Lösungen, eigene
  Prompts, Ergebnisdateien sowie Bedienung und Darstellung der Ansicht.
- TUI-Tests in `src/tui/download/tests.rs` für die Download-Ansicht (Suche, Repository-Auswahl,
  Quantisierungs-/`mmproj`-Auswahl, Bestätigungsformular mit Vorschau,
  Validierungsfehler, Fortschritt/Abbruch/Fehler/Erfolg, veraltete
  Worker-Ereignisse) ohne echte Netzwerkzugriffe.

## Abnahme

Der aktuelle Abnahmestand (automatisierte Prüfung sowie lesende, wechselnde,
TUI- und Konfigurationsprüfungen am echten Router) ist in
[docs/abnahme.md](docs/abnahme.md) festgehalten. Weitere zustandsändernde
Aufrufe gegen den echten Router sowie Änderungen an den produktiven Dateien
`models.ini` und `opencode.jsonc` erfolgen nur nach ausdrücklicher Freigabe.
