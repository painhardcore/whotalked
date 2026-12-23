mod asr;
mod audio;
mod diarize;
mod models;
mod store;
mod transcript;
mod voices;

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand, ValueEnum};
use std::io::{ErrorKind, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;
use store::{NewTranscript, Store};
use transcript::{Format, Transcript};
use voices::Thresholds;

#[derive(Parser)]
#[command(version, about, arg_required_else_help = true)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Download the models (the only command that uses the network)
    Setup,
    /// Write a transcript of a video or audio file that shows who said what
    Transcribe {
        file: PathBuf,
        /// Merge extra voices until at most this many speakers remain
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u16).range(1..))]
        speakers: Option<u16>,
        /// Voice similarity from which a saved name is used
        #[arg(
            long,
            value_name = "0..1",
            default_value_t = 0.70,
            env = "WHOTALKED_MATCH"
        )]
        match_threshold: f32,
        /// Voice similarity from which a saved name is suggested, as in "Anna?"
        #[arg(long, value_name = "0..1", default_value_t = MAYBE, env = "WHOTALKED_MAYBE")]
        maybe_threshold: f32,
        #[command(flatten)]
        output: Output,
    },
    /// Name the speakers of a saved transcript and remember their voices
    Name {
        #[arg(value_name = "TRANSCRIPT_ID")]
        id: i64,
        /// Pairs such as 1=Anna 2=Mark. Without pairs, prints the transcript again
        #[arg(value_name = "NUMBER=NAME", value_parser = parse_name)]
        names: Vec<(usize, String)>,
        #[command(flatten)]
        output: Output,
    },
    /// Manage the people whose voices are saved
    #[command(subcommand)]
    People(People),
}

#[derive(Subcommand)]
enum People {
    /// List saved people
    List,
    /// Change a person's name everywhere
    Rename { old: String, new: String },
    /// Delete a person and every voiceprint of them
    Forget { name: String },
}

#[derive(Args)]
struct Output {
    /// Output format [default: from the -o file extension, else txt]
    #[arg(long, value_enum)]
    format: Option<Format>,
    /// Write the transcript to a file instead of the terminal
    #[arg(short, long, value_name = "FILE")]
    output: Option<PathBuf>,
}

const MAYBE: f32 = 0.55;

fn parse_name(pair: &str) -> Result<(usize, String), String> {
    let (number, name) = pair.split_once('=').ok_or("expected NUMBER=NAME")?;
    let number = number
        .trim()
        .parse()
        .map_err(|_| format!("{number:?} is not a speaker number"))?;
    let name = clean_name(name).map_err(|e| e.to_string())?;
    Ok((number, name))
}

fn clean_name(name: &str) -> Result<String> {
    let name = name.trim();
    ensure!(!name.is_empty(), "the name is empty");
    ensure!(
        !name.contains(char::is_control),
        "the name contains control characters"
    );
    Ok(name.to_string())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let data = std::env::home_dir()
        .context("cannot find the home folder")?
        .join("Library/Application Support/whotalked");
    store::private_dir(&data)?;
    let models = data.join("models");

    match cli.command {
        Cmd::Setup => models::setup(&models),
        Cmd::Transcribe {
            file,
            speakers,
            match_threshold: certain,
            maybe_threshold: maybe,
            output,
        } => {
            ensure!(
                0.0 < maybe && maybe <= certain && certain <= 1.0,
                "thresholds must satisfy 0 < maybe ({maybe}) <= match ({certain}) <= 1"
            );
            models::require(&models)?;
            let mut store = Store::open(&data)?;
            let thresholds = Thresholds { certain, maybe };
            let id = transcribe(&mut store, &models, &file, speakers, thresholds)?;
            show(&store.load(id)?, &output)
        }
        Cmd::Name { id, names, output } => {
            let mut store = Store::open(&data)?;
            store.name(id, &names)?;
            show(&store.load(id)?, &output)
        }
        Cmd::People(command) => people(&mut Store::open(&data)?, command),
    }
}

fn transcribe(
    store: &mut Store,
    models: &Path,
    file: &Path,
    max_speakers: Option<u16>,
    thresholds: Thresholds,
) -> Result<i64> {
    let started = Instant::now();
    let samples = audio::decode(file)?;
    let duration = samples.len() as f64 / audio::RATE as f64;
    eprintln!("Audio: {}", transcript::clock(duration));

    eprintln!("Finding speakers");
    let mut diarization = diarize::diarize(&models.join("speakrs"), &samples)?;
    if let Some(max) = max_speakers.map(usize::from) {
        let found = diarization.voices.len();
        if found < max {
            eprintln!("warning: only {found} speakers were found, not {max}");
        }
        diarization.merge_down_to(max);
    }

    let live = std::io::stderr().is_terminal();
    let words = asr::transcribe(
        &models.join("parakeet"),
        &samples,
        &diarization.segments,
        |done| {
            if live {
                eprint!("\rTranscribing: {:3.0}%", done * 100.0);
            }
        },
    )?;
    if live {
        eprintln!();
    }
    if words.is_empty() {
        bail!("no speech found in {}", file.display());
    }
    drop(samples);

    let (words, order) = transcript::attribute(words, &diarization.segments);
    let voiceprints: Vec<_> = order
        .iter()
        .map(|id| diarization.voices.get(id).map(|v| v.print()))
        .collect();
    let matches = voices::recognize(&voiceprints, &store.examples()?, thresholds);
    let id = store.save(&NewTranscript {
        source: &file.display().to_string(),
        duration,
        words: &words,
        voiceprints: &voiceprints,
        matches: &matches,
    })?;
    eprintln!("Done in {:.0} s", started.elapsed().as_secs_f64());
    Ok(id)
}

fn show(transcript: &Transcript, output: &Output) -> Result<()> {
    eprintln!("Transcript ID: {}", transcript.id);
    for s in &transcript.speakers {
        let score = s.score.map(|x| format!("  (similarity {x:.2})"));
        eprintln!("  {}: {}{}", s.number, s.label, score.unwrap_or_default());
    }

    let from_extension = output
        .output
        .as_ref()
        .and_then(|path| Format::from_str(path.extension()?.to_str()?, true).ok());
    let format = output.format.or(from_extension).unwrap_or(Format::Txt);
    let text = transcript.render(format)?;
    if let Some(path) = &output.output {
        std::fs::write(path, text).with_context(|| {
            format!(
                "cannot write {}. The transcript is saved. Print it with: whotalked name {}",
                path.display(),
                transcript.id
            )
        })?;
        eprintln!("Wrote {}", path.display());
        return Ok(());
    }
    print(&text)
}

fn print(text: &str) -> Result<()> {
    match std::io::stdout().write_all(text.as_bytes()) {
        Err(e) if e.kind() != ErrorKind::BrokenPipe => Err(e.into()),
        _ => Ok(()),
    }
}

fn people(store: &mut Store, command: People) -> Result<()> {
    match command {
        People::List => {
            let people = store.people()?;
            if people.is_empty() {
                eprintln!("No saved people. Name speakers with: whotalked name ID 1=Anna");
            }
            let lines: String = people
                .iter()
                .map(|p| {
                    format!(
                        "{}\tvoice examples: {}\ttranscripts: {}\n",
                        p.name, p.examples, p.transcripts
                    )
                })
                .collect();
            print(&lines)
        }
        People::Rename { old, new } => {
            let new = clean_name(&new)?;
            store.rename(&old, &new)?;
            eprintln!("Renamed {old} to {new}");
            Ok(())
        }
        People::Forget { name } => {
            let erased = store.forget(&name, MAYBE)?;
            eprintln!("Forgot {name}. Voiceprints deleted: {erased}");
            Ok(())
        }
    }
}
