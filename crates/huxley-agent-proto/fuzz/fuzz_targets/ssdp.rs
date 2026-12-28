//! SSDP answers, `LOCATION` URLs, HTTP bodies and device descriptions from
//! anyone on the LAN: never a panic, and what's kept stays capped.
#![no_main]

use huxley_agent_proto::lan::{MAX_TEXT, ssdp};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Some(a) = ssdp::parse_response(data) {
        for v in [&a.st, &a.usn, &a.server, &a.location].into_iter().flatten() {
            assert!(v.chars().count() <= MAX_TEXT);
            assert!(!v.chars().any(char::is_control));
        }
        if let Some(l) = a.location.as_deref().and_then(ssdp::location) {
            assert!(l.path.starts_with('/'));
            assert!(!ssdp::get_request(&l).contains("\r\n\r\n\r\n"));
        }
    }
    if let Some(body) = ssdp::http_body(data) {
        assert!(body.len() <= ssdp::MAX_DESCRIPTION);
    }
    if let Ok(d) = ssdp::parse_description(data) {
        for v in [&d.friendly_name, &d.manufacturer, &d.model_name, &d.device_type]
            .into_iter()
            .flatten()
        {
            assert!(v.chars().count() <= MAX_TEXT);
        }
    }
});
