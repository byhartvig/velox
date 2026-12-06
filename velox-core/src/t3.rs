use url::{Host, Url};

pub const HOSTED_ORIGIN: &str = "https://app.t3.codes";

#[derive(Debug, PartialEq, Eq)]
pub struct ThreadLink {
    pub url: Url,
    pub environment_id: String,
    pub thread_id: String,
}

fn clean_url(raw: &str) -> Option<Url> {
    if raw.len() > 2048
        || raw.contains(|c: char| {
            c.is_whitespace() || c.is_control() || matches!(c, '\\' | '?' | '#')
        })
    {
        return None;
    }
    let (_, rest) = raw.split_once("://")?;
    let authority = rest.split('/').next()?;
    let url = Url::parse(raw).ok()?;
    if authority.contains('@') || !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    // Require canonical origin spelling, and reject URL parser path normalization.
    (raw == format!("{}{}", url.origin().ascii_serialization(), url.path())
        || raw == url.origin().ascii_serialization())
    .then_some(url)
}

pub fn loopback_origin(raw: &str) -> Option<String> {
    let url = clean_url(raw)?;
    let local = match url.host()? {
        Host::Domain(host) => host == "localhost",
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
    };
    (local && url.path() == "/" && url.port_or_known_default()? != 0)
        .then(|| url.origin().ascii_serialization())
}

impl ThreadLink {
    /// The web client uses the two encoded route parameters directly for both
    /// hosted share links and local thread aliases.
    pub fn web_url(&self) -> Url {
        let mut url = self.url.clone();
        if let Some(ids) = self.url.path().strip_prefix("/threads/")
            && ids.contains('/')
        {
            url.set_path(&format!("/{ids}"));
        }
        url
    }

    pub fn parse(raw: &str, loopback_origins: &[String]) -> Option<Self> {
        let url = clean_url(raw)?;
        let origin = url.origin().ascii_serialization();
        let hosted = origin == HOSTED_ORIGIN;
        if !hosted && !(loopback_origin(&origin).is_some() && loopback_origins.contains(&origin)) {
            return None;
        }
        let mut path = url.path_segments()?;
        let (environment, thread) = match (path.next(), path.next(), path.next(), path.next()) {
            (Some("threads"), Some(environment), Some(thread), None) => (environment, thread),
            (Some(environment), Some(thread), None, None) if !hosted => (environment, thread),
            _ => return None,
        };
        let environment_id = thread_segment(environment)?;
        // Aliases also become direct paths, where T3 Code reserves these prefixes.
        if ["draft", "settings", "projects"]
            .iter()
            .any(|prefix| environment_id.eq_ignore_ascii_case(prefix))
        {
            return None;
        }
        let thread_id = thread_segment(thread)?;
        Some(Self {
            url,
            environment_id,
            thread_id,
        })
    }
}

fn thread_segment(segment: &str) -> Option<String> {
    fn hex(byte: u8) -> Option<u8> {
        (byte as char).to_digit(16).map(|value| value as u8)
    }

    let mut bytes = segment.bytes();
    let mut decoded = Vec::new();
    while let Some(byte) = bytes.next() {
        decoded.push(match byte {
            b'%' => (hex(bytes.next()?)? << 4) | hex(bytes.next()?)?,
            b if b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'-' | b'_' | b'.' | b'~' | b'!' | b'*' | b'\'' | b'(' | b')'
                ) =>
            {
                b
            }
            _ => return None,
        });
    }
    let decoded = String::from_utf8(decoded).ok()?;
    (!decoded.is_empty()
        && decoded.len() <= 256
        && !matches!(decoded.as_str(), "." | "..")
        && !decoded.contains(|c: char| {
            c.is_control() || c.is_whitespace() || matches!(c, '/' | '\\' | '?' | '#')
        }))
    .then_some(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_accepts_explicit_safe_thread_links() {
        let canonical = "https://app.t3.codes/threads/env-1/thread%2E1";
        let link = ThreadLink::parse(canonical, &[]).unwrap();
        assert_eq!(link.url.as_str(), canonical);
        assert_eq!(
            link.web_url().as_str(),
            "https://app.t3.codes/env-1/thread%2E1"
        );
        assert_eq!(link.environment_id, "env-1");
        assert_eq!(link.thread_id, "thread.1");
        for bad in [
            "https://app.t3.codes/env/thread",
            "https://app.t3.codes/threads/env/thread?token=secret",
            "https://app.t3.codes/threads/env/thread#secret",
            "https://app.t3.codes/threads/env/thread?",
            "https://user@app.t3.codes/threads/env/thread",
            "https://@app.t3.codes/threads/env/thread",
            "https://app.t3.codes.evil.test/threads/env/thread",
            "https://app.t3.codes:444/threads/env/thread",
            "https://app.t3.codes/skip/../threads/env/thread",
            "https://app.t3.codes/threads/env/%2Fthread",
            "https://app.t3.codes/threads/env/%",
            "https://app.t3.codes/threads/env/thread/",
        ] {
            assert!(ThreadLink::parse(bad, &[]).is_none(), "{bad}");
        }
    }

    #[test]
    fn rejects_reserved_environment_segments_in_direct_and_alias_links() {
        let origin = "http://127.0.0.1:7500";
        let origins = [origin.to_owned()];
        for path in [
            "draft/draft-id",
            "%64raft/draft-id",
            "DrAfT/draft-id",
            "settings/general",
            "%73ettings/general",
            "SeTTings/general",
            "projects/project-key",
            "%70rojects/project-key",
            "ProJects/project-key",
        ] {
            for url in [
                format!("{origin}/{path}"),
                format!("{origin}/threads/{path}"),
                format!("{HOSTED_ORIGIN}/threads/{path}"),
            ] {
                assert!(ThreadLink::parse(&url, &origins).is_none(), "{url}");
            }
        }
    }

    #[test]
    fn loopback_web_url_normalizes_aliases_and_preserves_direct_paths() {
        let origin = "http://127.0.0.1:7500";
        let origins = [origin.to_owned()];
        for (encoded_environment, environment_id) in [
            ("%65nv", "env"),
            ("threads", "threads"),
            ("linked", "linked"),
        ] {
            let direct = format!("{origin}/{encoded_environment}/thread%2e1");
            let alias = format!("{origin}/threads/{encoded_environment}/thread%2e1");
            for raw in [&direct, &alias] {
                let link = ThreadLink::parse(raw, &origins).unwrap();
                assert_eq!(link.url.as_str(), raw);
                assert_eq!(link.environment_id, environment_id);
                assert_eq!(link.thread_id, "thread.1");
                assert_eq!(link.web_url().as_str(), direct);
            }
        }
    }

    #[test]
    fn loopback_requires_the_configured_exact_origin() {
        let origin = loopback_origin("http://[::1]:7500/").unwrap();
        let link = "http://[::1]:7500/env/Thread";
        assert!(ThreadLink::parse(link, &[]).is_none());
        assert_eq!(
            ThreadLink::parse(link, &[origin]).unwrap().thread_id,
            "Thread"
        );
        let origins = [loopback_origin("http://127.0.0.1:7500").unwrap()];
        assert!(ThreadLink::parse("http://127.0.0.1:7500/threads/env/thread", &origins).is_some());
        assert!(ThreadLink::parse("http://127.0.0.1:7501/env/thread", &origins).is_none());
        assert!(ThreadLink::parse("http://localhost:7500/env/thread", &origins).is_none());
        for bad in [
            "http://localhost.evil.test:7500",
            "http://127.1:7500",
            "http://localhost:0",
            "http://localhost:7500/pair",
            "http://localhost:7500#code",
        ] {
            assert!(loopback_origin(bad).is_none(), "{bad}");
        }
    }
}
