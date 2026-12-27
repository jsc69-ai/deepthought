use super::*;
use crate::app::BackendError;
use crate::telemetry::{RouterMetrics, SlotTelemetry, TelemetryBackend};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use tempfile::TempDir;

const MODELS: &str = r#"{"data":[
 {"id":"a","status":{"value":"loaded","args":["/opt/llama-server","--host","127.0.0.1","--port","4","--alias","a",
  "--model","/m/a.gguf","--mmproj","/m/p.gguf","--temp","-1","--jinja","--ctx-size","8192","--api-key","geheim"]}},
 {"id":"b","status":{"value":"unloaded","args":[]}}]}"#;

#[test]
fn settings_are_sorted_and_free_of_ports_paths_and_keys() {
    let model = parse_running_model(MODELS).unwrap().unwrap();
    assert_eq!(model.id, "a");
    assert_eq!(model.settings, "ctx-size=8192 jinja mmproj=p.gguf temp=-1");
    let none = MODELS.replace("\"loaded\"", "\"loading\"");
    assert_eq!(parse_running_model(&none).unwrap(), None);
    let both = MODELS.replace("\"unloaded\"", "\"loaded\"");
    assert_eq!(parse_running_model(&both).unwrap(), None);
}

#[test]
fn stream_yields_timings_and_reports_errors_and_cancel() {
    let done = r#"data: {"choices":[{"finish_reason":null,"delta":{"role":"assistant","content":null}}]}

data: {"choices":[{"finish_reason":null,"delta":{"reasoning_content":"x"}}]}

data: {"choices":[{"finish_reason":null,"delta":{"content":"y"}}]}

data: {"choices":[{"finish_reason":"stop","delta":{}}],"system_fingerprint":"b1-x","timings":{"prompt_n":15,"prompt_per_second":46.5,"predicted_n":15,"predicted_per_second":29.5,"draft_n":20,"draft_n_accepted":15}}

data: [DONE]
"#;
    let read = |text: &'static str, go: bool| {
        read_stream(move || Ok(text.as_bytes()), Instant::now(), &mut |_| go)
    };
    let sample = read(done, true).unwrap().unwrap();
    assert_eq!(sample.prompt_tokens, 15);
    assert_eq!(sample.predicted_per_second, Some(29.5));
    assert_eq!(sample.drafted, Some((20, 15)));
    assert_eq!(sample.build, "b1-x");
    assert_eq!((sample.answer.as_str(), sample.cut), ("y", false));
    assert_eq!(sample.thinking, "x");
    let cut: &'static str = done.replace("\"stop\"", "\"length\"").leak();
    assert!(read(cut, true).unwrap().unwrap().cut);
    assert!(sample.first_token_seconds.is_some());
    assert_eq!(read(done, false).unwrap(), None);
    assert!(read("data: {\"error\":{\"message\":\"kaputt\"}}\n", true).is_err());
    assert!(read("data: [DONE]\n", true).is_err());
    assert!(read("", true).is_err());
}

#[test]
fn stat_uses_the_sample_deviation() {
    assert_eq!(Stat::of(&[]), None);
    let single = Stat::of(&[4.0]).unwrap();
    assert_eq!((single.mean, single.deviation), (4.0, 0.0));
    let stat = Stat::of(&[2.0, 4.0, 6.0]).unwrap();
    assert_eq!((stat.mean, stat.deviation), (4.0, 2.0));
}

/// Liefert steigende Werte; der Warmlauf bekommt den ersten.
struct FakeBench {
    calls: Cell<u32>,
    prompts: RefCell<Vec<String>>,
    running: Cell<u64>,
    settings: RefCell<String>,
    answers: RefCell<VecDeque<String>>,
    seeds: RefCell<Vec<u32>>,
}

impl FakeBench {
    fn new() -> Self {
        Self {
            calls: Cell::new(0),
            prompts: RefCell::new(Vec::new()),
            running: Cell::new(0),
            settings: RefCell::new("ctx-size=8192".to_owned()),
            answers: RefCell::default(),
            seeds: RefCell::default(),
        }
    }
}

impl BenchBackend for FakeBench {
    fn running_model(&self) -> Result<Option<RunningModel>, BackendError> {
        Ok(Some(RunningModel {
            id: "a".to_owned(),
            settings: self.settings.borrow().clone(),
        }))
    }

    fn generate(
        &self,
        request: &GenerateRequest<'_>,
        progress: &mut OnProgress<'_>,
    ) -> Result<Option<Sample>, BackendError> {
        self.prompts.borrow_mut().push(request.prompt.to_owned());
        self.seeds.borrow_mut().push(request.seed);
        if request.prompt == "zu lang" {
            return Err(BackendError::Http {
                status: 400,
                message: Some("exceeds context".to_owned()),
            });
        }
        if !progress(1) {
            return Ok(None);
        }
        let call = self.calls.get();
        self.calls.set(call + 1);
        Ok(Some(Sample {
            prompt_tokens: 7,
            predicted_tokens: 10,
            // Warmlauf 1000, danach 10, 20, 30, ...
            predicted_per_second: Some(if call == 0 {
                1000.0
            } else {
                f64::from(call) * 10.0
            }),
            prompt_per_second: Some(100.0),
            first_token_seconds: Some(0.5),
            total_seconds: 2.0,
            drafted: Some((10, 8)),
            build: "b1".to_owned(),
            answer: self.answers.borrow_mut().pop_front().unwrap_or_default(),
            thinking: String::new(),
            cut: request.max_tokens == 1,
        }))
    }
}

impl TelemetryBackend for FakeBench {
    fn fetch_router_metrics(&self, _model: &str) -> Result<RouterMetrics, BackendError> {
        Ok(RouterMetrics {
            requests_processing: Some(self.running.get()),
            ..RouterMetrics::default()
        })
    }

    fn fetch_slots(&self, _model: &str) -> Result<Vec<SlotTelemetry>, BackendError> {
        Ok(Vec::new())
    }
}

fn prompt(name: &str, text: &str) -> BenchPrompt {
    BenchPrompt {
        name: name.to_owned(),
        source: String::new(),
        text: text.to_owned(),
        custom: false,
        solution: None,
    }
}

fn plan(prompts: Vec<BenchPrompt>) -> BenchPlan {
    BenchPlan {
        kind: BenchKind::Speed,
        model: RunningModel {
            id: "a".to_owned(),
            settings: "ctx-size=8192".to_owned(),
        },
        comment: "Test; mit \"MTP\"".to_owned(),
        prompts,
        runs: 3,
        max_tokens: 64,
    }
}

fn run(
    backend: &FakeBench,
    plan: &BenchPlan,
) -> (Result<bool, String>, Vec<Result<ResultRow, String>>) {
    let mut results = Vec::new();
    let cancel = AtomicBool::new(false);
    let outcome = run_benchmark(
        backend,
        plan,
        &mut || Some(3 << 20),
        &cancel,
        &mut |event| {
            if let BenchEvent::TestDone { result, .. } = event {
                results.push(result.map(|result| match result {
                    TestResult::Speed(row) => *row,
                    TestResult::Check(_) => panic!("Zeitmessung erwartet"),
                }));
            }
        },
    );
    (outcome, results)
}

#[test]
fn warm_up_is_not_counted_and_runs_are_averaged() {
    let backend = FakeBench::new();
    let (outcome, results) = run(
        &backend,
        &plan(vec![prompt("Eins", "1"), prompt("Zwei", "2")]),
    );
    assert_eq!(outcome, Ok(true));
    assert_eq!(
        *backend.prompts.borrow(),
        ["1", "1", "1", "1", "2", "2", "2"]
    );
    let first = results[0].as_ref().unwrap();
    let generation = first.generation.unwrap();
    assert_eq!((generation.mean, generation.deviation), (20.0, 10.0));
    assert_eq!(first.accepted_percent, Some(80.0));
    assert_eq!((first.runs, first.vram_mib), (3, Some(3)));
    assert_eq!(first.disturbed, Disturbed::No);
    assert_eq!(first.date.len(), 16, "{}", first.date);
    assert_eq!(results[1].as_ref().unwrap().generation.unwrap().mean, 50.0);
}

#[test]
fn rejected_prompts_fail_alone_and_foreign_load_is_marked() {
    let backend = FakeBench::new();
    backend.running.set(1);
    let (outcome, results) = run(
        &backend,
        &plan(vec![prompt("Lang", "zu lang"), prompt("Gut", "1")]),
    );
    assert_eq!(outcome, Ok(true));
    assert!(results[0].as_ref().unwrap_err().contains("exceeds context"));
    assert_eq!(results[1].as_ref().unwrap().disturbed, Disturbed::Yes);
}

#[test]
fn cancel_and_changed_settings_stop_the_run() {
    let backend = FakeBench::new();
    let plan = plan(vec![prompt("Eins", "1"), prompt("Zwei", "2")]);
    let cancel = AtomicBool::new(false);
    let mut done = 0;
    let outcome = run_benchmark(&backend, &plan, &mut || None, &cancel, &mut |event| {
        if matches!(event, BenchEvent::TestDone { .. }) {
            done += 1;
            cancel.store(true, Ordering::Relaxed);
        }
    });
    assert_eq!((outcome, done), (Ok(false), 1));

    *backend.settings.borrow_mut() = "ctx-size=1".to_owned();
    let (outcome, results) = run(&backend, &plan);
    assert!(outcome.unwrap_err().contains("anderen Einstellungen"));
    assert!(results.is_empty());
}

#[test]
fn results_survive_the_file_and_same_keys_are_replaced() {
    let directory = TempDir::new().unwrap();
    let dir = directory.path();
    assert_eq!(load_results::<ResultRow>(dir), Ok(Vec::new()));
    let backend = FakeBench::new();
    let (_, results) = run(
        &backend,
        &plan(vec![prompt("Eins", "1"), prompt("Zwei", "2")]),
    );
    let rows: Vec<ResultRow> = results.into_iter().map(Result::unwrap).collect();
    save_results(dir, &rows).unwrap();
    assert_eq!(load_results::<ResultRow>(dir).unwrap(), rows);
    let content = fs::read_to_string(dir.join(RESULT_FILE)).unwrap();
    assert!(content.starts_with("\u{feff}Modell;Einstellungen;Kommentar;Test;"));
    assert!(content.contains(";20,000;10,000;"), "{content}");

    // Gleicher Key und Test ersetzt, anderer Kommentar kommt dazu.
    let mut again = rows[0].clone();
    again.generation = Stat::of(&[99.0]);
    let mut other = rows[0].clone();
    other.comment = "anders".to_owned();
    let all = save_results(dir, &[again.clone(), other.clone()]).unwrap();
    assert_eq!(all, [rows[1].clone(), again, other]);
    assert_eq!(load_results::<ResultRow>(dir).unwrap(), all);
}

#[test]
fn unreadable_result_files_are_never_overwritten() {
    let directory = TempDir::new().unwrap();
    let path = directory.path().join(RESULT_FILE);
    let backend = FakeBench::new();
    let (_, results) = run(&backend, &plan(vec![prompt("Eins", "1")]));
    let row = results[0].clone().unwrap();
    save_results(directory.path(), std::slice::from_ref(&row)).unwrap();
    let good = fs::read_to_string(&path).unwrap();
    for bad in [
        "Eigene;Tabelle\r\n1;2\r\n".to_owned(),
        format!("{good}nur;drei;Felder\r\n"),
    ] {
        fs::write(&path, &bad).unwrap();
        assert!(save_results(directory.path(), std::slice::from_ref(&row)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), bad);
    }
}

#[test]
fn custom_prompts_come_from_txt_files() {
    let directory = TempDir::new().unwrap();
    let (prompts, problems) = load_custom_prompts(directory.path());
    assert!(prompts.is_empty() && problems.is_empty());
    let folder = directory.path().join(PROMPT_DIR);
    assert!(folder.is_dir(), "Ordner wird angelegt");
    fs::write(folder.join("b.txt"), "\u{feff}Zwei\n").unwrap();
    fs::write(folder.join("a.TXT"), "Eins").unwrap();
    fs::write(folder.join("notiz.md"), "nein").unwrap();
    fs::write(folder.join("leer.txt"), " \n").unwrap();
    fs::write(folder.join("binär.txt"), [0xff, 0xfe]).unwrap();
    let (prompts, problems) = load_custom_prompts(directory.path());
    let found: Vec<_> = prompts.iter().map(|p| (&*p.name, &*p.text)).collect();
    assert_eq!(found, [("a.TXT", "Eins"), ("b.txt", "Zwei")]);
    assert_eq!(problems.len(), 2, "{problems:?}");
}

#[test]
fn standard_prompts_are_complete() {
    let prompts = standard_prompts();
    assert_eq!(prompts.len(), 8);
    assert!(prompts.iter().all(|prompt| !prompt.text.is_empty()));
}

fn accepts(expected: &str, reply: &str) -> bool {
    Solution::Answers(vec![expected.to_owned()]).accepts(reply)
}

#[test]
fn final_answers_are_compared_without_formatting() {
    for reply in [
        "5 * 20 = 100 ...\nANSWER: 280",
        "**ANSWER:** $280.00",
        "ANSWER: 5*20 + 3*30 + 2*45 = 100 + 180 = 280",
        "**Answer: 280 dollars.**",
        "ANSWER:\n\\boxed{280}\n",
        "ANSWER: 1\nNein.\nANSWER: 280",
    ] {
        assert!(accepts("280", reply), "{reply}");
    }
    for reply in [
        "280",
        "ANSWER: 2800",
        "ANSWER: -280",
        "ANSWER: 280 or 290",
        "ANSWER: 280 + 5 = 285",
        "ANSWER: 280 =",
        "ANSWER: 280\nANSWER: 5",
        "ANSWER:",
        "",
    ] {
        assert!(!accepts("280", reply), "{reply}");
    }
    assert!(accepts("Alice", "ANSWER: *alice*."));
    assert!(!accepts("Alice", "ANSWER: Alice or Bert"));
    assert!(accepts("1234.5", "ANSWER: 1,234.5"));
    assert!(accepts("1234,5", "ANSWER: 1.234,5"));
    assert!(accepts("3,5", "ANSWER: 3.5 Liter"));
    assert!(accepts("-4", "ANSWER: x = −4"));
    assert!(!accepts("17:10", "ANSWER: 17:11"));
    assert!(accepts("Köln", "Größe: ẞ\nANSWER: köln"));
    for reply in ["ANSWER: `7,9`", "ANSWER: 7 , 9."] {
        assert!(accepts("7, 9", reply), "{reply}");
    }
    for reply in [
        "ANSWER: 7.9",
        "ANSWER: 79",
        "ANSWER: 7, 9, 1",
        "ANSWER: 9, 7",
    ] {
        assert!(!accepts("7, 9", reply), "{reply}");
    }
}

#[test]
fn entities_need_every_name_in_the_right_group() {
    let good = Solution::Entities.example();
    let accepts = |reply: &str| Solution::Entities.accepts(reply);
    assert!(accepts(&format!("Hier:\n```json\n{good}\n```\nFertig.")));
    assert!(accepts(&format!("{{\"named_entities\": {good}}}")));
    assert!(accepts(
        &good
            .replace("people", "Persons")
            .replace(", \"Europe\"", "")
    ));
    for bad in [
        good.replace("\"Volkswagen\"", "\"Berlin\""),
        good.replace("\"Dieter Zetsche\", ", ""),
        good.replace("Volkswagen", "Tesla"),
        good.replace(']', ""),
        "} {".to_owned(),
        String::new(),
    ] {
        assert!(!accepts(&bad), "{bad}");
    }
}

#[test]
fn every_check_task_accepts_its_own_solution_only() {
    let tasks = check_prompts();
    assert_eq!(tasks.len(), 29);
    for task in &tasks {
        let solution = task.solution.as_ref().unwrap();
        assert!(solution.accepts(&solution.example()), "{}", task.name);
        assert!(!solution.accepts("ANSWER: ?"), "{}", task.name);
    }
}

fn check(backend: &FakeBench, plan: &BenchPlan) -> (Result<bool, String>, Vec<BenchEvent>) {
    let mut events = Vec::new();
    let cancel = AtomicBool::new(false);
    let outcome = run_check(backend, plan, &cancel, &mut |event| events.push(event));
    (outcome, events)
}

#[test]
fn check_counts_answers_and_varies_the_seed() {
    let backend = FakeBench::new();
    let task = |name: &str, text: &str| BenchPrompt {
        solution: Some(Solution::Answers(vec!["5".to_owned()])),
        ..prompt(name, text)
    };
    let mut plan = BenchPlan {
        kind: BenchKind::Check,
        runs: 2,
        ..plan(vec![task("Eins", "2+3?"), task("Zwei", "1+4?")])
    };
    let replies = ["ANSWER: 5", "ANSWER: 5", "ANSWER: 6", "ANSWER: 5"];
    *backend.answers.borrow_mut() = replies.map(str::to_owned).into();
    let (outcome, events) = check(&backend, &plan);
    assert_eq!(outcome, Ok(true));
    assert_eq!(*backend.seeds.borrow(), [42, 43, 42, 43]);
    assert!(backend.prompts.borrow()[0].starts_with("2+3?\n\nThink step by step"));
    let Some(BenchEvent::Checked(row)) = events.last() else {
        panic!("Gesamtergebnis fehlt");
    };
    assert_eq!(
        row.tally.summary(),
        "3 von 4 richtig, 1 falsch, 0 abgeschnitten"
    );
    assert_eq!((row.tasks, row.wrong_tasks.as_str()), (2, "Zwei"));
    // Alle vier Antworten zählen: 1000, 10, 20 und 30.
    assert_eq!(row.generation.unwrap().mean, 265.0);
    assert_eq!(row.prompt.unwrap().mean, 100.0);
    assert_eq!(row.disturbed, Disturbed::No);

    // Speichern, lesen, gleichen Key ersetzen.
    let directory = TempDir::new().unwrap();
    let rows = [(**row).clone()];
    save_results(directory.path(), &rows).unwrap();
    assert_eq!(save_results(directory.path(), &rows).unwrap(), rows);
    let stored = load_results::<CheckRow>(directory.path()).unwrap();
    assert_eq!(stored[0].fields(), rows[0].fields());

    // Abgeschnitten ist nicht falsch, auch wenn die Lösung schon dasteht.
    plan.max_tokens = 1;
    let (_, events) = check(&backend, &plan);
    let Some(BenchEvent::Checked(row)) = events.last() else {
        panic!("Gesamtergebnis fehlt");
    };
    assert_eq!((row.tally.cut, row.tally.wrong), (4, 0));
    assert_eq!(row.cut_tasks, "Eins, Zwei");
}

#[test]
fn check_notices_other_requests() {
    let backend = FakeBench::new();
    backend.running.set(1);
    let task = BenchPrompt {
        solution: Some(Solution::Answers(vec!["5".to_owned()])),
        ..prompt("Eins", "2+3?")
    };
    let (_, events) = check(&backend, &plan(vec![task]));
    let Some(BenchEvent::Checked(row)) = events.last() else {
        panic!("Gesamtergebnis fehlt");
    };
    assert_eq!(row.disturbed, Disturbed::Yes);
}

#[test]
fn check_files_without_token_rates_stay_readable() {
    let directory = TempDir::new().unwrap();
    let path = directory.path().join(CHECK_FILE);
    let header = CheckRow::HEADER[..13].join(";");
    let line = "a;ctx-size=8192;alt;2026-12-25 18:00;b1;2;1;2048;1;1;0;Zwei;";
    fs::write(&path, format!("\u{feff}{header}\r\n{line}\r\n")).unwrap();
    let old = load_results::<CheckRow>(directory.path()).unwrap();
    assert_eq!((old.len(), old[0].tally.correct), (1, 1));
    assert_eq!((old[0].generation, old[0].prompt), (None, None));
    assert_eq!(old[0].disturbed, Disturbed::Unknown);

    // Beim Speichern bleiben alte Zeilen erhalten und die Spalten kommen dazu.
    let new = CheckRow {
        comment: "neu".to_owned(),
        generation: Stat::of(&[28.5]),
        ..old[0].clone()
    };
    save_results(directory.path(), std::slice::from_ref(&new)).unwrap();
    let all = load_results::<CheckRow>(directory.path()).unwrap();
    assert_eq!(all, [old[0].clone(), new]);
    let (left, deleted) = delete_results(directory.path(), &old).unwrap();
    assert_eq!((left.len(), deleted), (1, 1));

    // Eine kurze Zeile unter der neuen Kopfzeile bleibt ein Fehler.
    let content = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{content}{line}\r\n")).unwrap();
    assert!(load_results::<CheckRow>(directory.path()).is_err());
}

#[test]
fn answer_files_give_custom_prompts_a_solution() {
    let directory = TempDir::new().unwrap();
    let folder = directory.path().join(PROMPT_DIR);
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("a.txt"), "Frage").unwrap();
    fs::write(folder.join("a.antwort.txt"), "zwei\n\n 2 \n").unwrap();
    fs::write(folder.join("b.txt"), "Frage").unwrap();
    fs::write(folder.join("c.antwort.txt"), "5").unwrap();
    let (prompts, problems) = load_custom_prompts(directory.path());
    let solutions: Vec<_> = prompts.iter().map(|p| p.solution.clone()).collect();
    let both = Solution::Answers(vec!["zwei".to_owned(), "2".to_owned()]);
    assert_eq!(solutions, [Some(both), None]);
    assert_eq!(problems, ["c.antwort.txt: c.txt fehlt"]);
}

#[test]
fn thinking_is_kept_apart_and_never_judged() {
    let solution = Solution::Answers(vec!["280".to_owned()]);
    let judge = |thinking: &str, answer: &str| {
        let sample = Sample {
            thinking: thinking.to_owned(),
            answer: answer.to_owned(),
            ..Sample::default()
        };
        Reply::judge(&solution, "Frage", &sample, 64)
    };
    let inline = judge("", "<think>ANSWER: 5</think>\nANSWER: <280>");
    assert_eq!(inline.verdict, Verdict::Correct);
    assert_eq!(inline.given.as_deref(), Some("280"));
    assert_eq!(
        (&*inline.thinking, &*inline.text),
        ("ANSWER: 5", "ANSWER: <280>")
    );
    let only_thought = judge("ANSWER: 280", "keine Ahnung");
    assert_eq!(
        (only_thought.verdict, only_thought.given),
        (Verdict::Wrong, None)
    );
}

#[test]
fn cut_replies_are_explained() {
    let judge = |thinking: &str, answer: &str, tokens: u64| {
        let solution = Solution::Answers(vec!["229, 88, 25416".to_owned()]);
        let sample = Sample {
            thinking: thinking.to_owned(),
            answer: answer.to_owned(),
            predicted_tokens: tokens,
            cut: true,
            ..Sample::default()
        };
        let reply = Reply::judge(&solution, "Was gibt das aus?", &sample, 8192);
        assert_eq!(reply.verdict, Verdict::Cut);
        (reply.cut_cause.unwrap(), reply.solution_seen)
    };
    // Die beiden Schleifen hat ein Modell so ausgegeben; das Ende bricht ab.
    let start = "First, let me look at the rules in detail. ";
    let sentence = "For b=-2 in C11, result 0. ".repeat(20);
    let pair = "What about A1,B1,A2? yes. What about A1,A2,B1? yes. ".repeat(8);
    for text in [&sentence, &pair, &"\n".repeat(400)] {
        let text = format!("{start}{text}What about");
        let text = text.trim_end_matches("What about");
        assert_eq!(judge(text, "", 8192), (CutCause::Loop, false));
        assert_eq!(judge("Kurz.", text, 8192).0, CutCause::Loop);
    }
    assert_eq!(judge(&pair[..pair.len() - 17], "", 8192).0, CutCause::Loop);

    // Ähnliche Zeilen mit anderen Werten und kurze Folgen sind keine Schleife.
    let trace: String = (0..200)
        .map(|n| format!("step {n}: x = {}\n", n * 7 % 47))
        .collect();
    let row = "| 0 | 0 | 0 | 0 |\n".repeat(5);
    for text in [&trace, &row, &format!("{sentence}So the answer is 5.")] {
        assert_eq!(judge(text, "", 8192), (CutCause::Length, false), "{text}");
    }
    assert_eq!(judge(&trace, "", 8100).0, CutCause::ServerLimit);
    assert_eq!(judge(&trace, "", 0).0, CutCause::Length);
    assert_eq!(judge("", "", 8192), (CutCause::Length, false));

    // Die Lösung stand schon da, wenn auch anders geschrieben.
    assert!(judge("It prints 229,88, 25416. Let me check", "", 8192).1);
    assert!(!judge("It prints 1229, 88, 25416. Hmm", "", 8192).1);
    assert!(!judge("It prints 229, 88, 254161. Hmm", "", 8192).1);
}

#[test]
fn a_solution_named_in_the_question_is_no_hint() {
    let sample = Sample {
        thinking: "Is it Alice or Bert?".to_owned(),
        cut: true,
        ..Sample::default()
    };
    let seen = |answer: &str, question: &str| {
        let solution = Solution::Answers(vec![answer.to_owned()]);
        Reply::judge(&solution, question, &sample, 64).solution_seen
    };
    assert!(!seen("Alice", "Alice and Bert ran. Who won?"));
    assert!(seen("Alice", "Who won?"));
    assert!(!seen("Bert", "Who won?"), "zu kurz");
}
