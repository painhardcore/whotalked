use crate::transcript::Segment;
use crate::voices::{cosine, unit};
use anyhow::{Context, Result};
use speakrs::pipeline::{DiarizationResult, PipelineConfig, RuntimeConfig};
use speakrs::{CoreMlSegmentationBatch, ExecutionMode, PipelineBuilder};
use std::collections::BTreeMap;
use std::path::Path;

pub struct Diarization {
    pub segments: Vec<Segment>,
    pub voices: BTreeMap<usize, Voice>,
}

impl Diarization {
    pub fn merge_down_to(&mut self, max: usize) {
        while self.voices.len() > max.max(1) {
            let Some((&small, _)) = self
                .voices
                .iter()
                .min_by(|a, b| a.1.clean_frames.total_cmp(&b.1.clean_frames))
            else {
                return;
            };
            let Some(removed) = self.voices.remove(&small) else {
                return;
            };
            let print = removed.print();
            let Some((&nearest, voice)) = self
                .voices
                .iter_mut()
                .map(|(id, voice)| (cosine(&print, &voice.print()), id, voice))
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, id, voice)| (id, voice))
            else {
                return;
            };
            voice.clean_frames += removed.clean_frames;
            for (sum, x) in voice.sum.iter_mut().zip(&removed.sum) {
                *sum += x;
            }
            for segment in &mut self.segments {
                if segment.speaker == small {
                    segment.speaker = nearest;
                }
            }
        }
        self.segments
            .retain(|s| self.voices.is_empty() || self.voices.contains_key(&s.speaker));
    }
}

pub struct Voice {
    clean_frames: f32,
    sum: Vec<f32>,
}

impl Voice {
    pub fn print(&self) -> Vec<f32> {
        unit(&self.sum)
    }
}

pub fn diarize(models: &Path, audio: &[f32]) -> Result<Diarization> {
    let mode = ExecutionMode::CoreMl;
    let runtime = RuntimeConfig {
        coreml_segmentation_batch: CoreMlSegmentationBatch::Single,
        ..Default::default()
    };
    let mut pipeline = PipelineBuilder::from_dir(models, mode)?
        .runtime(runtime)
        .build()
        .context("cannot load the speaker models")?;
    let artifacts = pipeline
        .run_inference_only(audio)
        .context("speaker detection failed")?;
    let result = pipeline.finish_post_inference(artifacts, &PipelineConfig::for_mode(mode))?;

    let segments = result
        .exclusive_segments
        .iter()
        .map(|s| {
            let cluster = s
                .speaker
                .strip_prefix("SPEAKER_")
                .and_then(|n| n.parse().ok());
            Ok(Segment {
                start: s.start,
                end: s.end,
                speaker: cluster.with_context(|| format!("unknown speaker label {}", s.speaker))?,
            })
        })
        .collect::<Result<_>>()?;
    Ok(Diarization {
        segments,
        voices: voices(&result),
    })
}

fn voices(r: &DiarizationResult) -> BTreeMap<usize, Voice> {
    let (chunks, frames, locals) = r.segmentations.dim();
    let mut voices: BTreeMap<usize, Voice> = BTreeMap::new();
    for c in 0..chunks {
        for l in 0..locals {
            let Ok(cluster) = usize::try_from(r.hard_clusters[[c, l]]) else {
                continue;
            };
            let clean = (0..frames)
                .filter(|&f| {
                    let active: f32 = (0..locals).map(|k| r.segmentations[[c, f, k]]).sum();
                    r.segmentations[[c, f, l]] > 0.5 && active < 1.5
                })
                .count() as f32;
            let size = r.embeddings.dim().2;
            let embedding: Vec<f32> = (0..size).map(|d| r.embeddings[[c, l, d]]).collect();
            let norm = cosine(&embedding, &embedding).sqrt();
            if clean == 0.0 || !norm.is_normal() {
                continue;
            }
            let voice = voices.entry(cluster).or_insert_with(|| Voice {
                clean_frames: 0.0,
                sum: vec![0.0; size],
            });
            voice.clean_frames += clean;
            for (sum, x) in voice.sum.iter_mut().zip(&embedding) {
                *sum += clean * x / norm;
            }
        }
    }
    voices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merging_folds_the_shortest_speaker_into_the_closest_voice() {
        let voice = |clean_frames, x, y| Voice {
            clean_frames,
            sum: vec![x, y],
        };
        let mut d = Diarization {
            segments: (0..3)
                .map(|speaker| Segment {
                    start: speaker as f64,
                    end: speaker as f64 + 1.0,
                    speaker,
                })
                .collect(),
            voices: BTreeMap::from([
                (0, voice(100.0, 100.0, 0.0)),
                (1, voice(5.0, 1.0, 4.0)),
                (2, voice(80.0, 0.0, 80.0)),
            ]),
        };
        d.merge_down_to(2);
        let speakers: Vec<_> = d.segments.iter().map(|s| s.speaker).collect();
        assert_eq!(speakers, [0, 2, 2]);
        assert_eq!(d.voices[&2].clean_frames, 85.0);
        d.merge_down_to(5);
        assert_eq!(d.voices.len(), 2);
    }
}
