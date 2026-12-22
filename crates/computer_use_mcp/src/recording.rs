//! Screen recordings of a computer-use session, published when they stop.

use std::path::PathBuf;

use computer_use::{Recorder, RecordingCompletionStatus, RecordingHandle};
use serde_json::{Value, json};

use crate::{ToolError, publish};

#[cfg(target_os = "macos")]
#[path = "narration.rs"]
mod narration;

/// Where finished recordings are published.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordingDestination {
    /// Moved into a local directory.
    Directory(PathBuf),
}

pub(crate) enum RecordingFinalizeReason {
    StoppedByAgent,
    RunEnded,
}

pub(crate) struct ActiveRecording {
    id: String,
    handle: RecordingHandle,
    title: Option<String>,
    description: Option<String>,
    #[cfg(target_os = "macos")]
    started: std::time::Instant,
    #[cfg(target_os = "macos")]
    actions: Vec<(f64, f64)>,
    #[cfg(target_os = "macos")]
    cues: Vec<(u64, String)>,
}

impl ActiveRecording {
    pub fn new(
        id: String,
        handle: RecordingHandle,
        title: Option<String>,
        description: Option<String>,
    ) -> Self {
        Self {
            id,
            handle,
            title,
            description,
            #[cfg(target_os = "macos")]
            started: std::time::Instant::now(),
            #[cfg(target_os = "macos")]
            actions: Vec::new(),
            #[cfg(target_os = "macos")]
            cues: Vec::new(),
        }
    }

    #[cfg(target_os = "macos")]
    pub fn narrate(&mut self, text: &str) -> Result<(), ToolError> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > 500 || text.contains("[[") {
            return Err("Use 1–500 characters of plain speech.".into());
        }
        if self.cues.len() >= 128 {
            return Err("Recording narration limit reached.".into());
        }
        self.cues
            .push((self.started.elapsed().as_millis() as u64, text.to_owned()));
        Ok(())
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    #[cfg(target_os = "macos")]
    pub fn successful_action(&mut self, start: std::time::Instant) {
        if self.actions.len() < 1000 {
            self.actions.push((
                start.saturating_duration_since(self.started).as_secs_f64(),
                self.started.elapsed().as_secs_f64(),
            ));
        }
    }
}

/// Stops `recording` and publishes its video to `destination`, returning a summary for the model.
pub(crate) async fn finish(
    recorder: &dyn Recorder,
    recording: ActiveRecording,
    destination: &RecordingDestination,
    reason: RecordingFinalizeReason,
) -> Result<Value, ToolError> {
    let ActiveRecording {
        handle,
        title,
        description,
        #[cfg(target_os = "macos")]
        actions,
        ..
    } = recording;
    let output = recorder
        .stop(handle)
        .await
        .map_err(|error| format!("Failed to stop the recording: {error}"))?;
    let RecordingDestination::Directory(directory) = destination;
    #[cfg(target_os = "macos")]
    let narrated = !recording.cues.is_empty()
        && tokio::time::timeout(
            std::time::Duration::from_secs(30),
            narration::mix(&output.path, &recording.cues, output.duration.as_secs_f64()),
        )
        .await
        .ok()
        .flatten()
        .is_some();
    // Keep the original timeline when speech is present.
    #[cfg(target_os = "macos")]
    if !narrated {
        trim_recording(&output.path, &actions, output.duration.as_secs_f64()).await;
    }
    let saved = publish::move_into(&output.path, directory)
        .await
        .map_err(|error| {
            format!(
                "{error} The recording was kept at {}.",
                output.path.display()
            )
        });
    let mut summary =
        json!({"status": "saved", "path": saved?, "title": title, "description": description});
    #[cfg(target_os = "macos")]
    if !recording.cues.is_empty() {
        summary["narrated"] = json!(narrated);
    }
    summary["duration_secs"] = json!(output.duration.as_secs_f64());
    summary["width_px"] = json!(output.width);
    summary["height_px"] = json!(output.height);
    summary["termination_reason"] = json!(match (reason, output.completion_status) {
        (_, RecordingCompletionStatus::StoppedEarly) => "Recording stopped early",
        (RecordingFinalizeReason::StoppedByAgent, _) => "Stopped by agent",
        (RecordingFinalizeReason::RunEnded, _) => "Session ended",
    });
    Ok(summary)
}

#[cfg(target_os = "macos")]
fn keep_segments(actions: &[(f64, f64)], duration: f64) -> Vec<(f64, f64)> {
    let mut keep: Vec<(f64, f64)> = Vec::new();
    for (from, to) in actions {
        let (start, end) = ((from - 1.).max(0.), (to + 1.).min(duration));
        if end <= start {
            continue;
        }
        match keep.last_mut() {
            Some((_, previous_end)) if start <= *previous_end => {
                *previous_end = previous_end.max(end)
            }
            _ => keep.push((start, end)),
        }
    }
    keep
}

#[cfg(target_os = "macos")]
async fn trim_recording(path: &std::path::Path, actions: &[(f64, f64)], duration: f64) {
    use std::{process::Stdio, time::Duration};
    let segments = keep_segments(actions, duration);
    if segments.is_empty() || segments.as_slice() == [(0., duration)] {
        return;
    }
    let mut graph = String::new();
    for (i, (start, end)) in segments.iter().enumerate() {
        graph.push_str(&format!(
            "[0:v]trim=start={start:.3}:end={end:.3},setpts=PTS-STARTPTS[s{i}];"
        ));
    }
    for i in 0..segments.len() {
        graph.push_str(&format!("[s{i}]"));
    }
    graph.push_str(&format!("concat=n={}:v=1:a=0[out]", segments.len()));
    let Some(parent) = path.parent() else {
        return;
    };
    let Ok(cut) = tempfile::Builder::new().suffix(".mp4").tempfile_in(parent) else {
        return;
    };
    let cut = cut.into_temp_path();
    let mut command = tokio::process::Command::new("ffmpeg");
    command
        .arg("-y")
        .arg("-i")
        .arg(path)
        .args([
            "-filter_complex",
            &graph,
            "-map",
            "[out]",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
        ])
        .arg(&*cut)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if tokio::time::timeout(Duration::from_secs(120), command.status())
        .await
        .is_ok_and(|status| status.is_ok_and(|status| status.success()))
        && std::fs::metadata(&*cut).is_ok_and(|meta| meta.len() > 0)
    {
        let _ = std::fs::rename(&*cut, path);
    }
}

#[cfg(all(target_os = "macos", test))]
#[test]
fn smart_cut_merges_overlaps_and_trims_idle_gaps() {
    assert_eq!(
        keep_segments(&[(0.5, 1.), (2., 3.), (18., 20.)], 20.),
        vec![(0., 4.), (17., 20.)]
    );
    assert!(keep_segments(&[], 20.).is_empty());
}
