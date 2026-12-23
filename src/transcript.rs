use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write;

const CUE_SECS: f64 = 6.0;
const CUE_CHARS: usize = 84;
const CUE_PAUSE_SECS: f64 = 1.5;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub speaker: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpokenWord {
    pub speaker: usize,
    #[serde(flatten)]
    pub word: Word,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Format {
    Txt,
    Md,
    Srt,
    Json,
}

#[derive(Debug, Clone, Serialize)]
pub struct Speaker {
    pub number: usize,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub score: Option<f32>,
}

#[derive(Debug, Serialize)]
pub struct Transcript {
    pub id: i64,
    pub source: String,
    pub duration: f64,
    pub speakers: Vec<Speaker>,
    #[serde(skip)]
    pub words: Vec<SpokenWord>,
}

#[derive(Debug, Serialize)]
struct Turn<'a> {
    start: f64,
    end: f64,
    speaker: &'a str,
    text: String,
    words: Vec<&'a Word>,
}

fn speaker_of(word: &Word, segments: &[Segment]) -> Option<usize> {
    let mut overlap: BTreeMap<usize, f64> = BTreeMap::new();
    for s in segments {
        let shared = word.end.min(s.end) - word.start.max(s.start);
        if shared > 0.0 {
            *overlap.entry(s.speaker).or_default() += shared;
        }
    }
    if let Some((&speaker, _)) = overlap.iter().max_by(|a, b| a.1.total_cmp(b.1)) {
        return Some(speaker);
    }
    let gap = |s: &Segment| (s.start - word.end).max(word.start - s.end);
    segments
        .iter()
        .min_by(|a, b| gap(a).total_cmp(&gap(b)))
        .map(|s| s.speaker)
}

pub fn attribute(words: Vec<Word>, segments: &[Segment]) -> (Vec<SpokenWord>, Vec<usize>) {
    let mut order = vec![];
    let words = words
        .into_iter()
        .map(|word| {
            let id = speaker_of(&word, segments).unwrap_or(0);
            let index = order.iter().position(|&o| o == id).unwrap_or_else(|| {
                order.push(id);
                order.len() - 1
            });
            SpokenWord {
                speaker: index + 1,
                word,
            }
        })
        .collect();
    (words, order)
}

impl Transcript {
    fn turns(&self) -> Vec<Turn<'_>> {
        let labels: BTreeMap<usize, &str> = self
            .speakers
            .iter()
            .map(|s| (s.number, s.label.as_str()))
            .collect();
        let mut turns: Vec<Turn> = vec![];
        for SpokenWord { speaker, word } in &self.words {
            let label = labels.get(speaker).copied().unwrap_or("Unknown");
            match turns.last_mut() {
                Some(turn) if turn.speaker == label => {
                    turn.end = turn.end.max(word.end);
                    turn.text.push(' ');
                    turn.text.push_str(&word.text);
                    turn.words.push(word);
                }
                _ => turns.push(Turn {
                    start: word.start,
                    end: word.end,
                    speaker: label,
                    text: word.text.clone(),
                    words: vec![word],
                }),
            }
        }
        turns
    }

    pub fn render(&self, format: Format) -> serde_json::Result<String> {
        let mut out = String::new();
        let turns = self.turns();
        match format {
            Format::Txt => {
                for t in &turns {
                    let _ = writeln!(out, "[{}] {}: {}", clock(t.start), t.speaker, t.text);
                }
            }
            Format::Md => {
                for t in &turns {
                    let _ = writeln!(
                        out,
                        "**{}** [{}]  \n{}\n",
                        t.speaker,
                        clock(t.start),
                        t.text
                    );
                }
            }
            Format::Srt => {
                for (i, c) in turns.iter().flat_map(cues).enumerate() {
                    let _ = writeln!(
                        out,
                        "{}\n{} --> {}\n{}: {}\n",
                        i + 1,
                        srt_time(c.start),
                        srt_time(c.end),
                        c.speaker,
                        c.text
                    );
                }
            }
            Format::Json => {
                #[derive(Serialize)]
                struct Document<'a> {
                    #[serde(flatten)]
                    transcript: &'a Transcript,
                    turns: Vec<Turn<'a>>,
                }
                out = serde_json::to_string_pretty(&Document {
                    transcript: self,
                    turns,
                })?;
                out.push('\n');
            }
        }
        Ok(out)
    }
}

fn cues<'a>(turn: &Turn<'a>) -> Vec<Turn<'a>> {
    let mut cues: Vec<Turn> = vec![];
    for &word in &turn.words {
        match cues.last_mut() {
            Some(cue)
                if word.end - cue.start <= CUE_SECS
                    && word.start - cue.end <= CUE_PAUSE_SECS
                    && cue.text.chars().count() + word.text.chars().count() < CUE_CHARS =>
            {
                cue.end = cue.end.max(word.end);
                cue.text.push(' ');
                cue.text.push_str(&word.text);
            }
            _ => cues.push(Turn {
                start: word.start,
                end: word.end,
                speaker: turn.speaker,
                text: word.text.clone(),
                words: vec![],
            }),
        }
    }
    cues
}

pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn srt_time(seconds: f64) -> String {
    let ms = (seconds.max(0.0) * 1000.0).round() as u64;
    format!("{},{:03}", clock((ms / 1000) as f64), ms % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, start: f64, end: f64) -> Word {
        Word {
            start,
            end,
            text: text.into(),
        }
    }

    fn segment(speaker: usize, start: f64, end: f64) -> Segment {
        Segment {
            start,
            end,
            speaker,
        }
    }

    fn transcript(labels: &[&str], words: &[(usize, &str, f64, f64)]) -> Transcript {
        Transcript {
            id: 7,
            source: "call.mp4".into(),
            duration: 10.0,
            speakers: labels
                .iter()
                .enumerate()
                .map(|(i, label)| Speaker {
                    number: i + 1,
                    label: label.to_string(),
                    score: None,
                })
                .collect(),
            words: words
                .iter()
                .map(|&(speaker, text, start, end)| SpokenWord {
                    speaker,
                    word: word(text, start, end),
                })
                .collect(),
        }
    }

    #[test]
    fn word_goes_to_the_speaker_with_most_overlap_in_total() {
        let segments = [
            segment(0, 0.0, 1.4),
            segment(1, 1.4, 1.6),
            segment(1, 1.7, 3.0),
        ];
        assert_eq!(speaker_of(&word("a", 1.0, 2.0), &segments), Some(1));
        assert_eq!(speaker_of(&word("a", 1.0, 1.5), &segments), Some(0));
    }

    #[test]
    fn word_outside_all_segments_goes_to_the_nearest() {
        let segments = [segment(0, 0.0, 1.0), segment(1, 5.0, 6.0)];
        assert_eq!(speaker_of(&word("a", 1.5, 2.0), &segments), Some(0));
        assert_eq!(speaker_of(&word("a", 4.0, 4.5), &segments), Some(1));
        assert_eq!(speaker_of(&word("a", 5.5, 5.5), &segments), Some(1));
        assert_eq!(speaker_of(&word("a", 0.0, 1.0), &[]), None);
    }

    #[test]
    fn speakers_are_numbered_in_the_order_they_talk() {
        let segments = [segment(4, 0.0, 1.0), segment(2, 1.0, 2.0)];
        let words = vec![
            word("a", 0.1, 0.4),
            word("b", 1.2, 1.5),
            word("c", 0.5, 0.9),
        ];
        let (words, order) = attribute(words, &segments);
        assert_eq!(order, [4, 2]);
        let numbers: Vec<_> = words.iter().map(|w| w.speaker).collect();
        assert_eq!(numbers, [1, 2, 1]);
    }

    #[test]
    fn consecutive_words_form_turns_and_same_name_merges_speakers() {
        let words = [
            (1, "Shall", 4.2, 4.4),
            (1, "we?", 4.5, 4.8),
            (2, "Yes.", 5.0, 5.2),
            (3, "Go.", 5.5, 5.8),
        ];
        let apart = transcript(&["Anna", "Speaker 2", "Speaker 3"], &words);
        assert_eq!(
            apart.render(Format::Txt).unwrap(),
            "[00:00:04] Anna: Shall we?\n[00:00:05] Speaker 2: Yes.\n[00:00:05] Speaker 3: Go.\n"
        );
        let merged = transcript(&["Anna", "Mark", "Mark"], &words);
        assert_eq!(
            merged.render(Format::Txt).unwrap(),
            "[00:00:04] Anna: Shall we?\n[00:00:05] Mark: Yes. Go.\n"
        );
    }

    #[test]
    fn srt_has_numbered_cues_with_millisecond_times() {
        let t = transcript(
            &["Anna", "Mark"],
            &[
                (1, "Hi.", 3599.9996, 3600.25),
                (2, "Hello.", 3661.5, 3662.0),
            ],
        );
        assert_eq!(
            t.render(Format::Srt).unwrap(),
            "1\n01:00:00,000 --> 01:00:00,250\nAnna: Hi.\n\n\
             2\n01:01:01,500 --> 01:01:02,000\nMark: Hello.\n\n"
        );
    }

    #[test]
    fn srt_splits_long_turns_into_short_cues_without_losing_words() {
        let words: Vec<_> = (0..60)
            .map(|i| (1, "word", i as f64 * 0.5, i as f64 * 0.5 + 0.4))
            .collect();
        let t = transcript(&["Anna"], &words);
        let turns = t.turns();
        let cues = cues(&turns[0]);
        assert!(cues.len() > 1);
        assert!(cues.iter().all(|c| c.end - c.start <= CUE_SECS));
        let texts: Vec<_> = cues.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts.join(" "), turns[0].text);
    }

    #[test]
    fn json_lists_speakers_and_turns() {
        let t = transcript(&["Anna"], &[(1, "Hi.", 0.0, 0.5)]);
        let json: serde_json::Value =
            serde_json::from_str(&t.render(Format::Json).unwrap()).unwrap();
        assert_eq!(json["id"], 7);
        assert_eq!(json["speakers"][0]["label"], "Anna");
        assert_eq!(json["turns"][0]["words"][0]["text"], "Hi.");
    }
}
