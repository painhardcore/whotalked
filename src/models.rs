use anyhow::{Context, Result, bail};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const MANIFEST: &str = include_str!("../models.sha256");
const SOURCES: [(&str, &str); 2] = [
    (
        "parakeet/",
        "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/2b137ccbd5ba5421c1e1391a227af0ab94a9beb5/",
    ),
    (
        "speakrs/",
        "https://huggingface.co/avencera/speakrs-models/resolve/67f963b6a1d94fcd4678948237b3cc8bd69bf1d8/",
    ),
];

fn manifest() -> impl Iterator<Item = (&'static str, &'static str)> {
    MANIFEST.lines().filter_map(|line| line.split_once("  "))
}

fn url(name: &str) -> Option<String> {
    SOURCES
        .iter()
        .find_map(|(prefix, base)| Some(format!("{base}{}", name.strip_prefix(prefix)?)))
}

fn part(root: &Path, name: &str) -> PathBuf {
    root.join(format!("{name}.part"))
}

pub fn require(root: &Path) -> Result<()> {
    if manifest().all(|(_, name)| root.join(name).is_file()) {
        return Ok(());
    }
    bail!("the models are not downloaded yet. Run: whotalked setup")
}

pub fn setup(root: &Path) -> Result<()> {
    eprintln!("Checking models in {}", root.display());
    let finals: Vec<_> = manifest().map(|(_, name)| root.join(name)).collect();
    let hashes = sha256(&finals)?;
    let mut missing: Vec<_> = manifest()
        .filter(|(sha, name)| hashes.get(&root.join(name)).is_none_or(|h| h != sha))
        .collect();
    if !missing.is_empty() {
        accept_verified_parts(root, &mut missing)?;
    }
    if !missing.is_empty() {
        eprintln!("Downloading {} files from huggingface.co", missing.len());
        download(root, &missing)?;
        accept_verified_parts(root, &mut missing)?;
    }
    if let Some((_, name)) = missing.first() {
        for (_, name) in &missing {
            let path = part(root, name);
            if path.exists() {
                fs::remove_file(&path)?;
            }
        }
        bail!(
            "{} downloaded files failed their checksum, starting with {name}. Run setup again",
            missing.len()
        );
    }
    eprintln!("Models are ready");
    Ok(())
}

fn accept_verified_parts(root: &Path, missing: &mut Vec<(&str, &str)>) -> Result<()> {
    let parts: Vec<_> = missing.iter().map(|(_, name)| part(root, name)).collect();
    let hashes = sha256(&parts)?;
    let mut rest = vec![];
    for &(sha, name) in missing.iter() {
        let path = part(root, name);
        if hashes.get(&path).is_some_and(|h| h == sha) {
            fs::rename(&path, root.join(name))?;
        } else {
            rest.push((sha, name));
        }
    }
    *missing = rest;
    Ok(())
}

fn sha256(paths: &[PathBuf]) -> Result<HashMap<PathBuf, String>> {
    let existing: Vec<_> = paths.iter().filter(|p| p.is_file()).collect();
    if existing.is_empty() {
        return Ok(HashMap::new());
    }
    let output = Command::new("/usr/bin/shasum")
        .args(["-a", "256"])
        .args(&existing)
        .stderr(Stdio::inherit())
        .output()
        .context("cannot run shasum")?;
    if !output.status.success() {
        bail!("shasum could not read the model files");
    }
    let text = String::from_utf8(output.stdout)?;
    Ok(existing
        .into_iter()
        .zip(text.lines())
        .map(|(path, line)| {
            let hash = line.trim_start_matches('\\').chars().take(64).collect();
            (path.clone(), hash)
        })
        .collect())
}

fn download(root: &Path, files: &[(&str, &str)]) -> Result<()> {
    let mut config = String::new();
    for (i, (_, name)) in files.iter().enumerate() {
        let url = url(name).with_context(|| format!("no download source for {name}"))?;
        let output = part(root, name);
        let output = output
            .to_str()
            .context("the home folder path is not valid UTF-8")?
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        if i > 0 {
            config.push_str("next\n");
        }
        writeln!(
            config,
            "url = \"{url}\"\noutput = \"{output}\"\ncontinue-at = -\nfail\nlocation\ncreate-dirs\nretry = 5\nproto = \"=https\""
        )?;
    }
    let mut curl = Command::new("/usr/bin/curl")
        .args(["-q", "--parallel", "--parallel-max", "8", "-K", "-"])
        .stdin(Stdio::piped())
        .spawn()
        .context("cannot run curl")?;
    curl.stdin
        .take()
        .context("cannot write to curl")?
        .write_all(config.as_bytes())?;
    if !curl.wait()?.success() {
        bail!("the download did not finish. Run setup again to continue where it stopped");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_covers_every_file_the_diarizer_loads_and_has_sources() {
        let names: Vec<_> = manifest().map(|(_, name)| name).collect();
        for file in speakrs::models::required_model_files(speakrs::ExecutionMode::CoreMl) {
            assert!(
                names.contains(&format!("speakrs/{file}").as_str()),
                "{file}"
            );
        }
        assert!(manifest().all(|(sha, name)| sha.len() == 64 && url(name).is_some()));
    }
}
