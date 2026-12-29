//! Hand-written parsers for what LAN devices answer the agent's discovery
//! probes with (ADR-158 §1): SSDP ([`ssdp`]) and `NetBIOS` node status
//! ([`nbstat`]). The mDNS answers go through the `mdns-sd` crate.
//!
//! Everything here reads hostile input: any device on the LAN can answer.
//! The parsers are pure (no I/O), bounds-checked, never panic, and cap
//! what they keep. They are fuzzed (`crates/huxley-agent-proto/fuzz`) and
//! property-tested.

pub mod nbstat;
pub mod ssdp;

/// The longest text kept from any answer, in characters.
pub const MAX_TEXT: usize = 512;

/// `raw` as text to keep: control characters dropped, trimmed, at most
/// [`MAX_TEXT`] characters. Empty: none.
pub(crate) fn clean(raw: &str) -> Option<String> {
    let out: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TEXT)
        .collect();
    let out = out.trim().to_owned();
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn text_is_cleaned_and_capped() {
        assert_eq!(super::clean("  a\u{1b}[2Jb \r\n").as_deref(), Some("a[2Jb"));
        assert_eq!(super::clean(" \t "), None);
        assert_eq!(
            super::clean(&"é".repeat(600)).unwrap().chars().count(),
            super::MAX_TEXT
        );
    }
}
