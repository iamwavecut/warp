use super::*;

#[test]
fn device_prompt_requires_the_exact_verification_destination() {
    let mut start = json!({"type":"chatgptDeviceCode","loginId":"test",
        "verificationUrl":DEVICE_URL,"userCode":"TEST-ONLY"});
    assert!(device_prompt(&start).is_ok());
    start["verificationUrl"] = json!("https://example.org/codex/device");
    assert!(device_prompt(&start).is_err());
    start["verificationUrl"] = json!(DEVICE_URL);
    start["userCode"] = json!("test\ntext");
    assert!(device_prompt(&start).is_err());
}

#[test]
fn only_visible_safe_models_can_start_a_terminal() {
    let mut models = vec![];
    append_models(
        &json!({"data":[{"id":"entry","model":"test-1.0"},{"id":"a","hidden":true},
        {"model":"--help"},{"model":"bad model"},{"model":"bad;value"},{"model":"$(value)"}]}),
        &mut models,
    )
    .unwrap();
    append_models(
        &json!({"data":[{"model":"test-1.0"},{"id":"test-2"}]}),
        &mut models,
    )
    .unwrap();
    assert_eq!(models, ["test-1.0", "test-2"]);
    let catalog = Catalog {
        executable: "/usr/bin/codex".to_owned(),
        models,
    };
    assert_eq!(
        catalog.command(1).as_deref(),
        Some("/usr/bin/codex -c model_provider=openai --model test-2")
    );
    assert!(catalog.command(2).is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn matches_login_completion_and_follows_model_pages() {
    // All replies are synthetic. The test never opens a browser or reads user settings.
    let mut child = Command::new("/bin/sh").arg("-c").arg(r#"
        read -r init
        echo '{"id":1,"result":{}}'
        read -r initialized
        read -r account
        echo '{"id":2,"result":{"account":null}}'
        read -r start
        echo '{"id":3,"result":{"type":"chatgptDeviceCode","loginId":"test","verificationUrl":"https://auth.openai.com/codex/device","userCode":"TEST-ONLY"}}'
        echo '{"method":"account/login/completed","params":{"loginId":"other","success":false}}'
        echo '{"method":"account/login/completed","params":{"loginId":"test","success":true}}'
        read -r first
        echo '{"id":4,"result":{"data":[{"model":"first"}],"nextCursor":"next"}}'
        read -r second
        case "$second" in *next*) echo '{"id":5,"result":{"data":[{"model":"second"}],"nextCursor":null}}';; esac
    "#).stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true).spawn().unwrap();
    let mut client = Client {
        input: child.stdin.take().unwrap(),
        output: BufReader::new(child.stdout.take().unwrap()),
        request_id: 0,
        pending_login: None,
    };
    let (tx, rx) = async_channel::bounded(2);
    client.login(tx).await.unwrap();
    assert!(rx.recv().await.unwrap().is_some());
    assert_eq!(rx.recv().await.unwrap(), None);
    assert_eq!(client.list().await.unwrap(), ["first", "second"]);
    assert!(child.wait().await.unwrap().success());
}
