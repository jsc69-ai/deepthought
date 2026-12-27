//! Aufgaben der Richtigkeitsprüfung: jede hat eine eindeutige Lösung.

use super::BenchPrompt;

/// Womit eine Antwort verglichen wird.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Solution {
    /// Eine dieser Antworten muss in der Schlusszeile `ANSWER: …` stehen.
    Answers(Vec<String>),
    /// MT-Bench-Frage 137: JSON mit Personen, Firmen und Orten.
    Entities,
}

impl Solution {
    /// Der Prompt mit der Bitte um eine Schlusszeile, die sich prüfen lässt.
    pub(super) fn request(&self, text: &str) -> String {
        match self {
            Self::Answers(_) => format!(
                "{text}\n\nThink step by step first. Then end your reply with one last line \
                 that contains only the final answer, without calculation or \
                 explanation, in this form:\nANSWER: <final answer>"
            ),
            Self::Entities => text.to_owned(),
        }
    }

    /// Lösung für die Anzeige.
    pub fn describe(&self) -> String {
        match self {
            Self::Answers(answers) => answers.join(" oder "),
            Self::Entities => "JSON mit den richtigen Personen, Firmen und Orten".to_owned(),
        }
    }

    /// Eine richtige Antwort, für den Simulationsmodus und Tests.
    pub(crate) fn example(&self) -> String {
        match self {
            Self::Answers(answers) => format!("ANSWER: {}", answers[0]),
            Self::Entities => r#"{"people": ["Adamson Emerson", "Dieter Zetsche", "Herbert Diess"],
 "organizations": ["Faraday", "Daimler AG", "Volkswagen"], "locations": ["Berlin", "Europe"]}"#
                .to_owned(),
        }
    }
}

const TABLE: &str = "Here is a list of orders (number; city; pieces; status):
1; Kiel; 12; open
2; Bonn; 7; open
3; Kiel; 5; shipped
4; Mainz; 9; open
5; Kiel; 8; open
6; Bonn; 14; shipped
7; Kiel; 3; open
How many pieces do the open orders from Kiel have in total?";

const PROGRAM: &str = "What does this Python program print?

```
values = [3, 1, 4, 1, 5, 9, 2, 6]
total = 0
for index, value in enumerate(values):
    if index % 2 == 0:
        total += value
    else:
        total -= 1
print(total)
```";

/// Schwere Programmieraufgaben: Name, Text und Ausgabe des Programms. Die
/// Lösungen stammen aus dem Ausführen, nicht aus dem Kopf; nach jeder Änderung
/// am Text neu bestimmen (siehe `coding/README.md`).
const CODING: [(&str, &str, &str); 12] = [
    (
        "Event-Loop (JS)",
        include_str!("coding/eventloop.txt"),
        "DAVBNUOPCQKHIJ",
    ),
    (
        "Drop (Rust)",
        include_str!("coding/drop.txt"),
        "afbc1n3km4hljge",
    ),
    (
        "Überlauf (C)",
        include_str!("coding/cint.txt"),
        "229, 88, 25416",
    ),
    ("NULL (SQL)", include_str!("coding/sql.txt"), "1039"),
    (
        "Fallen (Python)",
        include_str!("coding/python.txt"),
        "16, 36, 9, 20, 0",
    ),
    (
        "Regex (Python)",
        include_str!("coding/regex.txt"),
        "3, ababbabbab",
    ),
    ("Race Condition", include_str!("coding/race.txt"), "11"),
    ("Fehlersuche", include_str!("coding/binsearch.txt"), "16"),
    ("Bytecode", include_str!("coding/bytecode.txt"), "573"),
    ("Rekursion", include_str!("coding/rekursion.txt"), "21, 19"),
    (
        "LRU-Cache",
        include_str!("coding/lru.txt"),
        "7, 21, 4, 1, 0",
    ),
    (
        "Union-Find",
        include_str!("coding/unionfind.txt"),
        "4, 0, 1, 3, 3, 3, 3, 3, 3",
    ),
];

/// Schwere allgemeine Aufgaben aus BIG-Bench Extra Hard.
const BBEH: [(&str, &str, &str); 2] = [
    (
        "Neue Operatoren",
        include_str!("bbeh/multistep_arithmetic.txt"),
        "-1082",
    ),
    (
        "Lügner",
        include_str!("bbeh/web_of_lies.txt"),
        "yes, unknown, no",
    ),
];

pub fn check_prompts() -> Vec<BenchPrompt> {
    let task = |name: &str, source: &str, text: &str, solution: Solution| BenchPrompt {
        name: name.to_owned(),
        source: source.to_owned(),
        text: text.trim_end().to_owned(),
        custom: false,
        solution: Some(solution),
    };
    let answer = |answer: &str| Solution::Answers(vec![answer.to_owned()]);
    let mut prompts = vec![
        task(
            "Mathe",
            "MT-Bench, Frage 119",
            include_str!("mt_bench/119.txt"),
            answer("280"),
        ),
        task(
            "Logik",
            "MT-Bench, Frage 105",
            include_str!("mt_bench/105.txt"),
            answer("Alice"),
        ),
        task(
            "Daten auslesen",
            "MT-Bench, Frage 137",
            include_str!("mt_bench/137.txt"),
            Solution::Entities,
        ),
    ];
    let own = [
        (
            "Prozente",
            "A jacket costs 80 euros. The price is first raised by 25 percent and then lowered by 20 percent. What is the final price in euros?",
            "80",
        ),
        (
            "Tempo",
            "A train leaves at 14:35 and arrives at 17:10 on the same day. It covers 310 kilometres. What is its average speed in kilometres per hour?",
            "120",
        ),
        (
            "Primzahlen",
            "What is the sum of all prime numbers between 20 and 50?",
            "251",
        ),
        (
            "Alter",
            "Anna is three times as old as Ben. In 12 years she will be twice as old as Ben. How old is Ben now?",
            "12",
        ),
        (
            "Wochentag",
            "The first of March is a Wednesday. Which day of the week is the first of May in the same year?",
            "Monday",
        ),
        (
            "Reihenfolge",
            "Five people ran a race without ties. Carl finished before Dora but after Eva. Finn finished directly after Dora. Gina finished before Eva. Who finished third?",
            "Carl",
        ),
        (
            "Buchstaben",
            "How many times does the letter \"e\" occur in the word \"nevertheless\"?",
            "4",
        ),
        ("Programm lesen", PROGRAM, "10"),
        ("Tabelle", TABLE, "23"),
        (
            "Hexadezimal",
            "Convert the hexadecimal number 2F to a decimal number.",
            "47",
        ),
        (
            "Chemie",
            "What is the chemical symbol of the element with the atomic number 26?",
            "Fe",
        ),
        (
            "Hauptstadt",
            "What is the capital of Australia?",
            "Canberra",
        ),
    ];
    prompts.extend(
        own.into_iter()
            .map(|(name, text, solution)| task(name, "DeepThought", text, answer(solution))),
    );
    for (source, tasks) in [
        ("DeepThought, schwer", &CODING[..]),
        ("BBEH, schwer", &BBEH),
    ] {
        prompts.extend(
            tasks
                .iter()
                .map(|(name, text, solution)| task(name, source, text, answer(solution))),
        );
    }
    prompts
}
