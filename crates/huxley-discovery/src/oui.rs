//! MAC address vendors, from the IEEE registry's MA-L, MA-M and MA-S
//! listings (`data/oui.tsv.gz`, made by `scripts/update-oui.py`; refresh
//! it with `just oui-update`). Server-side only: agents send MACs, never
//! vendor names. Wireshark's `manuf` is GPL-2.0, so it isn't used.

use std::collections::HashMap;
use std::io::Read;
use std::sync::LazyLock;

use huxley_agent_proto::discovery::Mac;

static DATA: &[u8] = include_bytes!("../data/oui.tsv.gz");

/// Prefix (6, 7 or 9 uppercase hex digits) → organization.
static TABLE: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    let mut text = String::new();
    // The table is part of the build: a broken one fails every test.
    if flate2::read::GzDecoder::new(DATA)
        .read_to_string(&mut text)
        .is_err()
    {
        return HashMap::new();
    }
    text.lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
});

/// The registry's placeholder for blocks it splits into MA-M and MA-S.
const REGISTRY: &str = "IEEE Registration Authority";

/// Who made a MAC: the longest registered prefix's organization. None for
/// randomised (locally administered) MACs and unregistered prefixes.
pub fn vendor(mac: Mac) -> Option<&'static str> {
    if !mac.is_universal() {
        return None;
    }
    let hex = mac.hex();
    [9, 7, 6]
        .into_iter()
        .filter_map(|n| TABLE.get(&hex[..n]))
        .map(String::as_str)
        .find(|v| *v != REGISTRY)
}

/// How many assignments the table has.
pub fn len() -> usize {
    TABLE.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mac(s: &str) -> Mac {
        s.parse().unwrap()
    }

    #[test]
    fn vendors_come_from_the_longest_prefix() {
        assert!(len() > 30_000, "{}", len());
        assert_eq!(vendor(mac("00:00:0c:12:34:56")), Some("Cisco Systems, Inc"));
        // An MA-S block: the 36-bit assignment names the vendor, not the
        // registry that holds the 24-bit block.
        let small = vendor(mac("70:b3:d5:00:10:00")).unwrap();
        assert_ne!(small, REGISTRY);
        // Randomised MACs have no vendor.
        assert_eq!(vendor(mac("02:00:0c:12:34:56")), None);
    }
}
