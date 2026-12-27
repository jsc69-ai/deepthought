//! Warum eine Antwort abgeschnitten wurde.

use super::{Sample, Solution};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutCause {
    /// Am Ende steht immer wieder derselbe Text; mehr Länge hilft nicht.
    Loop,
    /// Der Server hörte vor der eingestellten Länge auf: Kontext voll oder
    /// `n-predict` kleiner.
    ServerLimit,
    /// Die eingestellte Länge war erreicht.
    Length,
}

/// Untersuchtes Ende der Antwort und längster Block, der sich wiederholen darf.
const TAIL_CHARS: usize = 6000;
const MAX_BLOCK: usize = 1500;
/// So oft muss ein Block dastehen, und so lang müssen alle zusammen sein.
/// Kürzere Folgen kommen auch in Tabellen und Rechnungen vor.
const MIN_REPEATS: usize = 4;
const MIN_REPEATED_CHARS: usize = 300;

impl CutCause {
    pub(super) fn of(sample: &Sample, max_tokens: u32) -> Self {
        // Die Antwort folgt auf die Überlegungen; das Ende steht im letzten Teil.
        let last = if sample.answer.is_empty() {
            &sample.thinking
        } else {
            &sample.answer
        };
        // Ohne Messwerte vom Server ist die Tokenzahl 0.
        let stopped_early = (1..u64::from(max_tokens)).contains(&sample.predicted_tokens);
        if ends_in_loop(last) {
            Self::Loop
        } else if stopped_early {
            Self::ServerLimit
        } else {
            Self::Length
        }
    }
}

/// Ob der Text mit mehreren gleichen Blöcken endet; der letzte darf mittendrin
/// abbrechen.
fn ends_in_loop(text: &str) -> bool {
    let mut tail: Vec<char> = text.chars().rev().take(TAIL_CHARS).collect();
    tail.reverse();
    (1..=MAX_BLOCK.min(tail.len() / MIN_REPEATS)).any(|block| {
        let same = tail[block..]
            .iter()
            .rev()
            .zip(tail[..tail.len() - block].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        same + block >= (block * MIN_REPEATS).max(MIN_REPEATED_CHARS)
    })
}

/// Ob die Lösung im Text schon vorkommt. Nur ein Hinweis; kurze Lösungen und
/// solche, die schon in der Frage stehen, sagen nichts aus.
pub(super) fn mentions_solution(solution: &Solution, question: &str, sample: &Sample) -> bool {
    const MIN_CHARS: usize = 5;
    let Solution::Answers(answers) = solution else {
        return false;
    };
    let plain = |text: &str| {
        let visible = text.chars().filter(|character| !character.is_whitespace());
        visible.collect::<String>().to_lowercase()
    };
    let question = plain(question);
    let texts = [plain(&sample.thinking), plain(&sample.answer)];
    answers.iter().map(|answer| plain(answer)).any(|answer| {
        answer.chars().count() >= MIN_CHARS
            && !question.contains(&answer)
            && texts.iter().any(|text| contains_whole(text, &answer))
    })
}

/// Findet `1082` nicht in `10825`.
fn contains_whole(text: &str, part: &str) -> bool {
    let digit = |character: Option<char>| character.is_some_and(|c| c.is_ascii_digit());
    text.match_indices(part).any(|(start, _)| {
        let (before, after) = (&text[..start], &text[start + part.len()..]);
        !(digit(part.chars().next()) && digit(before.chars().next_back())
            || digit(part.chars().next_back()) && digit(after.chars().next()))
    })
}
