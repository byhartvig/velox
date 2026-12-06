use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const MAX_REVIEW_REQUEST_BYTES: usize = 8192;
pub const MAX_REVIEW_SUMMARY_BYTES: usize = 800;
pub const MAX_REVIEW_EVIDENCE_BYTES: usize = 64 * 1024;
pub const MAX_REVIEW_IMAGE_BASE64_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_REVIEW_RESPONSE_BYTES: usize =
    MAX_REVIEW_IMAGE_BASE64_BYTES + MAX_REVIEW_EVIDENCE_BYTES + 256;
pub const REVIEW_ID_PATTERN: &str =
    "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$";
pub const REVIEW_UNAVAILABLE: &str = "Review is unavailable or has not been shared.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReviewViewport {
    Desktop,
    Tablet,
    Phone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewOutcome {
    ReadyForReview,
    NeedsWork,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReviewRequest {
    Status {
        review_id: String,
    },
    Capture {
        review_id: String,
        viewport: Option<ReviewViewport>,
    },
    Report {
        review_id: String,
        capture_id: String,
        outcome: ReviewOutcome,
        #[serde(deserialize_with = "deserialize_report_summary")]
        summary: String,
    },
}

impl ReviewRequest {
    pub fn normalize_id(&mut self) -> bool {
        match self {
            Self::Status { review_id } | Self::Capture { review_id, .. } => {
                normalize_uuid(review_id)
            }
            Self::Report {
                review_id,
                capture_id,
                ..
            } => normalize_uuid(review_id) && normalize_uuid(capture_id),
        }
    }

    pub fn is_capture(&self) -> bool {
        matches!(self, Self::Capture { .. })
    }
}

fn normalize_uuid(id: &mut str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() != 36
        || !bytes.iter().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                *byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
    {
        return false;
    }
    id.make_ascii_lowercase();
    true
}

pub fn deserialize_report_summary<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<String, D::Error> {
    let summary = String::deserialize(deserializer)?;
    if summary.len() > MAX_REVIEW_SUMMARY_BYTES
        || summary.trim().is_empty()
        || summary.chars().any(|ch| ch != '\n' && ch.is_control())
    {
        return Err(serde::de::Error::custom("Invalid review report summary"));
    }
    Ok(summary)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(
        default,
        deserialize_with = "present_data",
        skip_serializing_if = "Option::is_none"
    )]
    pub data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_png_base64: Option<String>,
}

fn present_data<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

impl ReviewResponse {
    pub fn success(value: impl Serialize) -> Self {
        match serde_json::to_value(value) {
            Ok(data) => Self {
                ok: true,
                error: None,
                data: Some(data),
                image_png_base64: None,
            },
            Err(_) => Self::err("Could not encode review evidence."),
        }
    }

    pub fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(message.into()),
            data: None,
            image_png_base64: None,
        }
    }

    pub fn with_png(mut self, image: String) -> Self {
        self.image_png_base64 = Some(image);
        self
    }

    pub fn validate(&self, capture: bool) -> io::Result<()> {
        if !self.ok {
            return match &self.error {
                Some(error)
                    if error.len() <= 512
                        && self.data.is_none()
                        && self.image_png_base64.is_none() =>
                {
                    Ok(())
                }
                _ => Err(invalid_response()),
            };
        }

        if self.error.is_some() {
            return Err(invalid_response());
        }
        let data = self.data.as_ref().ok_or_else(invalid_response)?;
        encode_json(data, MAX_REVIEW_EVIDENCE_BYTES)?;
        if let Some(image) = &self.image_png_base64
            && (!capture || !valid_png_base64(image))
        {
            return Err(invalid_response());
        }
        Ok(())
    }
}

fn invalid_response() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid review response")
}

fn valid_png_base64(image: &str) -> bool {
    if image.len() > MAX_REVIEW_IMAGE_BASE64_BYTES
        || !image.len().is_multiple_of(4)
        || !image.starts_with("iVBORw0KGg")
        || !matches!(image.as_bytes()[10], b'o' | b'p' | b'q' | b'r')
    {
        return false;
    }
    let data = image.trim_end_matches('=');
    image.len() - data.len() <= 2
        && data
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/'))
}

pub fn review_socket_path() -> PathBuf {
    crate::data_dir().join("review.sock")
}

/// Read one newline-delimited frame. The limit excludes the newline.
pub fn read_frame(reader: &mut impl BufRead, max_bytes: usize) -> io::Result<Option<Vec<u8>>> {
    let mut frame = Vec::new();
    let count = reader
        .take((max_bytes + 1) as u64)
        .read_until(b'\n', &mut frame)?;
    if count == 0 {
        return Ok(None);
    }
    if frame.last() == Some(&b'\n') {
        frame.pop();
        return Ok(Some(frame));
    }
    let kind = if count > max_bytes {
        io::ErrorKind::InvalidData
    } else {
        io::ErrorKind::UnexpectedEof
    };
    Err(io::Error::new(kind, "Invalid review frame length"))
}

pub fn read_socket_frame(
    stream: &UnixStream,
    max_bytes: usize,
    timeout: Duration,
) -> io::Result<Option<Vec<u8>>> {
    struct TimedReader<'a> {
        stream: &'a UnixStream,
        deadline: Instant,
    }

    impl Read for TimedReader<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.stream
                .set_read_timeout(Some(remaining(self.deadline)?))?;
            self.stream.read(buf)
        }
    }

    read_frame(
        &mut BufReader::new(TimedReader {
            stream,
            deadline: Instant::now() + timeout,
        }),
        max_bytes,
    )
}

pub fn write_socket_frame(
    mut stream: &UnixStream,
    bytes: &[u8],
    timeout: Duration,
) -> io::Result<()> {
    let deadline = Instant::now() + timeout;
    for mut pending in [bytes, b"\n"] {
        while !pending.is_empty() {
            stream.set_write_timeout(Some(remaining(deadline)?))?;
            match stream.write(pending) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(written) => pending = &pending[written..],
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|time| !time.is_zero())
        .ok_or_else(|| io::ErrorKind::TimedOut.into())
}

/// Cap the allocation during serialization, including JSON escaping.
pub fn encode_json(value: &impl Serialize, max_bytes: usize) -> io::Result<Vec<u8>> {
    struct LimitedBuffer {
        bytes: Vec<u8>,
        max: usize,
    }

    impl Write for LimitedBuffer {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if bytes.len() > self.max - self.bytes.len() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Review output too large",
                ));
            }
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let mut buffer = LimitedBuffer {
        bytes: Vec::new(),
        max: max_bytes,
    };
    serde_json::to_writer(&mut buffer, value)?;
    Ok(buffer.bytes)
}

#[cfg(target_os = "macos")]
pub fn effective_uid() -> u32 {
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    // Darwin defines uid_t as an unsigned 32-bit integer.
    unsafe { geteuid() }
}

#[cfg(target_os = "macos")]
pub fn verify_peer(stream: &UnixStream) -> io::Result<()> {
    use std::os::fd::AsRawFd;

    unsafe extern "C" {
        fn getpeereid(socket: std::ffi::c_int, euid: *mut u32, egid: *mut u32) -> std::ffi::c_int;
    }
    let mut uid = 0;
    let mut gid = 0;
    // The stream owns a valid descriptor and Darwin writes one uid_t and one gid_t.
    if unsafe { getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if uid != effective_uid() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_contract_and_uuid_validation() {
        let mut request: ReviewRequest = serde_json::from_str(
            r#"{"cmd":"capture","review_id":"E0617E4B-CF66-49AD-949E-4ABA4973C30C","viewport":"phone"}"#,
        )
        .unwrap();
        assert!(request.normalize_id());
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "cmd": "capture", "review_id": "e0617e4b-cf66-49ad-949e-4aba4973c30c",
                "viewport": "phone",
            })
        );
        for invalid in [
            r#"{"cmd":"status","review_id":"id","url":"https://example.test"}"#,
            r#"{"cmd":"capture","review_id":"id","viewport":"custom"}"#,
            r#"{"cmd":"list"}"#,
        ] {
            assert!(serde_json::from_str::<ReviewRequest>(invalid).is_err());
        }
        assert!(
            !ReviewRequest::Status {
                review_id: "../../test".into()
            }
            .normalize_id()
        );
    }

    #[test]
    fn report_wire_contract_normalizes_both_ids_and_disallows_images() {
        let review_id = "e0617e4b-cf66-49ad-949e-4aba4973c30c";
        let capture_id = "9ac56abf-1810-4105-8af1-c4ebe276fe8a";
        for (outcome, wire_outcome) in [
            (ReviewOutcome::ReadyForReview, "ready_for_review"),
            (ReviewOutcome::NeedsWork, "needs_work"),
        ] {
            let summary = "Layout reviewed.\nCheck the footer.";
            let wire = serde_json::json!({
                "cmd": "report", "review_id": review_id, "capture_id": capture_id,
                "outcome": wire_outcome, "summary": summary,
            });
            let expected = ReviewRequest::Report {
                review_id: review_id.into(),
                capture_id: capture_id.into(),
                outcome,
                summary: summary.into(),
            };
            assert_eq!(serde_json::to_value(&expected).unwrap(), wire);
            let mut input = wire;
            for key in ["review_id", "capture_id"] {
                let mut invalid = input.clone();
                invalid[key] = "../review".into();
                let mut invalid: ReviewRequest = serde_json::from_value(invalid).unwrap();
                assert!(!invalid.normalize_id());
                input[key] = input[key].as_str().unwrap().to_ascii_uppercase().into();
            }
            let mut request: ReviewRequest = serde_json::from_value(input).unwrap();
            assert!(request.normalize_id());
            assert_eq!(request, expected);
            assert!(
                ReviewResponse::success(())
                    .with_png("iVBORw0KGgo=".into())
                    .validate(request.is_capture())
                    .is_err()
            );
        }
    }

    #[test]
    fn report_rejects_invalid_summaries_and_extra_fields_on_the_wire() {
        let mut wire = serde_json::json!({
            "cmd": "report",
            "review_id": "e0617e4b-cf66-49ad-949e-4aba4973c30c",
            "capture_id": "9ac56abf-1810-4105-8af1-c4ebe276fe8a",
            "outcome": "ready_for_review",
            "summary": "é".repeat(MAX_REVIEW_SUMMARY_BYTES / 2),
        });
        assert!(serde_json::from_value::<ReviewRequest>(wire.clone()).is_ok());
        let mut extra = wire.clone();
        extra["viewport"] = "desktop".into();
        assert!(serde_json::from_value::<ReviewRequest>(extra).is_err());
        for summary in [
            String::new(),
            " \n ".into(),
            "before\tafter".into(),
            "before\rafter".into(),
            "before\u{85}after".into(),
            format!("{}x", "é".repeat(MAX_REVIEW_SUMMARY_BYTES / 2)),
        ] {
            wire["summary"] = summary.into();
            assert!(serde_json::from_value::<ReviewRequest>(wire.clone()).is_err());
        }
    }

    #[test]
    fn frame_and_serialized_evidence_limits() {
        assert_eq!(
            read_frame(&mut &b"1234\n"[..], 4).unwrap().unwrap(),
            b"1234"
        );
        assert!(read_frame(&mut &b"12345\n"[..], 4).is_err());
        assert!(read_frame(&mut &b"1234"[..], 4).is_err());
        assert!(encode_json(&"\n", 4).is_ok());
        assert!(encode_json(&"\n", 3).is_err());
        assert!(
            ReviewResponse::success("a".repeat(MAX_REVIEW_EVIDENCE_BYTES))
                .validate(false)
                .is_err()
        );
        assert!(
            ReviewResponse::success(())
                .with_png("iVBORw0KGgo=".into())
                .validate(false)
                .is_err()
        );
        assert!(
            ReviewResponse::success(())
                .with_png("iVBORw0KGgo=".into())
                .validate(true)
                .is_ok()
        );
        assert!(
            ReviewResponse::success(())
                .with_png(format!(
                    "iVBORw0KGgoA{}",
                    "A".repeat(MAX_REVIEW_IMAGE_BASE64_BYTES)
                ))
                .validate(true)
                .is_err()
        );
        let null = serde_json::to_string(&ReviewResponse::success(())).unwrap();
        let decoded: ReviewResponse = serde_json::from_str(&null).unwrap();
        assert_eq!(decoded.data, Some(Value::Null));
        assert!(decoded.validate(false).is_ok());
    }

    #[test]
    fn socket_read_uses_one_deadline_for_a_trickling_frame() {
        let (reader, writer) = UnixStream::pair().unwrap();
        let peer = std::thread::spawn(move || {
            let mut writer = &writer;
            for _ in 0..20 {
                if writer.write_all(b"x").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        });
        let error = read_socket_frame(&reader, 64, Duration::from_millis(125)).unwrap_err();
        assert!(matches!(
            error.kind(),
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
        ));
        drop(reader);
        peer.join().unwrap();
    }
}
