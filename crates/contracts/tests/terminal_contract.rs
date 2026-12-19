use opencode_rk_contracts::{
    MAX_SAFE_TERMINAL_NUMBER, ShellOutputPage, TerminalId, TerminalInfo, TerminalOutput,
};

#[test]
fn cp27_v4_terminal_id_contract() {
    assert_eq!(TerminalId::parse("pty_persistent_1").unwrap().number(), 1);
    assert_eq!(
        TerminalId::new(MAX_SAFE_TERMINAL_NUMBER)
            .unwrap()
            .as_str(),
        "pty_persistent_9007199254740991"
    );
    for invalid in [
        "pty_persistent_0",
        "pty_persistent_-1",
        "pty_persistent_+1",
        "pty_persistent_01",
        "pty_persistent_1.0",
        "pty_persistent_1e3",
        "pty_persistent_9007199254740992",
        "pty_1",
        "pty_persistent_ 1",
    ] {
        assert!(TerminalId::parse(invalid).is_err(), "accepted {invalid}");
    }
    let encoded = serde_json::to_string(&TerminalId::new(42).unwrap()).unwrap();
    assert_eq!(encoded, r#""pty_persistent_42""#);
    assert_eq!(
        serde_json::from_str::<TerminalId>(&encoded).unwrap().number(),
        42
    );
}

#[test]
fn terminal_metadata_and_output_preserve_explicit_owner_and_unknown_foreground() {
    let id = TerminalId::new(7).unwrap();
    let info = TerminalInfo {
        id: id.clone(),
        session_id: "session-a".into(),
        title: Some("shell".into()),
        foreground_process: None,
        command: vec!["/bin/sh".into()],
        cwd: "/work".into(),
        cols: 93,
        rows: 31,
        status: "running".into(),
        exit_code: None,
    };
    let value = serde_json::to_value(&info).unwrap();
    assert_eq!(value["sessionID"], "session-a");
    assert_eq!(value["foregroundProcess"], serde_json::Value::Null);
    assert_eq!(value["command"], serde_json::json!(["/bin/sh"]));
    assert_eq!(serde_json::from_value::<TerminalInfo>(value).unwrap(), info);

    let output = TerminalOutput {
        terminal_id: id.clone(),
        session_id: "session-a".into(),
        output: "hello".into(),
        cursor: 5,
        size: 5,
        truncated: false,
    };
    let value = serde_json::to_value(&output).unwrap();
    assert_eq!(value["terminalID"], "pty_persistent_7");
    assert_eq!(value["sessionID"], "session-a");
    assert_eq!(serde_json::from_value::<TerminalOutput>(value).unwrap(), output);
}

#[test]
fn shell_output_page_carries_owner_for_every_client_path() {
    let page = ShellOutputPage {
        shell_id: "sh-a".into(),
        session_id: "session-a".into(),
        output: "x".into(),
        cursor: 1,
        size: 1,
    };
    let value = serde_json::to_value(&page).unwrap();
    assert_eq!(value["shellID"], "sh-a");
    assert_eq!(value["sessionID"], "session-a");
    assert_eq!(serde_json::from_value::<ShellOutputPage>(value).unwrap(), page);
}
