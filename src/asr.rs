use crate::audio::RATE;
use crate::transcript::Word;
use anyhow::{Result, anyhow};
use parakeet_rs::{ExecutionConfig, ParakeetTDT, TimestampMode, Transcriber};
use std::path::Path;

const MAX_CHUNK: usize = 28 * RATE;
const CONTEXT: usize = RATE;
const SAME_WORD_SECS: f64 = 0.3;
const THREADS: usize = 4;

pub fn transcribe(model: &Path, audio: &[f32], mut progress: impl FnMut(f64)) -> Result<Vec<Word>> {
    let failed = |e| anyhow!("speech recognition failed: {e}");
    let config = ExecutionConfig::new()
        .with_environment(parakeet_rs::ort::init().build()?)
        .with_intra_threads(THREADS);
    let mut parakeet = ParakeetTDT::from_pretrained(model, Some(config)).map_err(failed)?;

    let cuts = cuts(audio);
    let mut words = vec![];
    for pair in cuts.windows(2) {
        let from = pair[0].saturating_sub(CONTEXT);
        let to = (pair[1] + CONTEXT).min(audio.len());
        let offset = from as f64 / RATE as f64;
        let result = parakeet
            .transcribe_samples(
                audio[from..to].to_vec(),
                RATE as u32,
                1,
                Some(TimestampMode::Words),
            )
            .map_err(failed)?;
        let mut chunk = vec![];
        for token in result.tokens {
            push_token(
                &mut chunk,
                Word {
                    start: offset + f64::from(token.start),
                    end: offset + f64::from(token.end),
                    text: token.text,
                },
            );
        }
        join(&mut words, chunk, pair[0] as f64 / RATE as f64);
        progress(pair[1] as f64 / audio.len() as f64);
    }
    Ok(words)
}

fn push_token(words: &mut Vec<Word>, token: Word) {
    let text = token.text.trim();
    if text.is_empty() {
        return;
    }
    let punctuation = text.chars().all(|c| ".,!?;:)%…".contains(c));
    match words.last_mut() {
        Some(previous) if punctuation => previous.text.push_str(text),
        _ => words.push(Word {
            text: text.to_string(),
            ..token
        }),
    }
}

fn cuts(audio: &[f32]) -> Vec<usize> {
    let window = RATE / 5;
    let energy = |i: usize| audio[i..i + window].iter().map(|x| x * x).sum::<f32>();
    let mut cuts = vec![0];
    let mut at = 0;
    while audio.len() - at > MAX_CHUNK {
        let mut quietest = (f32::INFINITY, at + MAX_CHUNK - window);
        for i in (at + MAX_CHUNK * 2 / 3..=at + MAX_CHUNK - window).step_by(window / 4) {
            let e = energy(i);
            if e < quietest.0 {
                quietest = (e, i);
            }
        }
        at = quietest.1 + window / 2;
        cuts.push(at);
    }
    cuts.push(audio.len());
    cuts
}

fn join(left: &mut Vec<Word>, right: Vec<Word>, cut: f64) {
    let key = |w: &Word| -> String {
        w.text
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let near = CONTEXT as f64 / RATE as f64 + SAME_WORD_SECS;
    let tail = left.partition_point(|w| w.start < cut - near);
    let mut shared: Option<(f64, usize, usize)> = None;
    for (i, a) in left.iter().enumerate().skip(tail) {
        for (j, b) in right.iter().enumerate() {
            if b.start > cut + near {
                break;
            }
            let distance = (a.start - cut).abs();
            if (a.start - b.start).abs() <= SAME_WORD_SECS
                && key(a) == key(b)
                && shared.is_none_or(|(best, ..)| distance < best)
            {
                shared = Some((distance, i, j));
            }
        }
    }
    if let Some((_, i, j)) = shared {
        left.truncate(i);
        left.extend(right.into_iter().skip(j));
    } else {
        let middle = |w: &Word| (w.start + w.end) / 2.0;
        left.retain(|w| middle(w) < cut);
        left.extend(right.into_iter().filter(|w| middle(w) >= cut));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[(&str, f64)]) -> Vec<Word> {
        list.iter()
            .map(|&(text, start)| Word {
                start,
                end: start + 0.2,
                text: text.into(),
            })
            .collect()
    }

    fn joined(left: &[(&str, f64)], right: &[(&str, f64)], cut: f64) -> String {
        let mut left = words(left);
        join(&mut left, words(right), cut);
        let texts: Vec<_> = left.into_iter().map(|w| w.text).collect();
        texts.join(" ")
    }

    #[test]
    fn join_keeps_a_word_once_when_its_time_differs_between_chunks() {
        let left = [("we", 9.2), ("should", 9.5), ("start", 9.86), ("now", 10.2)];
        let right = [
            ("Should", 9.5),
            ("start,", 9.94),
            ("now", 10.24),
            ("ok", 10.8),
        ];
        assert_eq!(joined(&left, &right, 10.0), "we should start, now ok");
    }

    #[test]
    fn join_does_not_lose_a_word_that_each_chunk_places_across_the_cut() {
        let left = [("one", 9.4), ("two", 9.94)];
        let right = [("two", 9.86), ("three", 10.3)];
        assert_eq!(joined(&left, &right, 10.0), "one two three");
    }

    #[test]
    fn join_keeps_a_word_that_was_really_said_twice() {
        let left = [("no", 9.0), ("no", 9.6), ("no", 10.3)];
        let right = [("no", 9.6), ("no", 10.3), ("never", 10.9)];
        assert_eq!(joined(&left, &right, 10.0), "no no no never");
    }

    #[test]
    fn join_splits_at_the_cut_when_the_chunks_share_no_word() {
        let left = [("one", 9.0), ("noise", 10.5)];
        let right = [("hiss", 9.3), ("two", 10.4)];
        assert_eq!(joined(&left, &right, 10.0), "one two");
    }

    #[test]
    fn cuts_land_in_the_silence_and_cover_all_audio() {
        let mut audio = vec![0.5; 40 * RATE];
        audio[22 * RATE..23 * RATE].fill(0.0);
        let cuts = cuts(&audio);
        assert_eq!((cuts[0], cuts.len(), cuts[2]), (0, 3, audio.len()));
        assert!((22 * RATE..23 * RATE).contains(&cuts[1]));
    }

    #[test]
    fn punctuation_attaches_to_the_previous_word() {
        let mut out = vec![];
        for word in words(&[("Hello", 0.0), (",", 0.2), ("you", 0.4), ("?", 0.6)]) {
            push_token(&mut out, word);
        }
        assert_eq!(out.len(), 2);
        assert_eq!((&*out[0].text, &*out[1].text), ("Hello,", "you?"));
    }
}
