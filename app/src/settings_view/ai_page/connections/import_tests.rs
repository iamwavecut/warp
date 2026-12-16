use super::*;

#[test]
fn pi_groups_overrides_and_ignores_auth_fields() {
    let mut preview = Preview::default();
    preview.parse(Source::Pi, br#"{"providers":{"studio":{
        "baseUrl":"http://localhost:9000/v1/", "api":"openai-completions",
        "apiKey":"$EXAMPLE", "headers":{"unused":"ignored"},
        "models":[{"id":"a"},{"id":"a"},{"id":"b","api":"openai-responses"},{"id":"c","api":"unknown"}]
    }}}"#).unwrap();
    preview.prepare(&[], &HashMap::new());
    assert_eq!(preview.candidates.len(), 2);
    let first = &preview.candidates[0].config;
    assert_eq!(first.models, ["a"]);
    assert_eq!(first.api_key_env_var, None);
    assert_eq!(first.api_type, CustomApiType::OpenAiCompatible);
    assert_eq!(
        preview.candidates[1].config.api_type,
        CustomApiType::OpenAiResponses
    );
    assert_ne!(first.name, preview.candidates[1].config.name);
    assert_eq!(preview.skipped, 1);
}

#[test]
fn omp_anthropic_preserves_the_messages_path() {
    let mut preview = Preview::default();
    preview.parse(Source::Omp, b"providers:\n  local:\n    baseUrl: http://localhost:9000\n    api: anthropic-messages\n    models:\n      - id: test\n").unwrap();
    let config = &preview.candidates[0].config;
    assert_eq!(config.base_url, "http://localhost:9000/v1");
    assert_eq!(config.api_type, CustomApiType::AnthropicMessages);
    assert_eq!(config.models, ["test"]);
}

#[test]
fn opencode_requires_explicit_selection_and_never_reuses_a_key() {
    let mut preview = Preview::default();
    preview
        .parse(
            Source::OpenCode,
            br#"{"provider":{"test":{
        "npm":"@ai-sdk/openai-compatible","options":{"baseURL":"https://example.org/v1"},
        "models":{"alias":{"id":"org/name"},"other":{}}
    }}}"#,
        )
        .unwrap();
    let mut keys = HashMap::from([("opencode-test".into(), String::new())]);
    preview.prepare(&[], &keys);
    assert!(preview.selection(&[], &keys).is_err());
    let candidate = &mut preview.candidates[0];
    assert_eq!(candidate.config.name, "opencode-test-2");
    let index = candidate
        .config
        .models
        .iter()
        .position(|m| m == "org/name")
        .unwrap();
    candidate.selected.insert(index);
    let imported = preview.selection(&[], &keys).unwrap();
    assert_eq!(imported[0].models, ["org/name"]);
    assert!(preview.selection(&imported, &keys).is_err());
    keys.insert(imported[0].name.clone(), String::new());
    assert!(preview.selection(&[], &keys).is_err());
    preview.prepare(&imported, &keys);
    assert_eq!(preview.candidates[0].config.models, ["other"]);
}

#[test]
fn rejects_indirect_or_credential_bearing_destinations() {
    for raw in [
        "file:///tmp/file",
        "https://user@example.com",
        "https://example.org/?q=x",
        "https://example.org/#x",
        "$HOST",
        "https://example.org/{env:URL}",
        "https://example.org/v1/messages",
    ] {
        assert_eq!(endpoint(raw), None);
    }
    assert!(Preview::default().parse(Source::Pi, b"bad json").is_err());
}

#[cfg(unix)]
#[test]
fn rejects_symlinks_and_large_files() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("settings");
    std::fs::File::create(&file)
        .unwrap()
        .set_len(MAX_BYTES + 1)
        .unwrap();
    assert!(read(root.path(), "settings").is_err());
    std::fs::write(&file, b"{}").unwrap();
    std::os::unix::fs::symlink(&file, root.path().join("link")).unwrap();
    assert!(read(root.path(), "link").is_err());
    assert_eq!(read(root.path(), "settings").unwrap().unwrap(), b"{}");
}
