//! Local, opt-in main-display capture. No network or audio input.

use std::{process::Stdio, time::Duration};

use async_trait::async_trait;
use instant::Instant;
use objc2_core_graphics::{CGDisplayCopyDisplayMode, CGDisplayMode, CGMainDisplayID};
use tempfile::TempPath;
use tokio::{io::AsyncWriteExt, process::Command};

use crate::{
    RecordingCompletionStatus, RecordingConfig, RecordingError, RecordingHandle, RecordingOutput,
};

pub(crate) struct Capture {
    process: tokio::process::Child,
    path: TempPath,
    started: Instant,
}

pub struct Recorder;

impl Recorder {
    pub fn new() -> Self {
        Self
    }
}

fn capture_args(config: &RecordingConfig, width: u32, height: u32) -> Vec<String> {
    [
        "-y",
        "-f",
        "avfoundation",
        "-framerate",
        &config.frame_rate.to_string(),
        "-capture_cursor",
        "1",
        "-pixel_format",
        "uyvy422",
        "-video_size",
        &format!("{width}x{height}"),
        "-t",
        &format!("{:.3}", config.max_duration.as_secs_f64()),
        "-i",
        "Capture screen 0:none",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-movflags",
        "+faststart",
        "-fs",
        &config.max_size_bytes.to_string(),
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

#[async_trait]
impl crate::Recorder for Recorder {
    async fn start(&self, config: RecordingConfig) -> Result<RecordingHandle, RecordingError> {
        let (width, height) = {
            let mode = CGDisplayCopyDisplayMode(CGMainDisplayID()).ok_or_else(|| {
                RecordingError::Environment {
                    reason: "Main display is unavailable".into(),
                }
            })?;
            (
                (CGDisplayMode::pixel_width(Some(&mode)) as u32) & !1,
                (CGDisplayMode::pixel_height(Some(&mode)) as u32) & !1,
            )
        };
        if width == 0 || height == 0 {
            return Err(RecordingError::Environment {
                reason: "Invalid display dimensions".into(),
            });
        }
        let start_error = |error: std::io::Error| RecordingError::Start {
            reason: error.to_string(),
        };
        let path = tempfile::Builder::new()
            .prefix("warp-recording-")
            .suffix(".mp4")
            .tempfile()
            .map_err(start_error)?
            .into_temp_path();
        let mut process = Command::new("ffmpeg")
            .args(capture_args(&config, width, height))
            .arg(&*path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(start_error)?;
        let started = Instant::now();
        while !std::fs::metadata(&*path).is_ok_and(|metadata| metadata.len() > 0) {
            if process.try_wait().map_err(start_error)?.is_some()
                || started.elapsed() >= Duration::from_secs(15)
            {
                return Err(RecordingError::Start {
                    reason:
                        "No video received; check ffmpeg and macOS Screen Recording permissions"
                            .into(),
                });
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok(RecordingHandle {
            width,
            height,
            capture: Some(Capture {
                process,
                path,
                started,
            }),
        })
    }

    async fn stop(&self, mut handle: RecordingHandle) -> Result<RecordingOutput, RecordingError> {
        let finalize_error = |error: std::io::Error| RecordingError::Finalize {
            reason: error.to_string(),
        };
        let Capture {
            mut process,
            path,
            started,
        } = handle
            .capture
            .take()
            .ok_or_else(|| RecordingError::Finalize {
                reason: "No live recording".into(),
            })?;
        let status = if let Some(status) = process.try_wait().map_err(finalize_error)? {
            status
        } else {
            if let Some(mut stdin) = process.stdin.take() {
                let _ = stdin.write_all(b"q\n").await;
            }
            tokio::time::timeout(Duration::from_secs(15), process.wait())
                .await
                .map_err(|_| RecordingError::Finalize {
                    reason: "Recording did not finalize in time".into(),
                })?
                .map_err(finalize_error)?
        };
        let size_bytes = std::fs::metadata(&*path).map_err(finalize_error)?.len();
        if !status.success() || size_bytes == 0 {
            return Err(RecordingError::Finalize {
                reason: format!("ffmpeg returned {status}"),
            });
        }
        Ok(RecordingOutput {
            path: path.keep().map_err(|error| finalize_error(error.error))?,
            duration: started.elapsed(),
            width: handle.width,
            height: handle.height,
            size_bytes,
            completion_status: RecordingCompletionStatus::Completed,
        })
    }
}

#[cfg(test)]
#[test]
fn screen_capture_selects_no_audio_and_bounds_output() {
    let args = capture_args(&RecordingConfig::default(), 1280, 720);
    assert!(
        args.windows(2)
            .any(|pair| pair == ["-i", "Capture screen 0:none"])
    );
    assert!(args.windows(2).any(|pair| pair == ["-t", "600.000"]));
    assert!(args.windows(2).any(|pair| pair == ["-fs", "1073741824"]));
}
