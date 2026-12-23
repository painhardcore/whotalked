use anyhow::{Context, Result, bail};
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

pub const RATE: usize = 16_000;

pub fn decode(file: &Path) -> Result<Vec<f32>> {
    let path = file
        .canonicalize()
        .with_context(|| format!("cannot open {}", file.display()))?;
    let mut url = std::ffi::OsString::from("file:");
    url.push(&path);

    let output = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "file,pipe",
        ])
        .arg("-i")
        .arg(url)
        .args(["-map", "0:a:0", "-ac", "1", "-ar", "16000", "-f", "s16le"])
        .arg("pipe:1")
        .output();
    let output = match output {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            bail!("ffmpeg is not installed. Install it with: brew install ffmpeg")
        }
        other => other.context("cannot run ffmpeg")?,
    };

    let messages = String::from_utf8_lossy(&output.stderr);
    if messages.contains("matches no streams") {
        bail!("{} has no audio track", file.display());
    }
    if !output.status.success() {
        bail!(
            "ffmpeg cannot read {}:\n{}",
            file.display(),
            messages.trim()
        );
    }
    if output.stdout.is_empty() {
        bail!("the audio track of {} is empty", file.display());
    }
    if let Some(first) = messages.lines().next() {
        eprintln!("warning: ffmpeg reported problems in the audio: {first}");
    }
    Ok(output
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| f32::from(i16::from_le_bytes(b)) / 32768.0)
        .collect())
}
