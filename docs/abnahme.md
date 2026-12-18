# Abnahme – Meilenstein 1

Diese Abnahme wird nur nach ausdrücklicher Freigabe durchgeführt. Automatisierte
Tests (`cargo test`) benötigen weder GPU noch echten Router und sind separat
bereits ausgeführt. Der echte Router wird in folgenden Stufen geprüft; jede
zustandsändernde Stufe braucht eine eigene Freigabe.

## Sicherheitsrahmen

- Keine Secrets in Ausgaben, Logs, Argumenten oder diesem Dokument.
- `/etc/llm/llama.env` wird nicht ungefragt gelesen oder ausgegeben; der
  API-Key wird nur zur Laufzeit über `LLAMA_API_KEY` oder ausdrücklich per
  `--api-key-file` bereitgestellt.
- Keine Änderungen an Dienst, Konfiguration, `models.ini` oder Start/Neustart
  des Routers.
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

## 4. Abschluss

- Ergebnisse, Exitcodes und Abweichungen dokumentieren.
- Keine Secrets in Protokollen oder Commits.
- Ein Push zu GitHub und das Anlegen von Issues/PRs erfolgen nur nach
  ausdrücklicher Freigabe.
