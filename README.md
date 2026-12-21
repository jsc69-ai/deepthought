# DeepThought

Rust-Werkzeug zur Verwaltung des lokalen llama.cpp-Routers **DeepThought**
(headless, GTX 1080 Ti, ein Modell gleichzeitig). Das Werkzeug läuft nur bei
Bedarf: ein Bibliothekskern mit dünnem CLI, kein Verwaltungsdienst, kein
Webfrontend und kein Proxy.

**Stand:** Meilensteine 1 bis 6 sind umgesetzt. Am echten Router geprüft sind
`deepthought status`, `deepthought switch <MODELL>`, das bestätigte Entladen
mit `deepthought unload <MODELL>`, die interaktive SSH-TUI `deepthought tui`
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
  Konfigurationsdatei `api_key`, muss sie für Gruppe und Andere unzugänglich
  sein (`chmod 600`), sonst wird sie abgelehnt.
- In Git liegt nur die schlüsselfreie Vorlage `config.example.toml`. Eine
  echte Konfigurationsdatei mit API-Key wird niemals eingecheckt; lokale
  Dateien wie `config.toml` sind zusätzlich in `.gitignore` ausgeschlossen.
  Standardmäßig liegt die Konfiguration außerhalb des Repositories unter
  `$XDG_CONFIG_HOME/deepthought/config.toml` bzw.
  `~/.config/deepthought/config.toml`.
- Es werden keine Redirects und keine HTTP-Proxys verwendet.
- `models` und `opencode` benötigen weder API-Key noch HTTP. Sensible Werte
  (z. B. `api_key`, `apiKey`, `token`, `secret`, `password`) werden bei `show`
  und `get` maskiert und bei `set` nur über `--stdin` angenommen, nie als
  Argument oder in Ausgaben. Änderungen erfolgen atomar und bewahren
  Dateirechte sowie Kommentare, Leerzeilen und Zeilenenden; JSONC behält
  Kommentare, Einrückung und Reihenfolge der übrigen Felder.

## Voraussetzungen

- Linux, Rust-Toolchain (entwickelt mit Stable 1.100.1) inklusive `rustfmt` und
  Clippy.
- Erreichbarer llama.cpp-Router. Geprüfter Build: `b12977`, Commit
  `1579b0254` (`/opt/llm/bin/llama-b12977`).
- API-Key über `--api-key-file` (z. B. `/etc/llm/llama.env`), über `api_key`
  in der lokalen Tool-Konfigurationsdatei oder als `LLAMA_API_KEY` in der
  Umgebung. Die Datei `/etc/llm/llama.env` wird nur bei ausdrücklicher Angabe
  gelesen; da sie nur für root lesbar ist, kann dafür `sudo` nötig sein.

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
| `--url <URL>` | `http://192.168.178.42:8080` | Basis-URL des Routers |
| `--config <PFAD>` | `$XDG_CONFIG_HOME/deepthought/config.toml` bzw. `~/.config/deepthought/config.toml` | Tool-Konfigurationsdatei; fehlt die Standarddatei, läuft das Tool ohne sie |
| `--api-key-file <PFAD>` | – | Datei mit `LLAMA_API_KEY=...`; hat Vorrang vor `api_key` in der Konfigurationsdatei und der Umgebungsvariable |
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

# Lokale Tool-Konfiguration als Vorlage anlegen und schützen
mkdir -p ~/.config/deepthought
cp config.example.toml ~/.config/deepthought/config.toml
chmod 600 ~/.config/deepthought/config.toml
# api_key, models_ini und opencode_jsonc in der Kopie eintragen; danach:
deepthought config
deepthought status
```

### Konfigurationsdatei

Die lokale Tool-Konfiguration ist eine TOML-Datei im Standardpfad oder unter
dem mit `--config` angegebenen Pfad:

```toml
api_key = "..."                     # niemals in Git einchecken
models_ini = "/pfad/zu/models.ini"
opencode_jsonc = "/pfad/zu/opencode.jsonc"
```

Alle drei Felder sind optional; unbekannte Felder und falsche Typen werden
abgelehnt. Pfade für `models_ini` und `opencode_jsonc` können absolut, relativ
zur Konfigurationsdatei oder mit führendem `~/` (gegen `HOME` aufgelöst)
angegeben werden. Eine fehlende Standarddatei ist kein
Fehler; eine ausdrücklich mit `--config` angegebene fehlende oder ungültige
Datei führt zu Exitcode `2`. Fehlermeldungen geben keine Dateiinhalte oder
Schlüssel wieder.

API-Key-Reihenfolge: `--api-key-file` hat Vorrang vor `api_key` in der
Konfigurationsdatei, danach gilt die Umgebungsvariable `LLAMA_API_KEY`. Die
Konfigurationsdatei enthält den Schlüssel im Klartext und muss deshalb bei
gesetztem `api_key` für Gruppe und Andere unzugänglich sein (`chmod 600`).

### `config`

Gibt die geladene Konfigurationsdatei, die Quelle des API-Keys (ohne dessen
Wert), den aufgelösten Pfad zu `models_ini` und den zu `opencode_jsonc` aus.
Das Kommando benötigt keinen API-Key und sendet keine HTTP-Anfrage; ohne
Konfigurationsdatei meldet es die Felder als nicht konfiguriert.

### `models` und `opencode`

Bearbeiten die in der Tool-Konfiguration gesetzten Pfade `models_ini` bzw.
`opencode_jsonc`; ohne konfigurierten Pfad oder bei ungültiger Datei endet das
Kommando mit Exitcode `2`. Es wird kein API-Key benötigt und keine HTTP-Anfrage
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

Gibt eine einmalige Momentaufnahme der Router- und Host-Telemetrie als Text
aus. Das Kommando ist ausschließlich lesend und verändert weder Modelle noch
Dateien; es speichert keine Verlaufsdaten und besitzt bewusst keine
Schleifen-, Verlaufs- oder JSON-Ausgabeoption. Es wird nur der laufende
Moment erfasst.

- **Router:** `GET /models` bestimmt den aktiven Bestand. Bei genau einem
  aktiven Modell werden `GET /metrics?model=<ID>` (Prometheus-Text inklusive
  `Process-Start-Time-Unix` für die Laufzeit) und `GET /slots?model=<ID>`
  abgefragt. Der Header heißt „Unix“, enthält in b12977 aber monotone
  Mikrosekunden (`ggml_time_us()`/`CLOCK_MONOTONIC`); DeepThought rechnet ihn
  über die Host-Uptime aus `/proc/uptime` in Laufzeit-Sekunden um, sofern der
  Wert plausibel ist (Router auf demselben Host). Sonst bleibt die Laufzeit
  `unbekannt`. Bei keinem aktiven Modell erscheint „Kein
  Modell geladen“; bei mehreren aktiven Modellen wird die Mehrdeutigkeit
  ausdrücklich genannt und auf eine geratene Abfrage verzichtet. Der
  angezeigte Durchsatz ist kumuliert und wird aus den Zählern
  `prompt_tokens_total` / `prompt_seconds_total` beziehungsweise
  `tokens_predicted_total` / `tokens_predicted_seconds_total` berechnet; damit
  zählt nur die tatsächliche Verarbeitungszeit und der Wert fällt im Leerlauf
  nicht auf 0 zurück. Fehlen die Sekunden-Zähler (ältere Router-Builds), wird
  auf die bisherigen Durchsatz-Gauges zurückgefallen. Die Sparklines der TUI
  zeigen dagegen den Durchsatz je Messintervall aus den Zählerdeltas, damit
  Lastspitzen sichtbar bleiben.
- **Host:** Die Werte stammen von dem Rechner, auf dem das Werkzeug läuft:
  CPU-Auslastung gesamt und je logischem Thread (`cpu0` … `cpuN`) sowie Load
  Average aus `/proc`, RAM und Swap aus
  `/proc/meminfo` (RAM „gebraucht“ als Gesamt minus freier Speicher, das
  heißt inklusive Puffer/Cache und gemeinsam genutztem Speicher) sowie
  GPU-Auslastung, VRAM, Temperatur, Leistung und Takt
  über `nvidia-smi`. Fehlt `nvidia-smi` oder eine andere Quelle, werden die
  übrigen Werte weiterhin angezeigt und der Ausfall wird je Bereich
  ausgewiesen.
- **Optionale Router-Endpunkte:** Ist `/metrics` oder `/slots` am Router nicht
  aktiviert oder schlägt die Abfrage fehl, wird nur dieser Bereich als „nicht
  verfügbar“ gemeldet; die übrige Momentaufnahme bleibt sichtbar. Exitcode
  `0` gilt, sobald `/models` erfolgreich gelesen wurde. Ist der Router-Status
  unbekannt, endet das Kommando mit Exitcode `3` und einer Meldung auf
  `stderr`.
- **Darstellung:** Die Textausgabe nutzt Unicode-Balkenanzeigen für CPU (gesamt
  und je logischem Thread im Raster mit Prozentwerten), RAM,
  Swap, GPU-Auslastung und VRAM. An einem interaktiven Terminal werden die
  Abschnitte und Balken zusätzlich farbig hervorgehoben (grün/gelb/rot je nach
  Auslastung); bei umgeleiteter Ausgabe, `NO_COLOR` oder `TERM=dumb` bleibt die
  Ausgabe ohne ANSI-Steuercodes. Es gibt weiterhin keine Verlaufsdaten, keine
  Schleife und kein JSON.
- **Sicherheit:** Der API-Key wird nur im `Authorization`-Header verwendet und
  erscheint nicht in Ausgaben oder Fehlermeldungen. Prompt- und
  Generierungstexte aus `/slots` werden nicht ausgewertet oder angezeigt;
  übernommen werden ausschließlich numerische Metrikfelder.

### `tui`

Startet eine interaktive Terminal-Oberfläche für denselben Bestand, dieselben
bestätigten Modellwechsel und dasselbe Entladen wie das CLI. Sie verweigert den
Start mit Exitcode `2`, wenn `stdin` oder `stdout` kein Terminal ist; diese
Prüfung erfolgt vor der API-Key-Auflösung und vor jeder HTTP-Anfrage.

- Status und Modellbestand werden im Hintergrund geladen und im Leerlauf
  regelmäßig aktualisiert; die Oberfläche bleibt während Netzwerk- und
  Wechselarbeit bedienbar.
- Ein einziges Hauptfenster zeigt links die Auswahlliste der Modelle mit
  Zustand und Kennzeichnung `●` für das geladene Modell; das geladene Modell
  ist beim Start vorausgewählt. Darunter liegen die Schaltflächen
  `[ Laden/Wechseln ]` und `[ Entladen ]`. Rechts stehen die Infos zum
  ausgewählten Modell, darunter die eingestellten llama-Parameter aus
  `models.ini` (Modellsektion und globale Sektion `[*]`) und darunter die
  OpenCode-Parameter aus `opencode.jsonc` für genau dieses Modell.
- Fokus: `Tab`/`Umschalt+Tab` wechseln zwischen Modellliste, Lade-, Entlade-
  Schaltfläche, llama-Parametern und OpenCode-Parametern. In der Modellliste
  wählen `↑`/`↓` oder `j`/`k`, `Seite auf`/`Seite ab`, `Pos1`/`Ende`; `Enter`
  öffnet für das ausgewählte Modell den Lade-/Wechseldialog, `u` den
  Entladedialog. Auf den Schaltflächen lösen `Enter` oder Leertaste die
  jeweilige Aktion aus, `↑`/`↓` wechseln zwischen beiden.
- Mausbedienung: Ein Linksklick auf eine Modellzeile wählt sie aus und
  fokussiert die Liste; ein Klick auf `[ Laden/Wechseln ]` beziehungsweise
  `[ Entladen ]` öffnet den jeweiligen Bestätigungsdialog. In den
  Parameterlisten wählt ein Klick die Zeile und fokussiert den Bereich; ein
  weiterer Klick auf die bereits ausgewählte Zeile öffnet die Bearbeitung. Das
  Mausrad scrollt in Modell- und Parameterlisten. Die Schaltflächen in
  Bestätigungs- und Bearbeitungsdialogen sind ebenfalls anklickbar. Die
  Maussteuerung wird beim Beenden oder bei einem Fehler wieder deaktiviert.
- Reicht die Höhe einer Auflistung (Modelle, llama-Parameter,
  OpenCode-Parameter) nicht für alle Einträge, erscheint rechts ein
  Scrollbar mit aktuellem Ausschnitt; passt alles hinein, bleibt er
  ausgeblendet. Der Scrollbar lässt sich mit der Maus bedienen: Ein Klick auf
  die Schiene springt an die entsprechende Stelle, und der Daumen lässt sich
  bei gedrückter linker Maustaste ziehen.
- Feste Hinweis- und Hilfstexte (insbesondere die Fußzeile) werden in hellem
  Weiß beziehungsweise hellem Grau statt dunkelgrau dargestellt.
- `r` oder `F5` aktualisiert Router-Status und Konfigurationsdateien sofort,
  `t` öffnet die Telemetrie-Ansicht, `q`/`Esc` beendet (außer während eines
  laufenden Vorgangs oder Dialogs).
- Die Telemetrie-Ansicht (`t`) zeigt dieselbe Momentaufnahme aus Router- und
  Host-Werten wie `deepthought telemetry`, jedoch als grafisches Dashboard im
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
  (aus den Zählerdeltas zwischen zwei Proben) der letzten 60 Sekunden. Im
  Router stehen die beiden Durchsatz-Sparklines kompakt in je einer Zeile neben
  ihrer Beschriftung. GPU- und CPU-Sparkline füllen die verfügbare Höhe im
  jeweiligen Panel; der CPU-Bereich wächst dabei mit der Terminalhöhe.
  Prozent-Sparklines (CPU, GPU) sind fest auf 0–100 % skaliert, damit der
  Füllstand absolut ablesbar bleibt; nur die Durchsatz-Sparklines skalieren auf
  den sichtbaren Maximalwert. Das Thread-Raster verwendet bei ausreichender Höhe
  breitere Balken und zentriert übrige Zeilen. Die Sparkline-Verläufe
  existieren nur im Speicher der laufenden Ansicht und werden beim Öffnen
  zurückgesetzt; es werden keine Verlaufsdaten persistiert. Auf schmalen oder
  niedrigen Terminals wechselt das Layout in eine gestapelte Anordnung
  (Modell/Router, GPU, CPU, CPU-Threads, Slots in voller Breite); bei knapper
  Höhe entfallen die Sparklines, damit alle Threads sichtbar bleiben. Ein
  Statusfeld oben zeigt `LIVE`, `LÄDT` oder
  `FEHLER`. Beim Öffnen wird sofort eine erste Probe gestartet und danach ohne
  Überlappung im Abstand von einer Sekunde aktualisiert; es gibt keine
  Countdown-Anzeige. `r`/`F5` löst eine sofortige Aktualisierung aus,
  `t`/`Esc` schließt die Ansicht wieder, `q` beendet die TUI. Schlägt eine
  Aktualisierung fehl, bleibt der letzte Stand sichtbar und der Fehler wird
  ausgewiesen. Während eines Modellwechsels oder Entladens ist die Ansicht
  geschlossen und startet keine Abfragen.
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
  Eintrag. Nach `Enter` im Eingabedialog folgt eine Bestätigung; erst `y`/`Enter`
  schreibt die Datei. Vor dem Schreiben wird der Dateiinhalt erneut gelesen:
  wurde die Datei extern geändert, wird nichts geschrieben. Das Schreiben ist
  atomar und erhält Kommentare, Format und Dateirechte. Sensible Werte werden
  in der TUI nicht bearbeitet; dafür das CLI mit `--stdin` verwenden.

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
- Für die Telemetrie liefert `GET /metrics?model=<ID>` Prometheus-Text mit den
  ungelabelten `llamacpp:`-Metriken (u. a. `prompt_tokens_seconds`,
  `predicted_tokens_seconds`, `requests_processing`, `requests_deferred`,
  `n_busy_slots_per_decode`, Token-Zähler, `prompt_seconds_total`,
  `tokens_predicted_seconds_total` und `n_tokens_max`) und im Header
  `Process-Start-Time-Unix` die Startzeit des Modellprozesses als monotone
  Mikrosekunden (`ggml_time_us()`/`CLOCK_MONOTONIC`, keine Unix-Sekunden). `GET
  /slots?model=<ID>` liefert JSON mit numerischen Slot-Feldern (`id`, `n_ctx`,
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
| `src/config.rs` | Tool-Konfiguration (TOML), Standardpfad, Pfadauflösung (absolut, relativ, `~/`), Rechteprüfung und schlüsselgeschützte Fehlerausgaben |
| `src/edit.rs` | Gemeinsame Helfer für Dateibearbeitung: sensibler Schlüsselabgleich, Lesen/Schreiben mit erhaltenen Dateirechten und atomarem Ersetzen, `stdin`-Wert |
| `src/models_ini.rs` | Formatwahrendes INI-Lesen/-Bearbeiten gemäß llama.cpp `b12977` inklusive Sektionen, Kommentaren und Maskierung |
| `src/opencode.rs` | JSONC-Lesen/-Bearbeiten über den CST (`jsonc-parser`), JSON-Pointer, Typinterpretation und Maskierung sensibler Felder |
| `src/cli.rs` | Argumente, API-Key-Quelle, gemeinsame Statusformatierung und Exitcodes |
| `src/lock.rs` | Gemeinsame, nicht blockierende Wechselsperre für CLI und TUI |
| `src/tui.rs` | `ratatui`-Oberfläche mit Modellliste, Aktionsschaltflächen, Parameterbereichen und Telemetrie-Ansicht, Zustandsmaschine, Hintergrund-Worker für Status/Telemetrie/Wechsel/Entladen und Terminal-Ereignisschleife |
| `src/telemetry.rs` | Lesende Telemetrie: Abfrage von Router-Metriken und Slots, lokale Host-Werte (`/proc`, `nvidia-smi`), Parser sowie Textformatierung mit Balkenanzeigen und optionaler ANSI-Farbe für das CLI; die TUI rendert dieselbe Momentaufnahme als grafisches Dashboard |
| `src/main.rs` | Dünner Einstieg |
| `config.example.toml` | Eingecheckte, schlüsselfreie Vorlage für die lokale Tool-Konfiguration |

TUI und spätere Benchmark-/Testläufe verwenden dieselbe Verwaltungslogik
(`app`) und denselben Telemetrie-Collector wie das CLI.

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
- Unit-Tests in `src/telemetry.rs`: Prometheus- und Slot-Parser (ohne
  Prompt-/Generierungstexte), `/proc`-Parser, `nvidia-smi`-Zeilenparser,
  Collector mit injizierter Host-Probe sowie Formatierung mit Balkenanzeigen,
  optionaler ANSI-Farbe und für genau ein, kein oder mehrere aktive Modelle.
- Unit-Tests in `src/models_ini.rs`, `src/opencode.rs` und `src/edit.rs`:
  INI-Grammatik und Sektionen, JSONC-Pointer und CST-Erhalt, Maskierung und
  Erkennung sensibler Schlüssel.
- Unit-Tests in `src/tui.rs`: Zustandsmaschine, Tastatur-, Maus- und
  Fokussteuerung (Klick, Mausrad, Dialog-Schaltflächen), Bestätigungs-/
  Fortschrittsdialoge, Statusfehler, veraltete Refresh-Antworten, Darstellung
  des zusammengeführten Fensters mit `TestBackend` inklusive heller Fußzeile
  und Scrollbar bei überlaufenden Listen inklusive Klick- und Ziehbedienung,
  Filterung der Parameter nach ausgewähltem Modell, Maskierung, Bearbeiten mit
  Bestätigung, grafische Telemetrie-Ansicht per `t`/`Esc` mit Balken,
  CPU-Thread-Raster, Sparkline-Verlauf (im Speicher, beim Öffnen
  zurückgesetzt), Mindestgröße des Hauptfensters 60×22 und der
  Telemetrie-Ansicht 60×34, 1-s-Aktualisierung ohne Countdown sowie
  Hintergrund-Worker für Status, Telemetrie, Wechsel und Entladen mit
  Fake-Backend.
- Unit-Tests in `src/lock.rs`: gegenseitiger Ausschluss, Freigabe und private
  Dateirechte.
- Unit-Tests in `src/config.rs` und CLI-Tests: Konfigurationsdatei, Vorlage
  ohne aktiven Schlüssel, absolute/relative/`~/`-Pfade, API-Key-Reihenfolge,
  Rechteprüfung und Fehlerausgaben ohne Schlüsselinhalt.

## Abnahme

Der aktuelle Abnahmestand (automatisierte Prüfung sowie lesende, wechselnde,
TUI- und Konfigurationsprüfungen am echten Router) ist in
[docs/abnahme.md](docs/abnahme.md) festgehalten. Weitere zustandsändernde
Aufrufe gegen den echten Router sowie Änderungen an den produktiven Dateien
`models.ini` und `opencode.jsonc` erfolgen nur nach ausdrücklicher Freigabe.
