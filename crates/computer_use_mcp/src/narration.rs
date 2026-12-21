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
pub(super) async fn mix(path: &Path, cues: &[(u64, String)]) -> Option<()> {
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
        graph.push_str(&format!("[{}:a]", i + 1));
        if let Some((next, _)) = cues.get(i + 1) {
            graph.push_str(&format!(
                "atrim=duration={:.3},",
                next.saturating_sub(*ms) as f64 / 1000.
            ));
        }
        graph.push_str(&format!("adelay={ms}:all=1[a{i}];"));
    }
    for i in 0..cues.len() {
        graph.push_str(&format!("[a{i}]"));
    }
    graph.push_str(&format!("amix=inputs={}:normalize=0,apad[out]", cues.len()));
    mux.args([
        "-filter_complex",
        &graph,
        "-map",
        "0:v",
        "-map",
        "[out]",
        "-c:v",
        "copy",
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
