# Abnahme – Meilensteine 1 bis 6

Diese Abnahme wird nur nach ausdrücklicher Freigabe durchgeführt. Automatisierte
Tests (`cargo test`) benötigen weder GPU noch echten Router und sind separat
bereits ausgeführt. Der echte Router wird in folgenden Stufen geprüft; jede
zustandsändernde Stufe und jeder Zugriff auf die produktiven Dateien
`models.ini` beziehungsweise `opencode.jsonc` braucht eine eigene Freigabe.

## Stand der Abnahme (19.12.2026)

- **Automatisierte Prüfung:** `cargo fmt --check`,
  `cargo clippy --all-targets -- -D warnings`, `cargo test` (175 Tests) und
  `cargo build --release` erfolgreich; Tests nutzen ausschließlich Fakes,
  lokale synthetische Stubs und synthetische Temporärdateien.
- **Milestone 1 (CLI):** Am echten Router erfolgreich geprüft: `status`,
  unbekanntes Ziel (Exitcode `4`), bereits geladenes Ziel (Exitcode `0`, keine
  Änderung) und ein bestätigter Modellwechsel mit anschließender
  Statusbestätigung.
- **Milestone 2 (TUI):** Bestätigter Modellwechsel in der TUI am echten Router
  erfolgreich durchgeführt; die Erfolgsmeldung erschien erst nach bestätigtem
  Endzustand und nannte das vorherige Modell. Die Oberfläche ist inzwischen zu
  einem Hauptfenster zusammengeführt (links Modellliste mit Lade-/Entlade-
  Schaltflächen, rechts Infos und Parameter des ausgewählten Modells) und
  unterstützt zusätzlich bestätigtes Entladen sowie `unload` im CLI; die neue
  Ansicht wurde vom Nutzer getestet und am 19.12.2026 freigegeben. Weitere
  optionale Prüfpunkte (z. B. gemeinsame Sperre zwischen TUI und CLI,
  Fehleranzeige bei nicht erreichbarem Router) sind automatisiert abgedeckt und
  können bei Bedarf separat live wiederholt werden.
- **Milestone 3 (Konfiguration):** `deepthought config` und `deepthought status`
  mit der lokalen Konfigurationsdatei erfolgreich geprüft; der API-Key kam aus
  `api_key` der Konfigurationsdatei, wurde nicht ausgegeben, und die Pfade zu
  `models.ini` sowie `opencode_jsonc` (inklusive `~/`-Auflösung) wurden korrekt
  angezeigt.
- **Milestone 4 (Dateianzeige und -bearbeitung):** umgesetzt und automatisiert
  geprüft (`models`/`opencode` mit `show`, `get`, `set`, `unset`, Maskierung,
  `--stdin` für sensible Werte, Format- und Rechteerhalt, atomares Schreiben).
  Vom Nutzer getestet und am 19.12.2026 ausdrücklich freigegeben; die
  Live-Abnahme ist damit abgeschlossen.
- **Milestone 5 (Parameter in der TUI):** umgesetzt und automatisiert geprüft
  (Parameterbereiche im zusammengeführten Hauptfenster, Filterung nach
  ausgewähltem Modell, Maskierung sensibler Werte, Bearbeiten mit Bestätigung,
  Ablehnung bei extern geänderter Datei, Mausbedienung und Scrollbars). Vom
  Nutzer getestet und am 19.12.2026 ausdrücklich freigegeben; die Live-Abnahme
  ist damit abgeschlossen.
- **Milestone 6 (Telemetrie):** umgesetzt und automatisiert geprüft
  (`deepthought telemetry` als einmalige Text-Momentaufnahme mit Balken und
  optionaler ANSI-Farbe, grafische `btop`-artige Telemetrie-Ansicht der TUI per
  `t` mit Balken, Sparklines über die ganze Breite im Speicher, sofortiger erster
  Probe und 1-s-Aktualisierung ohne Überlappung/Countdown, Router- und
  Host-Werte, optionale Fehler je Bereich, kein Modell/mehrere Modelle, keine
  Prompt-/Generierungstexte und keine Secrets in Ausgaben/Fehlern). Am
  20.12.2026 live am echten Router gelesen (siehe Abschnitt 7) und vom Nutzer
  getestet und ausdrücklich freigegeben; die Live-Abnahme ist damit
  abgeschlossen.
- **TUI-Download (HuggingFace):** umgesetzt und automatisiert geprüft
  (Suche/Repository-Dateien mit synthetischen Antworten, Shard-/mmproj-Auswahl,
  Bestätigungsformular und Vorschau, Range-Resume, SHA256-Prüfung und
  Wiederverwendung, Abbruch mit erhaltenem `.part`, Ablehnung doppelter oder
  unsicherer Ziele, Token nur an `huggingface.co` und nicht an Redirects,
  formatwahrende Registrierung in synthetischen Dateien mit Prüfung auf externe
  Änderungen, TUI-Ansicht und Fehler-/Erfolgsmeldungen). Am 21.12.2026 vom Nutzer live gegen echtes
  HuggingFace und den Router genutzt (siehe Abschnitt 8) und am 21.12.2026
  ausdrücklich freigegeben.
- **Nutzerabnahme:** Der Nutzer hat die Änderungen der Meilensteine 1 bis 5 am
  19.12.2026 und von Meilenstein 6 am 20.12.2026 getestet und freigegeben.
- Noch nicht live geprüft (nur automatisiert bzw. optionale Abnahmeschritte):
  Fehler- und Timeout-Pfade gegen den echten Dienst sowie die weiteren
  optionalen TUI-/Konfigurationsprüfpunkte unten. Zustandsändernde Aufrufe und
  Änderungen an produktiven Dateien erfolgen weiterhin nur nach ausdrücklicher
  Freigabe.

## Sicherheitsrahmen

- Keine Secrets in Ausgaben, Logs, Argumenten oder diesem Dokument.
- `/etc/llm/llama.env` wird nicht ungefragt gelesen oder ausgegeben; der
  API-Key wird nur zur Laufzeit über `--api-key-file`, `api_key` in der lokalen
  Tool-Konfigurationsdatei oder `LLAMA_API_KEY` bereitgestellt. Eine
  Konfigurationsdatei mit `api_key` oder `hf_token` muss `chmod 600` haben; in
  Git liegt nur die schlüsselfreie Vorlage `config.example.toml`. `hf_token`
  wird nur aus der Tool-Konfigurationsdatei gelesen, nur an
  `https://huggingface.co` gesendet und nie ausgegeben.
- Keine Änderungen an Dienst, Konfiguration, `models.ini`, `opencode.jsonc`
  oder Start/Neustart des Routers ohne ausdrückliche Freigabe. Die
  `models`-/`opencode`-Befehle werden für die Abnahme zunächst nur auf
  synthetischen Kopien/Temporärdateien mit eigener `--config` ausgeführt.
- Bei unerwartetem Verhalten abbrechen und den beobachteten Zustand melden;
  nichts wiederholt laden oder entladen.
- Parallele fremde Anfragen (z. B. Open WebUI) dürfen nicht absichtlich
  ausgesperrt werden.

## 1. Automatisierte Prüfung (ohne echten Dienst)

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Erwartung: alle Befehle erfolgreich; Tests kontaktieren nur lokale synthetische
Stubs beziehungsweise Fakes.

## 2. Lesende Abnahme (separate Freigabe erforderlich)

Nur `status`, keine zustandsändernden Endpunkte. Vorher prüfen, ob die
API-Key-Datei nur per `sudo` lesbar ist und ob der Aufruf mit `--api-key-file`
erfolgen soll. Der Schlüssel darf weder in der Shell-Historie noch in der
Ausgabe erscheinen.

```bash
# Beispiel; Pfad und sudo-Bedarf vorab abstimmen
deepthought --api-key-file /etc/llm/llama.env status
```

Erwartung:

- Exitcode `0`, Bestand und Zustände werden aus `GET /models` angezeigt.
- Kein Modell geladen: `Status: Kein Modell geladen` (nicht `Status unbekannt`).
- Router nicht erreichbar oder ungültige Antwort: `Status unbekannt: ...`,
  Exitcode `3`.
- Keine Ausgabe des API-Keys.

## 3. Zustandsändernde Abnahme (separate Freigabe erforderlich)

Vor jedem Test den Ausgangszustand mit `status` dokumentieren. Die Tests dürfen
den produktiven Dienst belasten, aber nicht neu starten oder umkonfigurieren.

1. **Unbekanntes Ziel** (keine Änderung):
   ```bash
   deepthought --api-key-file /etc/llm/llama.env switch nicht-existent
   ```
   Erwartung: Exitcode `4`; Ausgabe nennt Phase `Vorprüfung` und den zuletzt
   bestätigten Zustand; weder Entladen noch Laden werden aufgerufen.

2. **Bereits geladenes Ziel** (keine Änderung):
   - Ziel laut `status` bereits `loaded` und einziges aktives Modell.
   - `switch <ZIEL>` ausführen.
   - Erwartung: Exitcode `0`, Meldung „bereits geladen; nichts geändert“.

3. **Echter Modellwechsel** (nur mit verabredetem Ziel und freier GPU):
   - Ausgangszustand: ein anderes Modell geladen oder kein Modell geladen.
   - `switch <ZIEL>` ausführen und Fortschritt beziehungsweise Laufzeit
     beobachten.
   - Erwartung: Exitcode `0` nur nach bestätigtem Endzustand; `status` zeigt
     danach genau `<ZIEL>` als `loaded`.
   - Während des Ladens kann Open WebUI vorübergehend nicht antworten; der
     Tool-Aufruf sperrt den Router nicht.

4. **Fehler- und Timeout-Pfade** gegen den echten Dienst werden nicht
   künstlich provoziert. Sie sind durch die automatisierten Tests mit
   `FakeRouter`, virtueller Uhr und Timeouts abgedeckt (unbekannter oder
   abweichender Endzustand, Entlade-/Ladefehler, nicht bestätigtes Entladen).

## 4. TUI-Abnahme (separate Freigabe erforderlich)

Die TUI wird in einem interaktiven Terminal (per SSH oder lokal) gestartet.
Nicht-interaktive Aufrufe sind bereits automatisiert abgedeckt (Exitcode `2`
vor API-Key-Auflösung und ohne HTTP-Anfrage).

```bash
deepthought --api-key-file /etc/llm/llama.env tui
```

Lesende Prüfung (keine Zustandsänderung):

- Oberfläche startet nur im Terminal und zeigt Router-URL, Status und im linken
  Bereich die Modellliste mit Zustand; das geladene Modell ist mit `●`
  gekennzeichnet und vorausgewählt. Darunter stehen die Schaltflächen
  `[ Laden/Wechseln ]` und `[ Entladen ]`. Rechts erscheinen Infos zum
  ausgewählten Modell, darunter die llama-Parameter aus `models.ini`
  (Modellsektion und `[*]`) und darunter die OpenCode-Parameter aus
  `opencode.jsonc` für dieses Modell; sensible Werte sind maskiert, die
  Tastenhilfe ist sichtbar und der API-Key erscheint nirgends.
- `r`/`F5` aktualisiert Status und Dateien; `↑`/`↓`, `j`/`k`, `Bild auf`/`Bild
  ab`, `Pos1`/`Ende` ändern in der Modellliste die Auswahl und damit die
  Parameter rechts; `Tab`/`Umschalt+Tab` wechseln den Fokus zwischen Liste,
  Schaltflächen und Parameterbereichen; `q`/`Esc` beendet und stellt das
  Terminal wieder her.
- Mausbedienung: Klick auf eine Modellzeile wählt sie aus; Klick auf
  `[ Laden/Wechseln ]` beziehungsweise `[ Entladen ]` öffnet den
  Bestätigungsdialog, dessen Schaltflächen anklickbar sind. In den
  Parameterlisten wählt ein Klick die Zeile, ein weiterer Klick auf die
  ausgewählte Zeile öffnet die Bearbeitung; Mausrad scrollt die Listen. Nach
  dem Beenden ist die normale Terminal-Mausauswahl wieder aktiv.
- Die Fußzeile und feste Hinweistexte sind hell (Weiß bzw. helles Grau) und
  nicht mehr dunkelgrau.
- Überlaufende Auflistungen (Modelle, llama-Parameter, OpenCode-Parameter)
  zeigen rechts einen Scrollbar; bei vollständig sichtbaren Einträgen fehlt
  er. Der Scrollbar springt bei Klick auf die Schiene zur geklickten Position
  und lässt sich mit gedrückter linker Maustaste am Daumen ziehen.
- `Enter` in der Modellliste öffnet den Lade-/Wechseldialog, `u` beziehungsweise
  `Enter` auf `[ Entladen ]` den Entladedialog; `n`/`Esc` schließt ihn ohne
  Änderung.
- Router vorübergehend nicht erreichbar: Anzeige wechselt deutlich zu
  `Status unbekannt`, der letzte bekannte Bestand bleibt sichtbar, und Aktionen
  öffnen keinen Bestätigungsdialog. Nach erneutem `r` mit erreichbarem Router
  ist der Status wieder normal.
- Ist kein Modell geladen, erscheint `Kein Modell geladen` und nicht
  `Status unbekannt`.

Zustandsändernde Prüfung (nur nach eigener Freigabe und mit verabredetem Ziel):

1. **Bereits geladenes Ziel**: im Bestätigungsdialog wird „nichts geändert“
   angekündigt; nach `y` erscheint die Meldung „bereits geladen; nichts
   geändert“. Keine Zustandsänderung, `status` bleibt gleich.
2. **Echter Wechsel**: anderes Modell auswählen, `Enter`, dann `y`. Der Dialog
   zeigt Ziel, Phase und Laufzeit; währenddessen werden `q`/`Esc`/`Strg+C`
   ignoriert. Erfolg wird nur nach bestätigtem Endzustand gemeldet; danach
   zeigt die Oberfläche das Ziel als `loaded`, und `deepthought status` bestätigt
   denselben Zustand.
3. **Bestätigtes Entladen**: `deepthought unload <ZIEL>` sowie die
   Entlade-Schaltfläche in der TUI (mit vorheriger Bestätigung) entladen ein
   geladenes Modell; Erfolg wird erst nach bestätigtem Zustand „kein Modell
   aktiv“ gemeldet. Ein nicht geladenes Modell führt zu „nichts geändert“ ohne
   Zustandsänderung.
4. **Gemeinsame Sperre**: Während eines laufenden TUI-Wechsels oder -Entladens
   blockiert ein paralleles `deepthought switch ...` beziehungsweise
   `deepthought unload ...` mit Exitcode `6`, ohne den Router zu kontaktieren;
   umgekehrt verweigert die TUI den Start mit Hinweis auf einen bereits
   laufenden eigenen Vorgang. Ein beendeter Vorgang gibt die Sperre wieder
   frei; Open WebUI bleibt erreichbar.
5. Fehler- und Timeout-Pfade werden wie bei Meilenstein 1 nicht künstlich am
   echten Dienst provoziert; sie sind durch die Unit-Tests der TUI und des
   `FakeRouter` abgedeckt. Ein Abbruch des Terminals während eines Vorgangs ist
   kein unterstützter Abnahmefall; die TUI weist währenddessen darauf hin,
   das Terminal nicht zu schließen.

## 5. Konfigurationsabnahme (lesend, keine Zustandsänderung)

Vorab prüfen:

- Im Repository liegt ausschließlich die schlüsselfreie Vorlage
  `config.example.toml`; `git ls-files` beziehungsweise `git status` darf keine
  echte Konfigurationsdatei mit API-Key enthalten.
- Die Vorlage enthält nur auskommentierte Beispielfelder und keinen echten
  Schlüssel.

Lokale Konfiguration anlegen und schützen (echten Schlüssel nur in der lokalen
Datei, nicht in der Shell-Historie oder in Ausgaben):

```bash
mkdir -p ~/.config/deepthought
cp config.example.toml ~/.config/deepthought/config.toml
chmod 600 ~/.config/deepthought/config.toml
# api_key, models_ini und opencode_jsonc lokal in der Kopie eintragen
deepthought config
```

Erwartung:

- `deepthought config` zeigt Konfigurationsdatei, API-Key-Quelle (ohne Wert)
  sowie die aufgelösten Pfade zu `models.ini` und `opencode_jsonc` (absolut,
  relativ zur Konfigurationsdatei oder mit `~/` gegen `HOME`), Exitcode `0`,
  keine HTTP-Anfrage.
- Ohne `--api-key-file` und ohne `LLAMA_API_KEY` nutzen `status`, `switch` und
  `tui` den `api_key` aus der Konfigurationsdatei; der Schlüssel erscheint nie
  in Ausgaben.
- `--api-key-file` hat Vorrang vor `api_key` in der Konfigurationsdatei,
  `api_key` hat Vorrang vor `LLAMA_API_KEY`.
- Eine Konfigurationsdatei mit `api_key` und offenen Rechten (z. B. `0644`)
  wird mit Exitcode `2` und Hinweis auf `chmod 600` abgelehnt; dabei wird kein
  Schlüssel ausgegeben.
- Eine explizit per `--config` angegebene fehlende oder ungültige Datei führt zu
  Exitcode `2`; eine fehlende Standarddatei ist kein Fehler.
- Die reale Konfigurationsdatei bleibt außerhalb von Git
  (`$XDG_CONFIG_HOME/deepthought/config.toml` bzw.
  `~/.config/deepthought/config.toml`); lokale `config.toml` im Repository ist
  durch `.gitignore` ausgeschlossen.

## 6. Dateianzeige und -bearbeitung (synthetische Dateien; produktive Dateien nur nach Freigabe)

Automatisiert abgedeckt sind `show`, `get`, `set`, `unset`, Maskierung sensibler
Werte, `--stdin`-Pflicht, Format-/Rechteerhalt, atomares Schreiben und
Fehlerfälle (Exitcode `2` bei unkonfiguriertem Pfad/ungültiger Datei, `7` bei
fehlendem Eintrag). Für eine manuelle Prüfung ohne Berührung der produktiven
Dateien:

```bash
# Temporäre Kopien anlegen (Originale werden nicht gelesen oder verändert)
work="$(mktemp -d)"
cp -- /opt/llm/models/models.ini "$work/models.ini"
cp -- "$HOME/.config/opencode/opencode.jsonc" "$work/opencode.jsonc"
cat > "$work/config.toml" <<EOF
models_ini = "$work/models.ini"
opencode_jsonc = "$work/opencode.jsonc"
EOF
chmod 600 "$work/config.toml"

deepthought --config "$work/config.toml" models show
deepthought --config "$work/config.toml" opencode show
```

Hinweis: Das Kopieren der produktiven Dateien setzt eine ausdrückliche Freigabe
voraus; ohne diese nur mit vollständig synthetischen Beispieldateien testen.
Erwartung:

- `show` zeigt Kommentare und Struktur; sensible Werte wie `api-key`, `apiKey`,
  `token`, `secret` oder `password` erscheinen als `<redacted>`, nie im
  Klartext. Kein API-Key wird benötigt, keine HTTP-Anfrage gesendet.
- `get <SEKTION> <SCHLÜSSEL>` beziehungsweise `get <JSON-POINTER>` liefert den
  Wert; fehlende Einträge enden mit Exitcode `7`.
- `set`/`unset` ändern nur die betroffene Stelle; Kommentare, Leerzeilen,
  Leerzeichen, Zeilenenden, JSONC-Einrückung und übrige Felder bleiben erhalten,
  Dateirechte bleiben gleich. Sensible Werte werden nur mit `--stdin`
  angenommen; der Wert erscheint nicht in Ausgabe oder Fehlern.
- Ungültige INI-/JSONC-Dateien enden mit Exitcode `2`, ohne Dateiinhalte in der
  Fehlermeldung auszugeben.
- Produktive `models.ini` oder `opencode.jsonc` werden für diese Prüfung nicht
  geändert. Ein Test an den produktiven Dateien (mit vorheriger Sicherung und
  separater Freigabe) ist ein eigener Abnahmeschritt; ein Neustart des Routers
  gehört nicht dazu.

## 7. Telemetrie-Abnahme (lesend, keine Zustandsänderung)

Die Telemetrie ist ausschließlich lesend. Sie fragt `GET /models`, bei genau
einem aktiven Modell zusätzlich `GET /metrics?model=<ID>&autoload=false` und
`GET /slots?model=<ID>&autoload=false` ab und liest lokale Systemwerte (`/proc`,
`nvidia-smi`). Sie ändert keine Modelle und schreibt keine Dateien; Verlaufs-
daten werden nicht dauerhaft gespeichert (die TUI hält Sparklines nur im
Speicher der laufenden Ansicht).

```bash
deepthought --api-key-file /etc/llm/llama.env telemetry
deepthought --api-key-file /etc/llm/llama.env tui   # danach t drücken
```

Erwartung:

- Überholt seit 26.12.2026 (JSON statt Text, siehe „Telemetrie als JSON“):
  `deepthought telemetry` gibt eine einmalige deutsche Text-Momentaufnahme mit
  Abschnitten `Modell` und `Host` sowie Unicode-Balkenanzeigen für CPU, RAM,
  Swap, GPU und VRAM aus, darunter ein Balkenraster mit der Auslastung jedes
  logischen CPU-Threads (`T00` … `TNN` mit Prozentwert), und beendet mit
  Exitcode `0`, sobald `/models` erfolgreich gelesen wurde. Am Terminal sind
  die Balken farbig (rot/gelb/grün nach Auslastung); in einer Pipe oder mit
  `NO_COLOR`/`TERM=dumb` erscheinen keine ANSI-Codes.
- Bei genau einem aktiven Modell erscheinen Modell-ID, Zustand, Laufzeit (aus
  `Process-Start-Time-Unix`, umgerechnet über die Host-Uptime; siehe den
  Nachtrag unten), Router-Metriken (Anfragen, kumulierter Durchsatz
  aus Token- und Verarbeitungszeit-Zählern, Tokens) und
  Slot-Zahlen; Prompt- und Generierungstexte aus `/slots` tauchen nirgends
  auf.
- Kein Modell geladen: Ausgabe nennt „Kein Modell geladen.“ und zeigt
  weiterhin die Host-Werte. Mehrere aktive Modelle: Ausgabe nennt sie
  ausdrücklich und fragt `/metrics` beziehungsweise `/slots` nicht ab.
- Host: CPU gesamt und je logischem Thread (`/proc/stat`), Load Average, RAM,
  Swap und GPU-Werte des ausführenden Rechners erscheinen; fehlt `nvidia-smi`,
  werden die übrigen Werte weiterhin angezeigt und die GPU als nicht verfügbar
  gemeldet. Ist `/metrics` oder `/slots` am
  Router nicht aktiviert (`--metrics`/`--slots`), wird nur der jeweilige
  Bereich als nicht verfügbar ausgewiesen; Exitcode bleibt `0`.
- Ist `/models` nicht erreichbar oder ungültig, erscheint `Status unbekannt:`
  auf `stderr`, Exitcode `3`, und der API-Key taucht nicht auf.
- In der TUI öffnet `t` die eigene grafische Telemetrie-Ansicht mit farbigen
  Bereichen, Balkenanzeigen, dem Raster aller CPU-Threads (`CPU-Threads`) und
  Sparklines (CPU, GPU sowie Prompt-/Generierungsdurchsatz je
  Messintervall aus Slots oder Zählerdeltas; eine Spalte je Sekunde, nur im Speicher, gemeinsam mit
  dem Hauptfenster). Im breiten Layout stehen links Modell/Router oben, GPU
  darunter über die restliche Höhe und Slots unten links unter der GPU (halbe
  Breite), rechts CPU oben über die verfügbare Höhe und CPU-Threads darunter
  in kompakter Höhe. Das CPU-Panel zeigt den Prozessornamen aus `/proc/cpuinfo`
  als erste Zeile. Im GPU-Panel stehen Temperatur, Leistung und Takt in einer
  Zeile (ausgeschrieben, wenn die Breite reicht, sonst `Temp.`/`Leist.`);
  Slot-Zeilen passen Status, Kontext und Token in eine Zeile ohne Trennpunkte.
  Die Durchsatz-Sparklines im Router sind einzeilig und
  stehen neben ihrer Beschriftung. GPU- und CPU-Sparkline füllen die verfügbare
  Höhe im jeweiligen Panel; der CPU-Bereich wächst mit der Terminalhöhe.
  Prozent-Sparklines (CPU, GPU) sind fest auf 0–100 % skaliert; nur die
  Durchsatz-Sparklines skalieren auf den sichtbaren Maximalwert. Das
  Thread-Raster nutzt
  so wenige Spalten, wie die Höhe zulässt, und füllt die ganze Breite. Beim
  Öffnen startet sofort eine erste Probe; danach aktualisiert die Ansicht etwa
  jede Sekunde ohne überlappende Abfragen und ohne Countdown-Anzeige.
  `r`/`F5` aktualisiert sofort, `t`/`Esc` schließt die Ansicht, `q` beendet die
  TUI. Das Hauptfenster benötigt mindestens 60×22; die Telemetrie-Ansicht
  benötigt 60×34 und zeigt darunter einen Vergrößerungshinweis. Auf schmalen
  Terminals stapelt sich das Layout (Modell/Router, GPU, CPU, CPU-Threads,
  Slots in voller Breite); bei knapper Höhe entfallen die Sparklines, damit alle Threads
  sichtbar bleiben. Bei einem Aktualisierungsfehler bleibt der letzte Stand sichtbar,
  der Status zeigt `FEHLER` und der Fehler wird angezeigt.
- Während eines Modellwechsels oder Entladens bleibt die Telemetrie-Ansicht
  geschlossen; Telemetrie löst keine Zustandsänderung aus und verwendet
  dieselbe API-Key-Quelle wie die übrigen Befehle.

### Ergebnis der Live-Prüfung am 20.12.2026

Der Router wurde mit `--metrics` neu gestartet (das genutzte `--slots` war
bereits aktiv). `deepthought telemetry` las anschließend `/models`, `/metrics`
und `/slots` sowie die Host-Werte und endete mit Exitcode `0`: Modellzustand,
Anfragen, kumulierter Durchsatz, Token-Zähler, Slot-Zahlen sowie Host-/GPU-Anzeigen
(inklusive CPU-Thread-Raster) vorhanden; die 501-Meldung für `/metrics`
verschwand. Die Modell-Laufzeit
zeigte `unbekannt`, weil der Router b12977 im Header `Process-Start-Time-Unix`
einen Mikrosekunden-Zeitstempel (`t_start = ggml_time_us()`) und damit keine
Unix-Sekunden liefert; DeepThought übernimmt nur Zeitpunkte, die nicht nach der
Beobachtungszeit liegen, und bleibt ansonsten bei `unbekannt`.

Der Nutzer hat den Stand von Meilenstein 6 am 20.12.2026 getestet und
freigegeben. Die Modell-Laufzeit wurde damals bewusst nicht weiterverfolgt.

### Nachtrag vom 21.12.2026: Laufzeit-Fix

Die Ursache wurde am Quellstand von b12977 (`1579b0254`) bestätigt:
`Process-Start-Time-Unix` wird aus `metrics.t_start = ggml_time_us()`
(`server-context.cpp`, `server-common.h`) gesetzt; `ggml_time_us()` nutzt
`clock_gettime(CLOCK_MONOTONIC)` (`ggml/src/ggml.c`) und liefert damit
monotone Mikrosekunden seit dem Booten, keine Unix-Sekunden. Im
Prometheus-Text gibt es keinen alternativen Startzeit-Wert.

Da der Router auf demselben Host läuft (`192.168.178.42` ist die lokale
Adresse von `enp4s0`), rechnet DeepThought den Header-Wert nun über die
Host-Uptime aus `/proc/uptime` in Laufzeit-Sekunden um. Der Rohwert heißt
`process_start_monotonic_us`; Wert `0`, fehlende oder unplausible Uptime
sowie Ergebnisse außerhalb von `0 ..= Uptime` (etwa ein
Unix-Mikrosekunden-Zeitstempel) ergeben weiterhin „unbekannt“.

## 8. HuggingFace-Download und Löschen (TUI; automatisiert geprüft, live genutzt am 21.12.2026)

Der Download ist ausschließlich über die TUI erreichbar (`d`/`D`); es gibt
keinen CLI-Downloadbefehl. Automatisierte Tests decken die gesamte Kette mit
synthetischen HTTP-Antworten in `src/hf/tests.rs` und Temporärdateien ab:

- Suche mit GGUF-Filter und Detailangaben zum ausgewählten Treffer
  aus einer einzigen Anfrage (am 23.12.2026 zusätzlich lesend gegen das echte
  HuggingFace geprüft, auch mit beschränktem Zugang); Dateiliste mit gruppierten Shards und
  getrennten `mmproj`-Dateien; GGUF-Kontextlänge aus dem Kopf mit Fallback.
- Bestätigungsformular mit editierbarer Model-ID, Anzeigename, Kontext-/Ausgabelimit,
  optionaler `mmproj` und Vorschau der geplanten `models.ini`-/`opencode.jsonc`-Einträge;
  Ablehnung doppelter IDs/Einträge, unsicherer Dateinamen/Traversal und
  unvollständiger/mehrdeutiger Shards.
- Download nur nach `<models_dir>/<Model-ID>/<Dateiname>` (auch aus sicheren
  Repository-Unterordnern wie Quantisierungsordnern, flach abgelegt; versteckte
  Ordner ignoriert, doppelte Basisnamen/Traversal abgelehnt) mit Range-Resume über
  `.part`, Status-`200`-Neustart, SHA256-Verifikation, atomarem Umbenennen und
  Wiederverwendung vollständiger Dateien nur bei passender Prüfsumme; Abbruch
  erhält `.part` und meldet keinen Erfolg.
- Token nur an `https://huggingface.co` (nicht an Redirect-Ziele), manuelle
  Redirects, HTTPS-Pflicht; `Debug`-Ausgaben und Fehler ohne Token.
- Registrierung erst nach Verifikation aller Dateien: `models.ini` erhält
  `[<ID>]`, `model = <absoluter Pfad>`, optional `mmproj = <absoluter Pfad>`;
  `opencode.jsonc` erhält `/providers/<opencode_provider>/models/<ID>` (oder `/provider/…`, je nach Datei) (Standard `DeepThought`) mit `name` und
  `limit.context`/`limit.output`. Kommentare, Format und Rechte bleiben
  erhalten; externe Änderungen brechen ohne Überschreiben ab, ein
  Schreibfehler der zweiten Datei versucht den Rollback der ersten. Der Router
  wird nicht neu gestartet; die TUI lässt ihn seine Modellliste neu einlesen.
- TUI-Zustände und Meldungen: Suche, kompakte einzeilige Trefferliste mit
  Detailzeilen für die Auswahl und Kürzung bei Platzmangel, Quantisierungsauswahl,
  Bestätigung, Fortschritt (Datei/Bytes/Balken/Phase), Abbruchhinweis,
  Fehlerphase und Erfolg erst nach Verifikation/Registrierung; veraltete
  Worker-Ereignisse werden ignoriert.

Live-Nutzung am 21.12.2026 durch den Nutzer am echten Router: Download zweier
Q2-/PQ2-Varianten von `Ternary-Bonsai-2.5-27B` samt `mmproj` aus HuggingFace
nach `/opt/llm/models/<ID>/`, SHA256-Verifikation, Registrierung in `models.ini`
und `opencode.jsonc` (`/providers/DeepThought/...`), Löschen der nicht ladbaren
PQ2_0-Variante mit der Löschfunktion (Einträge und Dateien), Router-Neustart,
Laden und Anfrage mit MTP (`spec-type = draft-mtp`, Akzeptanzrate etwa 67 %).
Der Nutzer hat Download und Löschen am 21.12.2026 ausdrücklich freigegeben. Zusätzlicher optionaler
Ablauf für weitere Prüfungen, nur nach ausdrücklicher Freigabe:

1. `models_dir` (oder `--models-dir`) auf ein beschreibbares Testverzeichnis
   zeigen; `hf_token` nur bei gated/privatem Testrepo in einer `0600`-Datei.
2. `deepthought --config <test-config> tui` starten, `d` drücken, suchen,
   Repository und Quantisierung wählen, Bestätigungsdialog prüfen und mit
   `Enter` starten; Fortschritt beobachten.
3. Erfolg nur bei „Download erfolgreich und SHA256-verifiziert“, danach
   `<models_dir>/<ID>/...` und die formatwahrenden Einträge in den
   Test-Kopien von `models.ini`/`opencode.jsonc` prüfen. Der Router
   liest seine eigene `models.ini` neu ein, nicht die Test-Kopie; die Meldung,
   dass das Modell im Bestand fehlt, ist hier also richtig.
4. Abbruch mit `Esc`/`q` während des Downloads prüfen: `.part` bleibt für
   Resume erhalten, kein Erfolg; erneuter Lauf setzt per Range fort.
5. Keine produktiven `models.ini`/`opencode.jsonc` oder `models_dir`-Inhalte
   ohne separate Freigabe beschreiben; keine Secrets in Protokollen.

### Einschätzung und Ranking der Quantisierungen (23.12.2026)

Automatisiert geprüft (`src/hf/fit.rs`, `src/hf/tests.rs`,
`src/tui/download/tests.rs`). Gegenprobe an den Kopfdaten der vier lokalen Modelle:
dreimal `GPU`, `qwen4-IQ4_XS` als `GPU+RAM`, wie im tatsächlichen Betrieb; der
geschätzte Bedarf lag höchstens 0,7 GiB neben dem früher gemessenen VRAM.
Zusätzlich lesend mit echten HuggingFace-Repositories in der TUI
(`--simulation`): kleines, großes und MoE-Modell. Ein Download mit anschließendem
Vergleich der Vorhersage ist nicht dokumentiert. Der Nutzer hat die erweiterte
Suche und das Ranking am 23.12.2026 freigegeben.

Danach ergänzt: MTP wird vorausgewählt, eingerechnet, bei separater Datei mit
heruntergeladen und in `models.ini` eingeschaltet. Automatisiert geprüft; lesend mit
echten Repositories (separat: `unsloth/gemma-4-12b-it-GGUF`, eingebaut:
`unsloth/Qwen3.6-35B-A3B-MTP-GGUF`, ohne MTP); eine getrennte Router-Instanz b12977
nimmt `spec-type` und `model-draft` an. Der Nutzer hat den Stand am 23.12.2026
getestet und freigegeben; Messwerte aus einem echten Betrieb mit separater
MTP-Datei sind hier nicht festgehalten.

### Modell löschen (TUI)

`x`/`Entf` oder die Schaltfläche „Löschen (x)“ öffnet einen Bestätigungsdialog
mit Auflistung (`models.ini`-Sektion, `opencode.jsonc`-Einträge, Ordner und
Dateien mit Größe). Automatisiert geprüft (`src/remove.rs`, `src/tui/delete/tests.rs`):
Ablehnung geladener Modelle, Einträge vor Dateien mit Rollback, Prüfung auf
externe Änderungen, keine Löschung bei Links, Unterordnern, fremden Ordnern,
losen Dateien (dann nur Einträge) oder von anderen Sektionen genutzten Dateien,
auch wenn diese über Links oder relative Pfade angegeben sind. Unmittelbar vor dem Löschen wird der
Router erneut abgefragt.
Live genutzt am 21.12.2026 (siehe oben).

### Modellliste neu einlesen (23.12.2026)

Automatisiert geprüft (`tests/app_tests.rs`, `tests/router_tests.rs`,
`src/tui/event_loop.rs` und die Tests je TUI-Modul). Zusätzlich in der TUI gegen
eine getrennte Router-Instanz b12977 auf `127.0.0.1` mit Test-`models.ini`: neuer
Eintrag erscheint, gelöschter verschwindet, unbeteiligtes geladenes Modell bleibt,
geändertes geladenes Modell wird mit vorheriger Warnung entladen, ungültiger
Eintrag wird gemeldet und mit `r` nachgeholt. Am Produktivrouter wurde nur das
Neueinlesen der unveränderten `models.ini` geprüft; der Bestand blieb gleich.
Der Nutzer hat den Stand am 23.12.2026 getestet und freigegeben.

### Korrekturen vom 23.12.2026

Nach der Live-Nutzung geändert und automatisiert geprüft: erneute
Zustandsprüfung und Wechselsperre beim Löschen, Erkennung geteilter Dateien über
Links, mehrseitige HuggingFace-Dateilisten, Registrierung bereits fertiger
Dateien beim erneuten Download sowie Abbruch bei hängender Verbindung. Die
Dateiliste wurde zusätzlich lesend gegen das echte HuggingFace geprüft, das
Löschen in der TUI mit `--simulation`.

Am 23.12.2026 am echten Router geprüft, das Löschen dabei nur mit Testdateien in
einem temporären Ordner:

- CLI und TUI: Wechsel, Entladen, gemeinsame Sperre (Exitcode `6`), unbekanntes
  Modell (`4`), falscher API-Key und nicht erreichbarer Router (`3`).
- Löschen: abgelehnt, wenn das Modell bei offenem Dialog per CLI geladen wurde,
  während eines Wechsels und bei geteilten Dateien über Links oder relative Pfade.
- Telemetrie: Entladen bei offener Telemetrie-Ansicht bleibt bestätigt. Vorher lud
  der Router das Modell durch die Abfrage wieder; behoben mit `autoload=false`.

Nur automatisiert geprüft sind die erneute Registrierung nach einem Fehlschlag und
der Abbruch bei hängender Verbindung.

### Neugestaltung „Leitstand“ und Adresse in der Konfiguration (24.12.2026)

- Das Hauptfenster zeigt oben Durchsatz, GPU und CPU mit Verlauf, in der
  Modellliste Größe und geschätzten VRAM-Bedarf und darunter den belegten VRAM.
- Der laufende Durchsatz kommt aus dem Fortschritt der Slots. An einem lokalen
  Router (llama.cpp Build 13171, GTX 950M) zeigte die TUI bei zwei
  gleichzeitigen Anfragen 16 tok/s; der Server meldete für eine davon 8 tok/s.
- `/slots` wird im Hauptfenster nur während laufender Anfragen abgefragt.
- Balken und Diagramme der Telemetrie-Ansicht nutzen die ganze Breite.
- `url` in der Konfigurationsdatei: `status` erreicht den lokalen Router ohne
  weitere Angaben.

Der Nutzer hat den Stand am 24.12.2026 getestet und freigegeben. Am Router auf
DeepThought (Build 12977) wurde dieser Stand noch nicht geprüft.

### Parameter hinzufügen und entfernen (24.12.2026)

- `n` oder `[ + Neu ]` öffnet die Auswahl mit Suche und Erklärung für llama und
  OpenCode, `Entf` entfernt den ausgewählten Parameter nach Bestätigung.
- Der Dialog „Eintrag bearbeiten“ zeigt dieselbe Erklärung.
- `v` verschiebt einen llama-Parameter zwischen `[*]` und dem Modell.
- Maus: Klicks werden im Simulationsmodus nach 2 bis 17 ms gezeichnet, auch
  direkt nach schnellem Drehen am Mausrad. Über SSH ist das nicht gemessen.
- Automatisiert geprüft (`src/params/`, `src/tui/config/tests.rs`) und im
  Simulationsmodus bei 60×22, 80×24 und 120×36 Zeichen angesehen.
- Gelesen wurde die echte Liste von llama.cpp Build 13171. Die Ausgabe von Build
  12977 auf DeepThought ist noch nicht geprüft; dort muss `llama_server` in der
  Konfigurationsdatei stehen.

Der Nutzer hat den Stand am 24.12.2026 getestet und freigegeben.

### Benchmark (24.12.2026)

- `b` öffnet die Ansicht: Tests an- und abwählen, Kommentar, Warmlauf, mehrere
  Läufe, Mittelwerte, Tabelle der letzten Ergebnisse, `benchmarks.csv`.
- Automatisiert geprüft (`src/bench/tests.rs`, `src/tui/bench/tests.rs`,
  `tests/router_tests.rs`) und im Simulationsmodus bei 60×22, 80×24, 120×34 und
  130×34 Zeichen angesehen.
- Kurze Läufe auf dem lokalen Rechner mit llama.cpp Build 13171: Messen,
  Speichern und Abbrechen. Überschreiben bei gleichem Key ist nur automatisiert
  geprüft.
- Auf DeepThought vom Nutzer ausgeführt: am 26.12.2026 mit Build 12977, auch mit
  MTP (Ternary-Bonsai, Qwen4), am 27.12.2026 mit Build 13723 (NemoChonk und
  Inkling mit DSpark-Entwurfsmodell).

Vom Nutzer am 25.12.2026 freigegeben.

### Richtigkeitsprüfung (25.12.2026)

- `m` in der Benchmark-Ansicht: 15 Aufgaben mit Lösung, eigene über
  `<Name>.antwort.txt`, Ergebnisse in `richtigkeit.csv`.
- Rechtes Feld: Ausgabe des Modells je Aufgabe und Lauf (`p`), Prompt und
  Ausgabe blätterbar.
- Automatisiert geprüft (`src/bench/tests.rs`, `src/tui/bench/tests.rs`,
  `tests/router_tests.rs`), auch mit dem simulierten Router.
- Kurze Läufe über die Bibliothek (nicht über die TUI) mit einem eigenen
  lokalen Server, llama.cpp Build 13171, Qwen3-1.7B auf der CPU: sechs der
  15 Aufgaben, dazu eine absichtlich abgeschnittene Antwort.
- Auf DeepThought (Build 12977) liefen am 26.12.2026 alle 15 Aufgaben mit
  mehreren Modellen durch, auch mit solchen, die Überlegungen ausgeben.

Vom Nutzer am 25.12.2026 freigegeben.

### Telemetrie als JSON (26.12.2026)

`deepthought telemetry` gibt statt Text mit Balken einen kurzen JSON-Bericht aus,
mit Einstellungen und VRAM-Bedarf je Modell und den letzten Startfehlern aus dem
Protokoll des Routers. Automatisiert, in der Simulation und auf DeepThought
geprüft:

- Der Dienst schreibt dort nicht ins Journal, sondern nach
  `/opt/llm/logs/server.log`; deshalb blieb `last_starts` zuerst leer. Die Datei
  wird jetzt aus der Dienstdefinition ermittelt und gelesen (kein `log_error`).
- Nach dem gescheiterten Start von NemoChonk mit Build 12977 steht der Grund in
  `last_starts`: `unknown model architecture: 'nemochonk'`.
- Modelle, die der Router nicht mehr kennt, erscheinen nicht in `last_starts`.

Vom Nutzer am 26.12.2026 freigegeben.

### llama.cpp Build 13723 (27.12.2026)

Der Dienst auf DeepThought läuft seit dem 27.12.2026 mit `b13723` (`a08d6ab72`)
statt `b12977`, `llama_server` in der Tool-Konfiguration zeigt darauf. Geprüft
mit einer getrennten Router-Instanz auf `127.0.0.1` und der `models.ini` des
Dienstes, `status`, `switch` und `unload` auch am Dienst selbst:

- `switch` und `unload` mit `qwen3-8b`, `GET /models?reload=1`.
- `telemetry` während und nach einer Antwort: Token/s, Slots und Laufzeit; der
  Header `Process-Start-Time-Unix` enthält weiterhin monotone Mikrosekunden.
- `qwen3-8b`, `inkling-2-mini` und `Ternary-Bonsai-2.5-27B-Q2_0-mtp` (mit MTP)
  laden und antworten.
- Die Parameterliste wird gelesen (252 Einträge); `service-sock` gilt nur für den
  Router und fehlt deshalb.
- NemoChonk (`UD-IQ2_XXS`) lädt und antwortet im Dienst; die Richtigkeitsprüfung
  lief damit in der TUI durch (15 Aufgaben, vom Nutzer am 27.12.2026 ausgeführt).
- Der Geschwindigkeits-Benchmark lief mit diesem Build in der TUI durch
  (NemoChonk und Inkling, vom Nutzer am 27.12.2026 ausgeführt).
- Noch nicht geprüft: übrige TUI mit diesem Build.

### Schwere Aufgaben der Richtigkeitsprüfung (27.12.2026)

- 14 schwere Aufgaben zusätzlich zu den 15 leichten: zwölf zum Programmieren
  (eigene), zwei aus BIG-Bench Extra Hard. Standardlänge jetzt 8192 Token, 16384
  wählbar; Leerzeichen um Kommas zählen beim Vergleich nicht.
- Alle Lösungen durch Ausführen oder unabhängiges Nachrechnen bestätigt.
- Gemessen auf DeepThought mit einem eigenen `llama-server` (Build 13723) und
  `Inkling-2-Mini-UD-Q2_K_XL`, je Aufgabe ein Lauf, über ein Skript statt über
  die TUI: sieben richtig, eine falsch (Union-Find), sechs auch bei 16384 Token
  abgeschnitten (Event-Loop, Drop, Überlauf, Race Condition, Regex, Neue
  Operatoren), dabei zum Teil in Endlosschleifen.
- Abgeschnittene Antworten nennen den Grund (`Loop`, `Limit`, „gekürzt“), auch
  im Simulationsmodus.
- In der TUI auf DeepThought vom Nutzer am 27.12.2026 ausgeführt, je ein Lauf:
  NemoChonk `UD-IQ2_XXS` mit 16384 Token 11 richtig und 3 abgeschnitten,
  Inkling Q2 mit 16384 Token 7 richtig, 1 falsch und 6 abgeschnitten, Inkling
  Q4 mit 8192 Token 5 richtig und 9 abgeschnitten. Als Grund stand dort
  „gekürzt“; `Loop` und `Limit` sind nur automatisiert geprüft.

### Token/s bei der Richtigkeitsprüfung (26.12.2026)

- Token/s je Aufgabe, je Antwort und im Ergebnis; neue Spalten in
  `richtigkeit.csv`, ältere Dateien bleiben lesbar.
- Der Router wird jetzt auch während der Richtigkeitsprüfung nicht abgefragt.
- Automatisiert geprüft; seit dem 26.12.2026 stehen die Werte auch in den
  Ergebnissen von DeepThought.

### Ergebnisse filtern und löschen (25.12.2026)

- In beiden Arten: geladenes Modell als Vorgabe, `f` für andere Modelle, `/` für
  die Suche, `x`/`Entf` löscht eines, `X` alle angezeigten.
- Automatisiert geprüft; in der Simulation bei 60×22 und 100×30 angesehen.

Vom Nutzer am 25.12.2026 freigegeben; auf DeepThought noch nicht geprüft.

### Tabs (25.12.2026)

Automatisiert und in der Simulation geprüft (60×22, 80×36, 120×36). Noch zu
prüfen, am besten auf DeepThought:

- Tabs per Klick und mit `1` bis `4` wechseln, auch über SSH.
- Benchmark starten und wechseln: Der Lauf geht weiter, Laden, Entladen und
  Löschen sind gesperrt, der Router pausiert nur bei der Geschwindigkeit.
- Download starten und wechseln: Er läuft weiter und trägt das Modell ein.
- `q` während eines Laufs fragt nach.

Vom Nutzer am 25.12.2026 freigegeben; auf DeepThought noch nicht geprüft.

### Simulationsmodus (`--simulation`, ohne Router und Konfiguration)

Automatisiert geprüft (`src/simulation/tests.rs`, `src/tui/simulation/tests.rs`,
`tests/cli_tests.rs`); die TUI im Simulationsmodus wurde am
23.12.2026 nach dem Umbau der TUI vom Nutzer getestet und freigegeben. Das
ersetzt keine Prüfung am echten Router; zu dieser siehe den vorigen Abschnitt.

## 9. Abschluss

- Ergebnisse, Exitcodes und Abweichungen dokumentieren.
- Keine Secrets in Protokollen oder Commits.
- Ein Push zu GitHub und das Anlegen von Issues/PRs erfolgen nur nach
  ausdrücklicher Freigabe.
