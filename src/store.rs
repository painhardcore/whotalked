use crate::transcript::{Speaker, SpokenWord, Transcript};
use crate::voices::{Example, Match, cosine};
use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use std::fs::{self, OpenOptions, Permissions};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS people (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE
);
CREATE TABLE IF NOT EXISTS transcripts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    source TEXT NOT NULL,
    created TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    duration REAL NOT NULL,
    words TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS speakers (
    transcript_id INTEGER NOT NULL REFERENCES transcripts(id),
    number INTEGER NOT NULL,
    voiceprint BLOB,
    person_id INTEGER REFERENCES people(id),
    link TEXT CHECK (link IN ('named', 'match', 'maybe')),
    score REAL,
    PRIMARY KEY (transcript_id, number),
    CHECK ((person_id IS NULL) = (link IS NULL))
);";

pub struct Store(Connection);

pub struct Person {
    pub name: String,
    pub examples: i64,
    pub transcripts: i64,
}

pub struct NewTranscript<'a> {
    pub source: &'a str,
    pub duration: f64,
    pub words: &'a [SpokenWord],
    pub voiceprints: &'a [Option<Vec<f32>>],
    pub matches: &'a [Option<Match>],
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        let path = dir.join("whotalked.db");
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&path)
            .with_context(|| format!("cannot open {}", path.display()))?;
        file.set_permissions(Permissions::from_mode(0o600))?;
        drop(file);
        let db = Connection::open(&path)?;
        db.execute_batch("PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON;")?;
        db.execute_batch(SCHEMA)?;
        Ok(Self(db))
    }

    pub fn examples(&self) -> Result<Vec<Example>> {
        let mut query = self.0.prepare(
            "SELECT person_id, voiceprint FROM speakers
             WHERE link = 'named' AND voiceprint IS NOT NULL",
        )?;
        let rows = query.query_map([], |r| {
            Ok(Example {
                person: r.get(0)?,
                print: from_blob(&r.get::<_, Vec<u8>>(1)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn save(&mut self, new: &NewTranscript) -> Result<i64> {
        let tx = self.0.transaction()?;
        tx.execute(
            "INSERT INTO transcripts (source, duration, words) VALUES (?1, ?2, ?3)",
            params![new.source, new.duration, serde_json::to_string(new.words)?],
        )?;
        let id = tx.last_insert_rowid();
        for (i, (print, found)) in new.voiceprints.iter().zip(new.matches).enumerate() {
            let link = found.map(|m| if m.certain { "match" } else { "maybe" });
            tx.execute(
                "INSERT INTO speakers (transcript_id, number, voiceprint, person_id, link, score)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    id,
                    i as i64 + 1,
                    print.as_deref().map(to_blob),
                    found.map(|m| m.person),
                    link,
                    found.map(|m| m.score),
                ],
            )?;
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn load(&self, id: i64) -> Result<Transcript> {
        let (source, duration, words) = self
            .0
            .query_row(
                "SELECT source, duration, words FROM transcripts WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?)),
            )
            .optional()?
            .with_context(|| format!("there is no transcript {id}"))?;
        let mut query = self.0.prepare(
            "SELECT number, name, link, score
             FROM speakers LEFT JOIN people ON people.id = person_id
             WHERE transcript_id = ?1 ORDER BY number",
        )?;
        let speakers = query.query_map([id], |r| {
            let number: i64 = r.get(0)?;
            let name: Option<String> = r.get(1)?;
            let link: Option<String> = r.get(2)?;
            Ok(Speaker {
                number: number as usize,
                label: match name {
                    Some(name) if link.as_deref() == Some("maybe") => format!("{name}?"),
                    Some(name) => name,
                    None => format!("Speaker {number}"),
                },
                score: r.get(3)?,
            })
        })?;
        Ok(Transcript {
            id,
            source,
            duration,
            speakers: speakers.collect::<rusqlite::Result<_>>()?,
            words: serde_json::from_str(&words)?,
        })
    }

    pub fn name(&mut self, id: i64, names: &[(usize, String)]) -> Result<()> {
        let tx = self.0.transaction()?;
        for (number, name) in names {
            let number = *number as i64;
            let has_voice: bool = tx
                .query_row(
                    "SELECT voiceprint IS NOT NULL FROM speakers
                     WHERE transcript_id = ?1 AND number = ?2",
                    [id, number],
                    |r| r.get(0),
                )
                .optional()?
                .with_context(|| format!("transcript {id} has no speaker {number}"))?;
            if !has_voice {
                eprintln!(
                    "warning: there is no voiceprint for speaker {number}, so {name} will be named here but not learned"
                );
            }
            tx.execute("INSERT OR IGNORE INTO people (name) VALUES (?1)", [name])?;
            let (person, _) = person(&tx, name)?;
            tx.execute(
                "UPDATE speakers SET person_id = NULL, link = NULL, score = NULL
                 WHERE transcript_id = ?1 AND person_id = ?2 AND link = 'maybe'",
                [id, person],
            )?;
            tx.execute(
                "UPDATE speakers SET person_id = ?3, link = 'named', score = NULL
                 WHERE transcript_id = ?1 AND number = ?2",
                [id, number, person],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn people(&self) -> Result<Vec<Person>> {
        let mut query = self.0.prepare(
            "SELECT name,
                    COUNT(CASE WHEN link = 'named' THEN voiceprint END),
                    COUNT(DISTINCT CASE WHEN link != 'maybe' THEN transcript_id END)
             FROM people LEFT JOIN speakers ON person_id = people.id
             GROUP BY people.id ORDER BY name",
        )?;
        let rows = query.query_map([], |r| {
            Ok(Person {
                name: r.get(0)?,
                examples: r.get(1)?,
                transcripts: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn rename(&mut self, old: &str, new: &str) -> Result<()> {
        let tx = self.0.transaction()?;
        let (id, old) = person(&tx, old)?;
        let taken: Option<i64> = tx
            .query_row("SELECT id FROM people WHERE name = ?1", [new], |r| r.get(0))
            .optional()?;
        if taken.is_some_and(|other| other != id) {
            bail!("{new} already exists, so {old} was not renamed");
        }
        tx.execute(
            "UPDATE people SET name = ?2 WHERE id = ?1",
            params![id, new],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn forget(&mut self, name: &str, similar: f32) -> Result<usize> {
        let tx = self.0.transaction()?;
        let (id, _) = person(&tx, name)?;
        let mut own = vec![];
        let mut others = vec![];
        {
            let mut query = tx.prepare(
                "SELECT rowid, voiceprint, person_id, link FROM speakers
                 WHERE voiceprint IS NOT NULL",
            )?;
            let mut rows = query.query([])?;
            while let Some(r) = rows.next()? {
                let row: i64 = r.get(0)?;
                let print = from_blob(&r.get::<_, Vec<u8>>(1)?);
                let link: Option<String> = r.get(3)?;
                if r.get::<_, Option<i64>>(2)? == Some(id) {
                    own.push((row, print));
                } else if link.as_deref() != Some("named") {
                    others.push((row, print));
                }
            }
        }
        let lookalikes = others
            .iter()
            .filter(|(_, print)| own.iter().any(|(_, o)| cosine(print, o) >= similar));
        let mut erased = 0;
        for (row, _) in own.iter().chain(lookalikes) {
            erased += tx.execute(
                "UPDATE speakers SET voiceprint = NULL WHERE rowid = ?1",
                [row],
            )?;
        }
        tx.execute(
            "UPDATE speakers SET person_id = NULL, link = NULL, score = NULL WHERE person_id = ?1",
            [id],
        )?;
        tx.execute("DELETE FROM people WHERE id = ?1", [id])?;
        tx.commit()?;
        self.0.execute_batch("VACUUM")?;
        Ok(erased)
    }
}

pub fn private_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir)
        .and_then(|()| fs::set_permissions(dir, Permissions::from_mode(0o700)))
        .with_context(|| format!("cannot prepare {}", dir.display()))
}

fn person(tx: &Transaction, name: &str) -> Result<(i64, String)> {
    tx.query_row("SELECT id, name FROM people WHERE name = ?1", [name], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })
    .optional()?
    .with_context(|| format!("there is no saved person called {name}"))
}

fn to_blob(print: &[f32]) -> Vec<u8> {
    print.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn from_blob(blob: &[u8]) -> Vec<f32> {
    blob.as_chunks::<4>()
        .0
        .iter()
        .map(|&b| f32::from_le_bytes(b))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::Word;
    use std::path::PathBuf;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("whotalked-{name}-{}", std::process::id()));
            private_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn save(store: &mut Store, prints: &[Vec<f32>], matches: &[Option<Match>]) -> i64 {
        let words: Vec<_> = (1..=prints.len())
            .map(|speaker| SpokenWord {
                speaker,
                word: Word {
                    start: speaker as f64,
                    end: speaker as f64 + 0.5,
                    text: "hi".into(),
                },
            })
            .collect();
        let voiceprints: Vec<_> = prints.iter().cloned().map(Some).collect();
        store
            .save(&NewTranscript {
                source: "a.wav",
                duration: 9.0,
                words: &words,
                voiceprints: &voiceprints,
                matches,
            })
            .unwrap()
    }

    fn labels(store: &Store, id: i64) -> Vec<String> {
        let speakers = store.load(id).unwrap().speakers;
        speakers.into_iter().map(|s| s.label).collect()
    }

    #[test]
    fn naming_teaches_voices_and_replaces_guesses() {
        let dir = TempDir::new("naming");
        let mut store = Store::open(&dir.0).unwrap();
        let first = save(&mut store, &[vec![1.0, 0.0], vec![0.0, 1.0]], &[None, None]);
        store.name(first, &[(1, "Anna".into())]).unwrap();
        assert_eq!(labels(&store, first), ["Anna", "Speaker 2"]);
        let known = store.examples().unwrap();
        assert_eq!(known.len(), 1);

        let guess = Match {
            person: known[0].person,
            score: 0.6,
            certain: false,
        };
        let second = save(
            &mut store,
            &[vec![0.6, 0.8], vec![1.0, 0.0]],
            &[Some(guess), None],
        );
        assert_eq!(labels(&store, second), ["Anna?", "Speaker 2"]);
        store.name(second, &[(2, "anna".into())]).unwrap();
        assert_eq!(labels(&store, second), ["Speaker 1", "Anna"]);
        assert_eq!(store.examples().unwrap().len(), 2);
        assert!(store.name(second, &[(3, "Eve".into())]).is_err());
        assert_eq!(store.people().unwrap().len(), 1);
    }

    #[test]
    fn rename_refuses_an_existing_name() {
        let dir = TempDir::new("rename");
        let mut store = Store::open(&dir.0).unwrap();
        let id = save(&mut store, &[vec![1.0, 0.0], vec![0.0, 1.0]], &[None, None]);
        store
            .name(id, &[(1, "Anna".into()), (2, "Mark".into())])
            .unwrap();
        assert!(store.rename("Anna", "mark").is_err());
        store.rename("anna", "ANNA").unwrap();
        store.rename("Mark", "Tom").unwrap();
        assert_eq!(labels(&store, id), ["ANNA", "Tom"]);
    }

    #[test]
    fn forget_leaves_no_trace_of_the_voice_in_any_file() {
        let dir = TempDir::new("forget");
        let mut store = Store::open(&dir.0).unwrap();
        let voice = |seed: usize| -> Vec<f32> {
            let raw: Vec<f32> = (0..256).map(|i| ((i * 7 + seed) as f32).sin()).collect();
            crate::voices::unit(&raw)
        };
        let (anna, mark) = (voice(1), voice(3));
        let first = save(&mut store, &[anna.clone(), mark.clone()], &[None, None]);
        let unnamed = save(&mut store, std::slice::from_ref(&anna), &[None]);
        store
            .name(first, &[(1, "Anna Karenina".into()), (2, "Mark".into())])
            .unwrap();

        let on_disk = |needle: &[u8]| {
            fs::read_dir(&dir.0).unwrap().any(|entry| {
                let bytes = fs::read(entry.unwrap().path()).unwrap();
                bytes.windows(needle.len()).any(|w| w == needle)
            })
        };
        assert!(on_disk(&to_blob(&anna)[..64]));
        assert_eq!(store.forget("anna karenina", 0.55).unwrap(), 2);
        assert!(!on_disk(&to_blob(&anna)[..64]));
        assert!(!on_disk(b"Karenina"));
        assert!(on_disk(&to_blob(&mark)[..64]));
        assert_eq!(labels(&store, first), ["Speaker 1", "Mark"]);
        assert_eq!(labels(&store, unnamed), ["Speaker 1"]);
        assert!(store.forget("Anna Karenina", 0.55).is_err());
    }

    #[test]
    fn data_is_readable_only_by_the_user() {
        let dir = TempDir::new("private");
        Store::open(&dir.0).unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir.0), 0o700);
        assert_eq!(mode(&dir.0.join("whotalked.db")), 0o600);
    }
}
