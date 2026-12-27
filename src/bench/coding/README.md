# Schwere Programmieraufgaben

Eigene Aufgaben für DeepThought. Schwer sind sie, weil das Modell einen Ablauf
Schritt für Schritt verfolgen oder genaue Sprachregeln kennen muss.

Die Lösungen in `../tasks.rs` stammen aus dem Ausführen, nicht aus dem Kopf:

- Aufgaben mit Sprachangabe im Codeblock: Block unverändert ausgeführt, mit
  Python 3.14, Node.js 22, GCC (mit `-fsanitize=undefined`), rustc (Edition
  2021) und SQLite 3.46.
- `race.txt`: alle Reihenfolgen der Lese- und Schreibzugriffe durchprobiert, auf
  zwei Wegen.
- `bytecode.txt`: mit einem kleinen Interpreter nach den Regeln im Text.

Nach jeder Änderung an einem Text die Lösung neu bestimmen.
