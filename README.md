# whotalked

> **Work in progress.** The main features work, but commands, output and the saved data format may still change.
> Recognition has been tested on very few voices. See [Known limits](#known-limits).

A macOS command-line tool that turns a video or audio file into a transcript showing who said what.
Name a speaker once, and whotalked recognizes that voice in later files.

```
[00:00:04] Anna: Shall we start?
[00:00:06] Mark: Yes, go ahead.
[00:00:09] Speaker 3: One moment, please.
```

Everything runs on your Mac. Only `whotalked setup` uses the network, to download the models.

## Install

You need:

- a Mac with Apple Silicon
- Apple command line tools: `xcode-select --install`
- [Rust](https://rustup.rs) 1.96 or newer
- ffmpeg: `brew install ffmpeg`
- about 3 GB of free disk space for the build and the models

Then run:

```
git clone https://github.com/painhardcore/whotalked.git
cd whotalked
make all
```

`make all` checks the tools, builds and installs the `whotalked` command into `~/.cargo/bin`, and downloads the models (about 890 MB).
If the download stops, run `make models` to continue it.
Every model file is pinned to a fixed version and checked against a SHA-256 checksum.

Run `make` to see the other targets, such as `make build`, `make test` and `make uninstall`.

## Use

Transcribe a file:

```
whotalked transcribe meeting.mp4
```

The transcript goes to the terminal. The transcript ID and the numbered speakers are printed with it.
Use them to name the speakers:

```
whotalked name 1 1=Anna 2=Mark
```

This prints the transcript again with the names, without transcribing again, and remembers both voices.
If one person was split into two speakers, give both numbers the same name to merge them.

In later files, a clear voice match gets the name, a borderline one gets a question mark (`Anna?`), and an unknown voice stays `Speaker 1`, `Speaker 2` and so on.
Confirm or correct a guess with `whotalked name`. Each time you name a speaker, that recording is added to the person's voice examples.

Choose a format and an output file:

```
whotalked transcribe meeting.mp4 -o meeting.srt
whotalked transcribe meeting.mp4 --format json
whotalked name 1 -o meeting.md
```

The formats are `txt`, `md`, `srt` and `json`. Without `--format`, the file extension decides.

Manage saved people:

```
whotalked people list
whotalked people rename Anna "Anna Smith"
whotalked people forget Mark
```

### Options for `transcribe`

| Option | Meaning |
|---|---|
| `--speakers N` | At most N speakers. Extra voices are merged into the closest one. It cannot find more speakers than were detected. |
| `--match-threshold X` | Similarity needed to use a saved name. Default 0.70, or set `WHOTALKED_MATCH`. |
| `--maybe-threshold X` | Similarity needed to suggest a name with `?`. Default 0.55, or set `WHOTALKED_MAYBE`. |

## Privacy

Voiceprints are biometric data. Ask people before you save their voices.

- Transcripts, voiceprints and models are stored only in `~/Library/Application Support/whotalked/`. Only your user can read that folder.
- whotalked never writes audio to disk. It passes from ffmpeg to whotalked in memory.
- Every new transcript keeps one voiceprint per speaker, including speakers without a name, so that you can name them later.
- `people forget` deletes the person, all their voiceprints, and similar voiceprints of speakers you have not named. Their transcripts stay, with the name replaced by `Speaker N`.
- `people forget` cannot reach copies made by Time Machine or other backups, or transcripts you exported to files.

## Measured results

Measured on a MacBook with an M1 chip and 16 GB of memory, using two meetings with the same four people from the AMI Meeting Corpus.
The speakers were named in the first meeting only.

| | 17.5 min meeting | 39 min meeting |
|---|---|---|
| Time | 55 to 61 s | 2 to 3 min |
| Peak memory | 2.1 GB | 2.1 to 2.5 GB |
| Word error rate (approximate) | 16.8% | 15.3% |
| Words given to the right speaker | 96.6% | 97.2% |
| People recognized from the first meeting | | 4 of 4 (similarity 0.93 to 0.96) |

People often talk over each other in these meetings, which raises the error rate.
Times vary with what else the Mac is doing. These runs had other apps open.
The speaker figure counts only words that were transcribed correctly.

## Known limits

- **Few voices tested.** The thresholds are based on four people recorded on one day with the same microphones. Expect to adjust them for other recordings.
- **Too many speakers.** In long recordings, short fragments can appear as extra speakers. Merge them with `--speakers N`, or by giving them the same name.
- **Too few speakers.** Similar voices in a short recording can be merged into one speaker. This cannot be corrected afterwards.
- **Overlapping speech.** Each word gets one speaker, and words can be lost when people talk at the same time.
- **Only the first audio track** of a file is used.
- **Languages.** The speech model supports 25 European languages. Only English has been tested here.
- **8 GB Macs.** Memory use should fit, but this has not been tested on one.

## Development

```
make lint
make test
make e2e
```

`make e2e` needs the models. It creates two videos with the built-in macOS voices, names the speakers in the first, and checks that they are recognized in the second, all with the network blocked.

## Credits

whotalked uses these models, both under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/):

- Speech recognition: [Parakeet TDT 0.6B v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) by NVIDIA, in the [int8 ONNX version](https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx) by istupakov
- Speaker detection: [speaker-diarization-community-1](https://huggingface.co/pyannote/speaker-diarization-community-1) by pyannote, including WeSpeaker voice embeddings, in the [CoreML version](https://huggingface.co/avencera/speakrs-models) by avencera

They run through [parakeet-rs](https://github.com/altunenes/parakeet-rs) and [speakrs](https://github.com/avencera/speakrs).
