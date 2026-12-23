use serde_json::Value;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const NO_NETWORK: &str = "(version 1)(allow default)(deny network*)";
const DATA: &str = "Library/Application Support/whotalked";

const FIRST: [(&str, &str); 6] = [
    (
        "Samantha",
        "Good morning. Shall we start with the budget for the new kitchen? I went through all the numbers last night.",
    ),
    (
        "Daniel",
        "Yes, please go ahead. I have been waiting for those figures since Monday, and the builder keeps calling me.",
    ),
    (
        "Samantha",
        "The cabinets are cheaper than we expected, but the floor will cost almost twice as much as last year.",
    ),
    (
        "Daniel",
        "That is a problem. Could we keep the old floor in the hallway and only replace the part near the window?",
    ),
    (
        "Samantha",
        "We could try that. I will ask the carpenter whether the colours can be matched before we decide anything.",
    ),
    (
        "Daniel",
        "Great. Send me a short message when you know more, and I will talk to the bank on Thursday afternoon.",
    ),
];

const SECOND: [(&str, &str); 6] = [
    (
        "Daniel",
        "Welcome back, everyone. The train was late again, so let us skip the introduction and look at the holiday plans.",
    ),
    (
        "Rishi",
        "I would love to see the mountains this time. My sister went there in June and she could not stop talking about it.",
    ),
    (
        "Samantha",
        "Mountains sound wonderful, but remember that the tickets must be booked before the end of the month.",
    ),
    (
        "Rishi",
        "I can take care of the tickets. Somebody else should look for a small hotel that also accepts large dogs.",
    ),
    (
        "Daniel",
        "Leave the hotel to me. I know a quiet place by the lake where we stayed with my parents three years ago.",
    ),
    (
        "Samantha",
        "Perfect. Then I will make a list of everything we need to pack, starting with warm jackets and good shoes.",
    ),
];

struct Sandbox(PathBuf);

impl Drop for Sandbox {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

impl Sandbox {
    fn new() -> Self {
        let models = std::env::home_dir().unwrap().join(DATA).join("models");
        assert!(models.is_dir(), "run `make models` first");
        let root = std::env::temp_dir().join(format!("whotalked-e2e-{}", std::process::id()));
        fs::create_dir_all(root.join(DATA)).unwrap();
        symlink(models, root.join(DATA).join("models")).unwrap();
        Self(root)
    }

    fn offline(&self, program: &str) -> Command {
        let mut command = Command::new("/usr/bin/sandbox-exec");
        command
            .args(["-p", NO_NETWORK, program])
            .env("HOME", &self.0)
            .env_remove("WHOTALKED_MATCH")
            .env_remove("WHOTALKED_MAYBE");
        command
    }

    fn whotalked(&self, args: &[&str]) -> Output {
        let mut command = self.offline(env!("CARGO_BIN_EXE_whotalked"));
        checked(command.args(args))
    }

    fn transcribe(&self, file: &Path) -> Value {
        let out = self.whotalked(&["transcribe", file.to_str().unwrap(), "--format", "json"]);
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn video(&self, name: &str, lines: &[(&str, &str)]) -> PathBuf {
        let mut ffmpeg = Command::new("ffmpeg");
        ffmpeg.args(["-v", "error", "-f", "lavfi", "-i", "color=s=64x64:r=5"]);
        for (i, (voice, text)) in lines.iter().enumerate() {
            let line = self.0.join(format!("{name}-{i}.aiff"));
            checked(
                Command::new("say")
                    .args(["-v", voice, "-o"])
                    .arg(&line)
                    .arg(text),
            );
            ffmpeg.arg("-i").arg(line);
        }
        let inputs: String = (1..=lines.len()).map(|i| format!("[{i}:a]")).collect();
        let filter = format!("{inputs}concat=n={}:v=0:a=1[a]", lines.len());
        let video = self.0.join(format!("{name}.mp4"));
        ffmpeg
            .args(["-filter_complex", &filter, "-map", "0:v", "-map", "[a]"])
            .arg("-shortest")
            .arg(&video);
        checked(&mut ffmpeg);
        video
    }
}

fn checked(command: &mut Command) -> Output {
    let out = command.output().unwrap();
    assert!(
        out.status.success(),
        "{command:?}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn summary(transcript: &Value) -> String {
    let turns = transcript["turns"].as_array().unwrap();
    let lines = turns
        .iter()
        .map(|t| format!("{}: {}\n", t["speaker"], t["text"]));
    format!("{}\n{}", transcript["speakers"], lines.collect::<String>())
}

fn speaker_saying<'a>(transcript: &'a Value, phrase: &str) -> &'a str {
    transcript["turns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["text"].as_str().unwrap().to_lowercase().contains(phrase))
        .unwrap_or_else(|| panic!("nobody said {phrase:?} in {}", summary(transcript)))["speaker"]
        .as_str()
        .unwrap()
}

#[test]
#[ignore = "needs the downloaded models, ffmpeg and macOS voices"]
fn people_named_in_one_video_are_recognized_in_the_next_without_network() {
    let sandbox = Sandbox::new();
    let blocked = sandbox
        .offline("/usr/bin/curl")
        .args(["-sS", "-m", "5", "https://huggingface.co"])
        .output()
        .unwrap();
    assert!(!blocked.status.success(), "the network is not blocked");

    let first = sandbox.transcribe(&sandbox.video("first", &FIRST));
    assert_eq!(
        first["speakers"].as_array().unwrap().len(),
        2,
        "{}",
        summary(&first)
    );
    assert_eq!(speaker_saying(&first, "cabinets"), "Speaker 1");
    assert_eq!(speaker_saying(&first, "hallway"), "Speaker 2");

    let id = first["id"].to_string();
    let named = sandbox.whotalked(&["name", &id, "1=Anna", "2=Mark"]);
    let text = String::from_utf8(named.stdout).unwrap();
    assert!(text.starts_with("[00:00:00] Anna: Good morning."), "{text}");

    let second = sandbox.transcribe(&sandbox.video("second", &SECOND));
    assert_eq!(
        speaker_saying(&second, "jackets"),
        "Anna",
        "{}",
        summary(&second)
    );
    assert_eq!(
        speaker_saying(&second, "introduction"),
        "Mark",
        "{}",
        summary(&second)
    );
    assert!(
        speaker_saying(&second, "sister").starts_with("Speaker "),
        "{}",
        summary(&second)
    );

    sandbox.whotalked(&["people", "forget", "Anna"]);
    let people = sandbox.whotalked(&["people", "list"]);
    let people = String::from_utf8(people.stdout).unwrap();
    assert!(
        people.starts_with("Mark") && !people.contains("Anna"),
        "{people}"
    );
}
