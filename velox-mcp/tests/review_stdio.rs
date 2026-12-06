#![cfg(target_os = "macos")]

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use velox_core::review::{
    MAX_REVIEW_EVIDENCE_BYTES, MAX_REVIEW_REQUEST_BYTES, MAX_REVIEW_RESPONSE_BYTES,
    REVIEW_UNAVAILABLE, ReviewOutcome, ReviewRequest, ReviewResponse, ReviewViewport, encode_json,
    read_socket_frame, write_socket_frame,
};

const REVIEW_BIN: &str = env!("CARGO_BIN_EXE_VeloxReviewMCP");
const LEGACY_BIN: &str = env!("CARGO_BIN_EXE_velox-mcp");
const ID: &str = "8fdbb18b-e7c2-4973-9359-9822ee7300a1";
const OTHER_ID: &str = "9ac56abf-1810-4105-8af1-c4ebe276fe8a";
const CAPTURE_ID: &str = "58706c4e-b3b4-4fd8-89e2-d29e7405e742";
const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jf2YAAAAASUVORK5CYII=";
const TIMEOUT: Duration = Duration::from_secs(3);

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = PathBuf::from(format!(
            "/tmp/velox-mcp-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn listen(&self, name: &str) -> UnixListener {
        let path = self.0.join(name);
        let listener = UnixListener::bind(&path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
        listener
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn invoke(bin: impl AsRef<Path>, args: &[&str], dir: &TestDir, input: &[u8]) -> Vec<Value> {
    let mut process = Command::new(bin.as_ref())
        .args(args)
        .env("VELOX_DATA_DIR", &dir.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    process.stdin.take().unwrap().write_all(input).unwrap();
    let output = process.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty(), "{:?}", output.stderr);
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn rpc(id: usize, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

fn initialize(version: &str) -> Value {
    rpc(
        1,
        "initialize",
        json!({
            "protocolVersion": version,
            "clientInfo": {"name": "review-test", "version": "0.1.0"},
            "capabilities": {}
        }),
    )
}

fn call(id: usize, tool: &str, arguments: Value) -> Value {
    rpc(
        id,
        "tools/call",
        json!({ "name": tool, "arguments": arguments }),
    )
}

fn lines(messages: &[Value]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for msg in messages {
        writeln!(&mut bytes, "{msg}").unwrap();
    }
    bytes
}

fn accept(listener: &UnixListener, expected: ReviewRequest) -> UnixStream {
    let (stream, _) = listener.accept().unwrap();
    let request = read_socket_frame(&stream, MAX_REVIEW_REQUEST_BYTES, TIMEOUT)
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<ReviewRequest>(&request).unwrap(),
        expected
    );
    stream
}

fn reply(stream: &UnixStream, response: ReviewResponse) {
    let bytes = encode_json(&response, MAX_REVIEW_RESPONSE_BYTES).unwrap();
    write_socket_frame(stream, &bytes, TIMEOUT).unwrap();
}

#[test]
fn executable_names_negotiate_only_review_tools_and_preserve_legacy_default() {
    let dir = TestDir::new();
    let alias = dir.0.join("VeloxReviewMCP");
    fs::copy(LEGACY_BIN, &alias).unwrap();
    for (binary, args, version, expected) in [
        (Path::new(REVIEW_BIN), &[][..], "2025-11-25", "2025-11-25"),
        (
            Path::new(LEGACY_BIN),
            &["--review-only"][..],
            "2025-03-26",
            "2025-03-26",
        ),
        (&alias, &[][..], "2026-01-01", "2025-11-25"),
    ] {
        let input = lines(&[
            initialize(version),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            rpc(2, "tools/list", json!({})),
            rpc(3, "resources/list", json!({})),
            rpc(4, "prompts/list", json!({})),
            call(5, "eval_js", json!({"script": "1"})),
            call(6, "launch_browser", json!({})),
            rpc(7, "ping", json!({})),
        ]);
        let messages = invoke(binary, args, &dir, &input);
        assert_eq!(messages.len(), 7);
        assert_eq!(messages[0]["result"]["protocolVersion"], expected);
        assert_eq!(
            messages[0]["result"]["serverInfo"]["name"],
            "VeloxReviewMCP"
        );
        assert_eq!(messages[0]["result"]["capabilities"], json!({"tools": {}}));
        let tools = messages[1]["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 3);
        for (index, tool) in tools[..2].iter().enumerate() {
            assert_eq!(tool["name"], ["review_status", "review_capture"][index]);
            let schema = &tool["inputSchema"];
            assert_eq!(schema["additionalProperties"], false);
            assert_eq!(schema["required"], json!(["review_id"]));
            let properties = schema["properties"].as_object().unwrap();
            assert_eq!(properties.len(), index + 1);
            assert_eq!(properties["review_id"]["minLength"], 36);
            assert_eq!(properties["review_id"]["maxLength"], 36);
        }
        assert_eq!(
            tools[1]["inputSchema"]["properties"]["viewport"]["enum"],
            json!(["desktop", "tablet", "phone"])
        );
        let report = &tools[2];
        assert_eq!(report["name"], "review_report");
        assert_eq!(
            report["annotations"],
            json!({
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false,
            })
        );
        let schema = &report["inputSchema"];
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(
            schema["required"],
            json!(["review_id", "capture_id", "outcome", "summary"])
        );
        let properties = schema["properties"].as_object().unwrap();
        assert_eq!(properties.len(), 4);
        assert_eq!(
            properties["capture_id"]["pattern"],
            properties["review_id"]["pattern"]
        );
        assert_eq!(
            properties["outcome"]["enum"],
            json!(["ready_for_review", "needs_work"])
        );
        assert_eq!(properties["summary"]["maxLength"], 800);
        assert_eq!(messages[2]["error"]["code"], -32601);
        assert_eq!(messages[3]["error"]["code"], -32601);
        assert_eq!(messages[4]["error"]["code"], -32602);
        assert_eq!(messages[5]["error"]["code"], -32602);
        assert_eq!(messages[6]["result"], json!({}));
    }
    let legacy = invoke(
        LEGACY_BIN,
        &[],
        &dir,
        &lines(&[initialize("2024-11-05"), rpc(2, "tools/list", json!({}))]),
    );
    assert_eq!(legacy[0]["result"]["serverInfo"]["name"], "velox-mcp");
    assert!(
        legacy[1]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "list_tabs")
    );
}

#[test]
fn only_valid_review_arguments_reach_the_dedicated_socket() {
    let dir = TestDir::new();
    let listener = dir.listen("review.sock");
    let generic = dir.listen("ipc.sock");
    let browser = std::thread::spawn(move || {
        let stream = accept(
            &listener,
            ReviewRequest::Status {
                review_id: OTHER_ID.into(),
            },
        );
        reply(&stream, ReviewResponse::err(REVIEW_UNAVAILABLE));
        let stream = accept(
            &listener,
            ReviewRequest::Status {
                review_id: ID.into(),
            },
        );
        reply(&stream, ReviewResponse::success(json!({"state": "ready"})));
        let stream = accept(
            &listener,
            ReviewRequest::Capture {
                review_id: ID.into(),
                viewport: Some(ReviewViewport::Phone),
            },
        );
        reply(
            &stream,
            ReviewResponse::success(json!({"viewport":"phone"})).with_png(PNG.into()),
        );
        let stream = accept(
            &listener,
            ReviewRequest::Capture {
                review_id: ID.into(),
                viewport: None,
            },
        );
        reply(
            &stream,
            ReviewResponse::success(json!({"viewport":"desktop"})),
        );
        listener.set_nonblocking(true).unwrap();
        generic.set_nonblocking(true).unwrap();
        assert!(
            matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
        );
        assert!(
            matches!(generic.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
        );
    });

    let mut messages = vec![initialize("2025-06-18")];
    for (index, arguments) in [
        json!({"review_id": ID, "url": "https://example.test/"}),
        json!({"review_id": ID, "selector": "body"}),
        json!({"review_id": ID, "script": "1"}),
        json!({"review_id": ID, "output_path": "/tmp/capture.png"}),
        json!({"review_id": ID, "password": "a"}),
        json!({"review_id": ID, "tab_id": ID}),
        json!({"review_id": ID, "viewport": "1920x1080"}),
        json!({"review_id": ID, "viewport": null}),
        json!({"review_id": ID, "viewport": {"width": 100}}),
        json!({"review_id": "../browser"}),
        json!({}),
    ]
    .into_iter()
    .enumerate()
    {
        messages.push(call(index + 2, "review_capture", arguments));
    }
    messages.push(call(
        13,
        "review_status",
        json!({"review_id": ID, "viewport": "desktop"}),
    ));
    let mut input = lines(&messages);
    writeln!(&mut input, r#"{{"jsonrpc":"2.0","id":14,"method":"tools/call","params":{{"name":"review_status","arguments":{{"review_id":"{ID}","review_id":"{ID}"}}}}}}"#).unwrap();
    input.extend(lines(&[
        call(15, "review_status", json!({"review_id": OTHER_ID})),
        call(
            16,
            "review_status",
            json!({"review_id": ID.to_ascii_uppercase()}),
        ),
        call(
            17,
            "review_capture",
            json!({"review_id": ID, "viewport": "phone"}),
        ),
        call(18, "review_capture", json!({"review_id": ID})),
    ]));
    let responses = invoke(REVIEW_BIN, &[], &dir, &input);
    browser.join().unwrap();
    assert_eq!(responses.len(), 18);
    assert!(
        responses[1..15]
            .iter()
            .all(|response| response["result"]["isError"] == true)
    );
    assert_eq!(
        responses[14]["result"]["content"][0]["text"],
        REVIEW_UNAVAILABLE
    );
    assert_eq!(
        responses[15]["result"]["content"],
        json!([{"type":"text","text":"{\"state\":\"ready\"}"}])
    );
    assert_eq!(
        responses[16]["result"]["content"][1],
        json!({
            "type": "image", "mimeType": "image/png", "data": PNG
        })
    );
    assert_eq!(
        responses[17]["result"]["content"].as_array().unwrap().len(),
        1
    );
}

#[test]
fn report_sends_only_valid_assessments_and_rejects_browser_images() {
    let dir = TestDir::new();
    let listener = dir.listen("review.sock");
    let summary = format!("{}\nCheck footer.", "é".repeat(393));
    assert_eq!(summary.len(), 800);
    let expected_summary = summary.clone();
    let browser = std::thread::spawn(move || {
        for (outcome, response) in [
            (
                ReviewOutcome::ReadyForReview,
                ReviewResponse::success(json!({"recorded": true})),
            ),
            (
                ReviewOutcome::NeedsWork,
                ReviewResponse::success(json!({})).with_png(PNG.into()),
            ),
            (
                ReviewOutcome::NeedsWork,
                ReviewResponse::err(REVIEW_UNAVAILABLE),
            ),
        ] {
            let stream = accept(
                &listener,
                ReviewRequest::Report {
                    review_id: ID.into(),
                    capture_id: CAPTURE_ID.into(),
                    outcome,
                    summary: expected_summary.clone(),
                },
            );
            reply(&stream, response);
        }
        listener.set_nonblocking(true).unwrap();
        assert!(
            matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
        );
    });

    let arguments = json!({
        "review_id": ID.to_ascii_uppercase(),
        "capture_id": CAPTURE_ID.to_ascii_uppercase(),
        "outcome": "ready_for_review",
        "summary": summary,
    });
    let mut invalid_calls = Vec::new();
    for (key, value) in [
        ("extra", json!(true)),
        ("review_id", json!("../review")),
        ("capture_id", json!(CAPTURE_ID.replace('-', ""))),
        ("outcome", json!("passed")),
        ("summary", json!("")),
        ("summary", json!(" \n ")),
        ("summary", json!("contains\tcontrol")),
        ("summary", json!("é".repeat(401))),
    ] {
        let mut invalid = arguments.clone();
        invalid[key] = value;
        invalid_calls.push(call(invalid_calls.len() + 2, "review_report", invalid));
    }
    for key in ["review_id", "capture_id", "outcome", "summary"] {
        let mut invalid = arguments.clone();
        invalid.as_object_mut().unwrap().remove(key);
        invalid_calls.push(call(invalid_calls.len() + 2, "review_report", invalid));
    }

    let mut input = lines(&[initialize("2025-11-25")]);
    input.extend(lines(&invalid_calls));
    let first_valid = 1 + invalid_calls.len();
    let mut needs_work = arguments.clone();
    needs_work["outcome"] = "needs_work".into();
    input.extend(lines(&[
        call(first_valid + 1, "review_report", arguments),
        call(first_valid + 2, "review_report", needs_work.clone()),
        call(first_valid + 3, "review_report", needs_work),
    ]));
    let responses = invoke(REVIEW_BIN, &[], &dir, &input);
    assert_eq!(responses.len(), first_valid + 3);
    assert!(
        responses[1..first_valid]
            .iter()
            .all(|response| response["result"]["isError"] == true)
    );
    assert_eq!(
        responses[first_valid]["result"],
        json!({"isError": false, "content": [{"type":"text","text":"{\"recorded\":true}"}]})
    );
    assert_eq!(
        responses[first_valid + 1]["result"],
        json!({
            "isError": true,
            "content": [{"type":"text","text":"Velox returned invalid or oversized review evidence."}],
        })
    );
    assert_eq!(
        responses[first_valid + 2]["result"],
        json!({"isError": true, "content": [{"type": "text", "text": REVIEW_UNAVAILABLE}]})
    );
    browser.join().unwrap();
}

#[test]
fn rejects_overlong_stdio_and_browser_evidence_frames() {
    let dir = TestDir::new();
    let listener = dir.listen("review.sock");
    let browser = std::thread::spawn(move || {
        let stream = accept(
            &listener,
            ReviewRequest::Status {
                review_id: ID.into(),
            },
        );
        reply(
            &stream,
            ReviewResponse::success("x".repeat(MAX_REVIEW_EVIDENCE_BYTES)),
        );
        let stream = accept(
            &listener,
            ReviewRequest::Status {
                review_id: ID.into(),
            },
        );
        reply(
            &stream,
            ReviewResponse::success(json!({})).with_png(PNG.into()),
        );
        let stream = accept(
            &listener,
            ReviewRequest::Capture {
                review_id: ID.into(),
                viewport: None,
            },
        );
        let _ = write_socket_frame(&stream, &vec![b'x'; MAX_REVIEW_RESPONSE_BYTES + 1], TIMEOUT);
    });
    let mut input = lines(&[
        initialize("2025-11-25"),
        call(2, "review_status", json!({"review_id": ID})),
        call(3, "review_status", json!({"review_id": ID})),
        call(4, "review_capture", json!({"review_id": ID})),
    ]);
    input.extend(vec![b'x'; MAX_REVIEW_REQUEST_BYTES + 1]);
    input.push(b'\n');
    let responses = invoke(REVIEW_BIN, &[], &dir, &input);
    browser.join().unwrap();
    assert_eq!(responses.len(), 5);
    assert!(
        responses[1..4]
            .iter()
            .all(|response| response["result"]["isError"] == true)
    );
    assert!(
        responses[1..4]
            .iter()
            .all(|response| response.to_string().len() < 512)
    );
    assert_eq!(responses[4]["error"]["code"], -32600);
}

#[test]
fn rejects_non_objects_and_tools_before_initialization() {
    let dir = TestDir::new();
    let mut input = lines(&[
        call(1, "review_status", json!({"review_id": ID})),
        initialize("2024-11-05"),
        call(2, "review_status", json!([ID])),
        call(3, "review_capture", json!([ID, "phone"])),
        rpc(
            4,
            "tools/call",
            json!(["review_status", {"review_id": ID}, {}]),
        ),
    ]);
    input.extend_from_slice(b"[\"2.0\",\"ping\",5,null]\n{\n");
    let responses = invoke(REVIEW_BIN, &[], &dir, &input);
    assert_eq!(responses[0]["error"]["code"], -32002);
    assert_eq!(responses[1]["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(responses[2]["result"]["isError"], true);
    assert_eq!(responses[3]["result"]["isError"], true);
    assert_eq!(responses[4]["error"]["code"], -32602);
    assert_eq!(responses[5]["error"]["code"], -32600);
    assert_eq!(responses[6]["error"]["code"], -32700);
}
