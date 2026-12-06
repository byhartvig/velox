use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use std::io::{self, Write};
use velox_core::review::{
    MAX_REVIEW_EVIDENCE_BYTES, MAX_REVIEW_REQUEST_BYTES, MAX_REVIEW_RESPONSE_BYTES,
    MAX_REVIEW_SUMMARY_BYTES, REVIEW_ID_PATTERN, REVIEW_UNAVAILABLE, ReviewOutcome, ReviewRequest,
    ReviewResponse, ReviewViewport, deserialize_report_summary, encode_json, read_frame,
};

const PROTOCOL_VERSION: &str = "2025-11-25";
const MAX_MCP_RESPONSE_BYTES: usize =
    MAX_REVIEW_RESPONSE_BYTES + MAX_REVIEW_EVIDENCE_BYTES * 2 + MAX_REVIEW_REQUEST_BYTES + 1024;
const STATUS: &str = "review_status";
const CAPTURE: &str = "review_capture";
const REPORT: &str = "review_report";

pub fn run_stdio() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut input = stdin.lock();
    let mut output = stdout.lock();
    let mut initialized = false;

    loop {
        let (response, close) = match read_frame(&mut input, MAX_REVIEW_REQUEST_BYTES) {
            Ok(Some(frame)) => (handle_message(&frame, &mut initialized), false),
            Ok(None) => break,
            Err(error) if error.kind() == io::ErrorKind::InvalidData => (
                Some(rpc_error(
                    Value::Null,
                    -32600,
                    "MCP request exceeds the size limit.",
                )),
                true,
            ),
            Err(_) => break,
        };
        if let Some(response) = response
            && write_response(&mut output, &response).is_err()
        {
            break;
        }
        if close {
            break;
        }
    }
}

fn write_response(output: &mut impl Write, response: &Value) -> io::Result<()> {
    let bytes = encode_json(response, MAX_MCP_RESPONSE_BYTES).or_else(|_| {
        encode_json(
            &rpc_error(
                response["id"].clone(),
                -32603,
                "MCP response exceeds the size limit.",
            ),
            MAX_MCP_RESPONSE_BYTES,
        )
    })?;
    output.write_all(&bytes)?;
    output.write_all(b"\n")?;
    output.flush()
}

#[derive(Deserialize)]
struct RpcMessage<'a> {
    jsonrpc: String,
    method: String,
    #[serde(default, deserialize_with = "present")]
    id: Option<Value>,
    #[serde(borrow)]
    params: Option<&'a RawValue>,
}

fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

fn handle_message(frame: &[u8], initialized: &mut bool) -> Option<Value> {
    let message: RpcMessage<'_> = match serde_json::from_slice(frame) {
        Ok(message) => message,
        Err(error) => {
            return Some(if error.is_syntax() || error.is_eof() {
                rpc_error(Value::Null, -32700, "Invalid JSON.")
            } else {
                rpc_error(Value::Null, -32600, "Invalid MCP request.")
            });
        }
    };
    if frame.trim_ascii_start().first() != Some(&b'{')
        || message.jsonrpc != "2.0"
        || message
            .id
            .as_ref()
            .is_some_and(|id| !(id.is_string() || id.is_i64() || id.is_u64()))
    {
        return Some(rpc_error(Value::Null, -32600, "Invalid MCP request."));
    }
    let id = message.id?;
    let result = match message.method.as_str() {
        "initialize" => {
            #[derive(Deserialize)]
            struct Initialize {
                #[serde(rename = "protocolVersion")]
                protocol_version: String,
            }
            let Some(params) = message
                .params
                .and_then(|raw| object(raw.get()))
                .and_then(|raw| serde_json::from_str::<Initialize>(raw).ok())
            else {
                return Some(rpc_error(
                    id,
                    -32602,
                    "A protocolVersion string is required.",
                ));
            };
            *initialized = true;
            json!({
                "protocolVersion": negotiate_version(&params.protocol_version),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "VeloxReviewMCP", "version": env!("CARGO_PKG_VERSION") }
            })
        }
        "ping" => json!({}),
        "tools/list" if *initialized => json!({ "tools": tool_definitions() }),
        "tools/call" if *initialized => match call_tool(message.params) {
            Ok(result) => result,
            Err(message) => return Some(rpc_error(id, -32602, message)),
        },
        "tools/list" | "tools/call" => {
            return Some(rpc_error(id, -32002, "Initialize the MCP server first."));
        }
        _ => return Some(rpc_error(id, -32601, "Method not found.")),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

fn negotiate_version(requested: &str) -> &str {
    match requested {
        "2024-11-05" | "2025-03-26" | "2025-06-18" | PROTOCOL_VERSION => requested,
        _ => PROTOCOL_VERSION,
    }
}

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn tool_definitions() -> Value {
    let review_id = json!({
        "type": "string",
        "description": "Review UUID explicitly shared by the user.",
        "pattern": REVIEW_ID_PATTERN,
        "minLength": 36,
        "maxLength": 36,
    });
    json!([
        {
            "name": STATUS,
            "description": "Read the status of a shared Velox review.",
            "inputSchema": {
                "type": "object",
                "properties": { "review_id": review_id },
                "required": ["review_id"],
                "additionalProperties": false
            }
        },
        {
            "name": CAPTURE,
            "description": "Collect JSON evidence and an available PNG for a shared Velox review.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "review_id": review_id,
                    "viewport": { "type": "string", "enum": ["desktop", "tablet", "phone"] }
                },
                "required": ["review_id"],
                "additionalProperties": false
            }
        },
        {
            "name": REPORT,
            "description": "Publish a short plain-text agent assessment to a shared Velox review. Use the capture_id from the latest browser capture for that review. The outcome is the agent's assessment for human review.",
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "review_id": review_id,
                    "capture_id": {
                        "type": "string",
                        "description": "UUID returned by the latest capture for this review.",
                        "pattern": REVIEW_ID_PATTERN,
                        "minLength": 36,
                        "maxLength": 36
                    },
                    "outcome": { "type": "string", "enum": ["ready_for_review", "needs_work"] },
                    "summary": {
                        "type": "string",
                        "description": "Plain-text assessment up to 800 UTF-8 bytes. Newline is the only allowed control character.",
                        "minLength": 1,
                        "maxLength": MAX_REVIEW_SUMMARY_BYTES
                    }
                },
                "required": ["review_id", "capture_id", "outcome", "summary"],
                "additionalProperties": false
            }
        }
    ])
}

fn call_tool(params: Option<&RawValue>) -> Result<Value, &'static str> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ToolCall<'a> {
        name: String,
        #[serde(borrow)]
        arguments: Option<&'a RawValue>,
        #[serde(rename = "_meta")]
        _metadata: Option<&'a RawValue>,
    }

    let call: ToolCall<'_> = params
        .and_then(|raw| object(raw.get()))
        .and_then(|raw| serde_json::from_str(raw).ok())
        .ok_or("Invalid tool request.")?;
    if !matches!(call.name.as_str(), STATUS | CAPTURE | REPORT) {
        return Err("Unknown review tool.");
    }
    let Some(mut request) = call
        .arguments
        .and_then(|raw| tool_request(&call.name, raw.get()))
    else {
        return Ok(tool_error(match call.name.as_str() {
            REPORT => {
                "Provide review_id, capture_id, a ready_for_review or needs_work outcome, and a non-empty plain-text summary of at most 800 UTF-8 bytes."
            }
            _ => {
                "Provide a shared review UUID and, for capture, an optional desktop, tablet, or phone viewport."
            }
        }));
    };
    if !request.normalize_id() {
        return Ok(tool_error(REVIEW_UNAVAILABLE));
    }

    let response = match send_review(&request) {
        Ok(response) => response,
        Err(message) => return Ok(tool_error(message)),
    };
    if !response.ok {
        return Ok(tool_error(
            response.error.as_deref().unwrap_or(REVIEW_UNAVAILABLE),
        ));
    }

    let data = response.data.unwrap_or(Value::Null);
    let mut content = vec![json!({ "type": "text", "text": data.to_string() })];
    if let Some(image) = response.image_png_base64 {
        content.push(json!({ "type": "image", "mimeType": "image/png", "data": image }));
    }
    Ok(json!({ "content": content, "isError": false }))
}

fn tool_request(name: &str, arguments: &str) -> Option<ReviewRequest> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct StatusArgs {
        review_id: String,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct CaptureArgs {
        review_id: String,
        #[serde(default, deserialize_with = "present")]
        viewport: Option<ReviewViewport>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ReportArgs {
        review_id: String,
        capture_id: String,
        outcome: ReviewOutcome,
        #[serde(deserialize_with = "deserialize_report_summary")]
        summary: String,
    }

    let arguments = object(arguments)?;
    match name {
        STATUS => {
            let args: StatusArgs = serde_json::from_str(arguments).ok()?;
            Some(ReviewRequest::Status {
                review_id: args.review_id,
            })
        }
        CAPTURE => {
            let args: CaptureArgs = serde_json::from_str(arguments).ok()?;
            Some(ReviewRequest::Capture {
                review_id: args.review_id,
                viewport: args.viewport,
            })
        }
        REPORT => {
            let args: ReportArgs = serde_json::from_str(arguments).ok()?;
            Some(ReviewRequest::Report {
                review_id: args.review_id,
                capture_id: args.capture_id,
                outcome: args.outcome,
                summary: args.summary,
            })
        }
        _ => None,
    }
}

fn object(encoded: &str) -> Option<&str> {
    encoded.trim_start().starts_with('{').then_some(encoded)
}

fn tool_error(message: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": message }], "isError": true })
}

#[cfg(target_os = "macos")]
fn send_review(request: &ReviewRequest) -> Result<ReviewResponse, &'static str> {
    use std::fs;
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;
    use velox_core::review::{
        effective_uid, read_socket_frame, review_socket_path, verify_peer, write_socket_frame,
    };

    let unavailable = "Velox review IPC is unavailable. Open Velox and share a review.";
    let invalid_response = "Velox returned invalid or oversized review evidence.";
    let missing_response = "Velox closed the review connection before delivering a response.";
    let path = review_socket_path();
    let metadata = fs::symlink_metadata(&path).map_err(|_| unavailable)?;
    if !metadata.file_type().is_socket()
        || metadata.uid() != effective_uid()
        || metadata.mode() & 0o777 != 0o600
    {
        return Err(unavailable);
    }
    let stream = UnixStream::connect(&path).map_err(|_| unavailable)?;
    verify_peer(&stream).map_err(|_| unavailable)?;
    let payload =
        encode_json(request, MAX_REVIEW_REQUEST_BYTES).map_err(|_| "Invalid review request.")?;
    write_socket_frame(&stream, &payload, Duration::from_secs(2)).map_err(|_| unavailable)?;
    let frame = read_socket_frame(&stream, MAX_REVIEW_RESPONSE_BYTES, Duration::from_secs(16))
        .map_err(|error| match error.kind() {
            io::ErrorKind::InvalidData => invalid_response,
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => {
                "Timed out waiting for the Velox review response."
            }
            io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset => missing_response,
            _ => unavailable,
        })?
        .ok_or(missing_response)?;
    let response: ReviewResponse = serde_json::from_slice(&frame).map_err(|_| invalid_response)?;
    response
        .validate(request.is_capture())
        .map_err(|_| invalid_response)?;
    Ok(response)
}

#[cfg(not(target_os = "macos"))]
fn send_review(_: &ReviewRequest) -> Result<ReviewResponse, &'static str> {
    Err("Velox review IPC is available on macOS.")
}
