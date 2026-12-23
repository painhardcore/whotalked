#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Match {
    pub person: i64,
    pub score: f32,
    pub certain: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Thresholds {
    pub certain: f32,
    pub maybe: f32,
}

pub struct Example {
    pub person: i64,
    pub print: Vec<f32>,
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

pub fn unit(v: &[f32]) -> Vec<f32> {
    let norm = cosine(v, v).sqrt();
    v.iter().map(|x| x / norm).collect()
}

pub fn recognize(
    speakers: &[Option<Vec<f32>>],
    known: &[Example],
    thresholds: Thresholds,
) -> Vec<Option<Match>> {
    let mut scores = vec![];
    for (speaker, print) in speakers.iter().enumerate() {
        let Some(print) = print else { continue };
        for example in known {
            let score = cosine(print, &example.print);
            if score >= thresholds.maybe {
                scores.push((score, speaker, example.person));
            }
        }
    }
    scores.sort_by(|a, b| b.0.total_cmp(&a.0));

    let mut matches: Vec<Option<Match>> = vec![None; speakers.len()];
    for (score, speaker, person) in scores {
        let taken = matches.iter().flatten().any(|m| m.person == person);
        if matches[speaker].is_none() && !taken {
            matches[speaker] = Some(Match {
                person,
                score,
                certain: score >= thresholds.certain,
            });
        }
    }
    matches
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANNA: i64 = 1;
    const MARK: i64 = 2;
    const THRESHOLDS: Thresholds = Thresholds {
        certain: 0.7,
        maybe: 0.55,
    };

    fn at(cosine_to_x: f32) -> Vec<f32> {
        vec![cosine_to_x, (1.0 - cosine_to_x * cosine_to_x).sqrt(), 0.0]
    }

    fn example(person: i64, print: Vec<f32>) -> Example {
        Example { person, print }
    }

    fn people(matches: &[Option<Match>]) -> Vec<Option<(i64, bool)>> {
        matches
            .iter()
            .map(|m| m.map(|m| (m.person, m.certain)))
            .collect()
    }

    #[test]
    fn score_decides_between_name_question_and_unknown() {
        let known = [example(ANNA, at(1.0))];
        for (score, expected) in [
            (0.9, Some((ANNA, true))),
            (0.6, Some((ANNA, false))),
            (0.3, None),
        ] {
            let found = recognize(&[Some(at(score))], &known, THRESHOLDS);
            assert_eq!(people(&found), [expected], "score {score}");
        }
    }

    #[test]
    fn one_person_is_given_to_the_best_speaker_only() {
        let known = [example(ANNA, at(1.0))];
        let found = recognize(&[Some(at(0.8)), Some(at(0.95)), None], &known, THRESHOLDS);
        assert_eq!(people(&found), [None, Some((ANNA, true)), None]);
    }

    #[test]
    fn the_closest_of_several_examples_counts() {
        let known = [
            example(ANNA, at(0.0)),
            example(MARK, vec![0.0, 0.0, 1.0]),
            example(ANNA, at(1.0)),
        ];
        let found = recognize(&[Some(at(0.9))], &known, THRESHOLDS);
        assert_eq!(people(&found), [Some((ANNA, true))]);
    }
}
