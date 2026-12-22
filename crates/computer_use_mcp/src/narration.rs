use std::{path::Path, process::Stdio};
use tokio::{io::AsyncWriteExt, process::Command};

fn quiet(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

/// Keep the silent original until all speech and the replacement file are ready.
pub(super) async fn mix(path: &Path, cues: &[(u64, String)], duration: f64) -> Option<()> {
    let dir = tempfile::tempdir_in(path.parent()?).ok()?;
    let result = dir.path().join("demo.mp4");
    let mut mux = quiet("ffmpeg");
    mux.arg("-i").arg(path);
    let mut graph = String::new();
    for (i, (ms, text)) in cues.iter().enumerate() {
        let audio = dir.path().join(format!("{i}.aiff"));
        let mut speech = quiet("/usr/bin/say")
            .arg("-o")
            .arg(&audio)
            .stdin(Stdio::piped())
            .spawn()
            .ok()?;
        speech.stdin.take()?.write_all(text.as_bytes()).await.ok()?;
        speech.wait().await.ok()?.success().then_some(())?;
        mux.arg("-i").arg(audio);
        if i == 0 {
            graph.push_str(&format!("[1:a]adelay={ms}:all=1"));
        } else {
            // Pad the accumulated track only when the next cue starts later.
            graph.push_str(&format!(
                ",apad=whole_dur={:.3}[prev{i}];[prev{i}][{}:a]concat=n=2:v=0:a=1",
                *ms as f64 / 1000.,
                i + 1
            ));
        }
    }
    // Pad short speech to the capture duration. For longer speech, hold the
    // last frame until the finite audio track ends.
    graph.push_str(&format!(
        ",apad=whole_dur={duration:.6}[out];[0:v]tpad=stop_mode=clone:stop=-1[video]"
    ));
    mux.args([
        "-filter_complex",
        &graph,
        "-map",
        "[video]",
        "-map",
        "[out]",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-c:a",
        "aac",
        "-shortest",
        "-movflags",
        "+faststart",
    ])
    .arg(&result)
    .status()
    .await
    .ok()?
    .success()
    .then_some(())?;
    std::fs::rename(result, path).ok()
}

#[cfg(test)]
#[path = "narration_tests.rs"]
mod tests;
