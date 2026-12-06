use serde::Serialize;
use url::Url;

/// Borrowed values for the four fields selected by the native response delegate.
#[derive(Default)]
pub(crate) struct SelectedHeaders<'a> {
    pub(crate) content_security_policy: Option<&'a str>,
    pub(crate) content_security_policy_report_only: Option<&'a str>,
    pub(crate) x_frame_options: Option<&'a str>,
    pub(crate) x_content_type_options: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct Diagnostics {
    pub(crate) security: Security,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Security {
    pub(crate) transport: Transport,
    /// Header presence, including an empty field value.
    pub(crate) csp_enforced_header: bool,
    pub(crate) csp_report_only_header: bool,
    pub(crate) framing: Framing,
    pub(crate) nosniff: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Transport {
    Https,
    HttpLoopback,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Framing {
    /// An enforced CSP contains the directive. Its source list is left uninterpreted.
    CspFrameAncestors,
    XFrameOptionsDeny,
    XFrameOptionsSameOrigin,
    NoObservedPolicy,
}

/// Derive observations after the native delegate accepts the original document
/// and downcasts its response to NSHTTPURLResponse. Pass the approved route URL
/// and the response's absolute URL string, with its original spelling intact.
pub(crate) fn observe(
    approved_url: &Url,
    response_url: &str,
    is_main_frame: bool,
    headers: SelectedHeaders<'_>,
) -> Option<Diagnostics> {
    if !is_main_frame || response_url != approved_url.as_str() {
        return None;
    }

    velox_core::t3::loopback_origin(&approved_url.origin().ascii_serialization())?;
    let transport = match approved_url.scheme() {
        "https" => Transport::Https,
        "http" => Transport::HttpLoopback,
        _ => return None,
    };

    let framing = if headers
        .content_security_policy
        .is_some_and(has_frame_ancestors)
    {
        Framing::CspFrameAncestors
    } else if header_is(headers.x_frame_options, "deny") {
        Framing::XFrameOptionsDeny
    } else if header_is(headers.x_frame_options, "sameorigin") {
        Framing::XFrameOptionsSameOrigin
    } else {
        Framing::NoObservedPolicy
    };

    Some(Diagnostics {
        security: Security {
            transport,
            csp_enforced_header: headers.content_security_policy.is_some(),
            csp_report_only_header: headers.content_security_policy_report_only.is_some(),
            framing,
            nosniff: header_is(headers.x_content_type_options, "nosniff"),
        },
    })
}

fn has_frame_ancestors(value: &str) -> bool {
    value.split([',', ';']).any(|directive| {
        directive
            .split_ascii_whitespace()
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case("frame-ancestors"))
    })
}

fn header_is(value: Option<&str>, expected: &str) -> bool {
    value.is_some_and(|value| {
        value
            .trim_matches([' ', '\t'])
            .eq_ignore_ascii_case(expected)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ROUTE: &str = "http://localhost:5173/review";

    fn security(headers: SelectedHeaders<'_>) -> Security {
        observe(&Url::parse(ROUTE).unwrap(), ROUTE, true, headers)
            .unwrap()
            .security
    }

    #[test]
    fn accepts_only_the_exact_approved_loopback_main_document() {
        let approved = Url::parse(ROUTE).unwrap();
        assert!(observe(&approved, ROUTE, false, SelectedHeaders::default()).is_none());
        for response in [
            "http://localhost:5173/other",
            "http://LOCALHOST:5173/review",
            "http://localhost:5173/%72eview",
            "http://localhost:5173/review?changed",
            "http://localhost:5173/review#changed",
            "http://127.0.0.1:5173/review",
        ] {
            assert!(observe(&approved, response, true, SelectedHeaders::default()).is_none());
        }
        for unapproved_origin in ["http://192.168.1.1/review", "https://example.test/review"] {
            let url = Url::parse(unapproved_origin).unwrap();
            assert!(observe(&url, unapproved_origin, true, SelectedHeaders::default()).is_none());
        }
    }

    #[test]
    fn distinguishes_https_from_http_loopback() {
        let raw = "https://[::1]:8443/review";
        let observed = observe(
            &Url::parse(raw).unwrap(),
            raw,
            true,
            SelectedHeaders::default(),
        );
        assert_eq!(observed.unwrap().security.transport, Transport::Https);
        assert_eq!(
            security(SelectedHeaders::default()).transport,
            Transport::HttpLoopback
        );
    }

    #[test]
    fn prefers_an_exact_csp_directive_name_in_any_enforced_policy() {
        let observed = security(SelectedHeaders {
            content_security_policy: Some(
                "default-src 'self', img-src 'self'; \tFrAmE-AnCeStOrS\t'none'",
            ),
            content_security_policy_report_only: Some("frame-ancestors 'self'"),
            x_frame_options: Some("DENY"),
            ..SelectedHeaders::default()
        });
        assert!(observed.csp_enforced_header);
        assert!(observed.csp_report_only_header);
        assert_eq!(observed.framing, Framing::CspFrameAncestors);
    }

    #[test]
    fn falls_back_to_a_recognized_frame_option() {
        for (value, expected) in [
            (" \tDeNy ", Framing::XFrameOptionsDeny),
            ("\tSameOrigin", Framing::XFrameOptionsSameOrigin),
            ("ALLOW-FROM https://example.test", Framing::NoObservedPolicy),
            ("DENY, SAMEORIGIN", Framing::NoObservedPolicy),
            ("", Framing::NoObservedPolicy),
        ] {
            let observed = security(SelectedHeaders {
                content_security_policy: Some(
                    "default-src frame-ancestors; frame-ancestors-extra 'none'",
                ),
                content_security_policy_report_only: Some("frame-ancestors 'none'"),
                x_frame_options: Some(value),
                ..SelectedHeaders::default()
            });
            assert_eq!(observed.framing, expected);
        }
    }

    #[test]
    fn requires_a_single_exact_nosniff_token() {
        for value in ["nosniff", " \tNoSniFF\t "] {
            assert!(
                security(SelectedHeaders {
                    x_content_type_options: Some(value),
                    ..SelectedHeaders::default()
                })
                .nosniff
            );
        }
        for value in [
            "",
            "not-nosniff",
            "nosniff, nosniff",
            "nosniff;",
            "\nNOSNIFF",
        ] {
            assert!(
                !security(SelectedHeaders {
                    x_content_type_options: Some(value),
                    ..SelectedHeaders::default()
                })
                .nosniff
            );
        }
    }

    #[test]
    fn reports_missing_headers_and_serializes_only_derived_observations() {
        let missing = security(SelectedHeaders::default());
        assert!(!missing.csp_enforced_header);
        assert!(!missing.csp_report_only_header);
        assert_eq!(missing.framing, Framing::NoObservedPolicy);
        assert!(!missing.nosniff);

        let report_only = security(SelectedHeaders {
            content_security_policy_report_only: Some("frame-ancestors https://private.test"),
            ..SelectedHeaders::default()
        });
        assert!(!report_only.csp_enforced_header);
        assert!(report_only.csp_report_only_header);
        assert_eq!(report_only.framing, Framing::NoObservedPolicy);

        let empty_enforced = security(SelectedHeaders {
            content_security_policy: Some(""),
            ..SelectedHeaders::default()
        });
        assert!(empty_enforced.csp_enforced_header);
        assert_eq!(empty_enforced.framing, Framing::NoObservedPolicy);

        assert_eq!(
            serde_json::to_value(Diagnostics {
                security: report_only,
            })
            .unwrap(),
            json!({
                "security": {
                    "transport": "httpLoopback",
                    "cspEnforcedHeader": false,
                    "cspReportOnlyHeader": true,
                    "framing": "noObservedPolicy",
                    "nosniff": false
                }
            })
        );
    }
}
