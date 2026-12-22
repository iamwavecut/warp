use super::*;

#[tokio::test]
#[ignore = "requires macOS speech and ffmpeg"]
async fn saved_demo_contains_delayed_speech() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("demo.mp4");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=size=64x64:duration=1.1"
            ])
            .arg(&path)
            .status()
            .await
            .unwrap()
            .success()
    );
    assert!(
        mix(
            &path,
            &[
                (1000, "This sentence must finish before the next cue".into()),
                (1010, "End".into())
            ],
            1.1
        )
        .await
        .is_some()
    );
    let audio = Command::new("ffmpeg")
        .arg("-i")
        .arg(path)
        .args(["-f", "s16le", "-ar", "8000", "-ac", "1", "-"])
        .output()
        .await
        .unwrap();
    assert!(audio.status.success());
    assert!(audio.stdout[..14000].iter().all(|b| *b == 0));
    assert!(audio.stdout[32000..].iter().any(|b| *b != 0));
}
