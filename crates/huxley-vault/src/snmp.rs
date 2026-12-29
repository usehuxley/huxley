//! SNMP credentials (ADR-158 §5): vault items of kind `snmp`, which
//! network discovery sends, sealed, to a collector's scan process.
//!
//! - v2c: a community.
//! - v3: a user (the item's username), a security level, an
//!   authentication protocol and key, a privacy protocol and key, and an
//!   optional context. SHA-1 and the SHA-2 family authenticate; AES
//!   encrypts. MD5 and DES aren't offered.
//!
//! The settings ([`Settings`]) aren't secret and are shown with the item.
//! The community or the keys are its sealed secret, as JSON ([`Secret`]),
//! and come out only through a reveal.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{VaultError, VaultResult};

/// SNMP versions.
pub const VERSIONS: &[&str] = &["v2c", "v3"];
/// v3 security levels (RFC 3414).
pub const LEVELS: &[&str] = &["noAuthNoPriv", "authNoPriv", "authPriv"];
/// v3 authentication protocols (RFC 3414, RFC 7860).
pub const AUTH_PROTOCOLS: &[&str] = &["sha1", "sha224", "sha256", "sha384", "sha512"];
/// v3 privacy protocols (RFC 3826 and the AES-192/256 extension).
pub const PRIV_PROTOCOLS: &[&str] = &["aes128", "aes192", "aes256"];

/// A v3 key's shortest length (RFC 3414 §11.2).
const MIN_KEY: usize = 8;
const MAX_KEY: usize = 128;
const MAX_COMMUNITY: usize = 128;
/// usmUserName and contextName are 1 to 32 octets.
const MAX_NAME: usize = 32;

/// An `snmp` item's settings: none of them secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = VaultSnmpSettings)]
pub struct Settings {
    /// `v2c` or `v3`.
    pub version: String,
    /// v3: `noAuthNoPriv`, `authNoPriv` or `authPriv`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security_level: Option<String>,
    /// v3 with authentication: `sha1`, `sha224`, `sha256`, `sha384` or
    /// `sha512`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_protocol: Option<String>,
    /// v3 with privacy: `aes128`, `aes192` or `aes256`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priv_protocol: Option<String>,
    /// v3: the context name, if the device needs one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
}

impl Settings {
    pub fn is_v3(&self) -> bool {
        self.version == "v3"
    }

    /// The v3 level (`noAuthNoPriv` for v2c, which has none).
    pub fn level(&self) -> &str {
        self.security_level.as_deref().unwrap_or("noAuthNoPriv")
    }

    pub fn needs_auth(&self) -> bool {
        self.is_v3() && self.level() != "noAuthNoPriv"
    }

    pub fn needs_priv(&self) -> bool {
        self.is_v3() && self.level() == "authPriv"
    }
}

/// The secret part of an `snmp` item, sealed as JSON.
#[derive(Default, Clone, PartialEq, Eq, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Secret {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub community: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priv_key: Option<String>,
}

/// Never the values, so a stray `{:?}` can't log them.
impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Secret")
            .field("community", &self.community.as_ref().map(|_| "…"))
            .field("auth_key", &self.auth_key.as_ref().map(|_| "…"))
            .field("priv_key", &self.priv_key.as_ref().map(|_| "…"))
            .finish()
    }
}

impl Secret {
    /// Parses an `snmp` item's revealed secret.
    ///
    /// # Errors
    /// It isn't one.
    pub fn parse(text: &str) -> VaultResult<Self> {
        serde_json::from_str(text)
            .map_err(|_| VaultError::invalid("secret", "isn't an SNMP credential"))
    }

    fn is_empty(&self) -> bool {
        self.community.is_none() && self.auth_key.is_none() && self.priv_key.is_none()
    }

    fn to_json(&self) -> Zeroizing<String> {
        Zeroizing::new(serde_json::to_string(self).unwrap_or_default())
    }
}

/// An `snmp` item's settings and, optionally, its community or keys, as
/// given to create or change it.
#[derive(Clone, Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schema(as = VaultSnmpInput)]
pub struct SnmpInput {
    /// `v2c` or `v3`.
    pub version: String,
    /// v3: `noAuthNoPriv`, `authNoPriv` or `authPriv` (default).
    #[serde(default)]
    pub security_level: Option<String>,
    /// v3 with authentication (default `sha256`).
    #[serde(default)]
    pub auth_protocol: Option<String>,
    /// v3 with privacy (default `aes128`).
    #[serde(default)]
    pub priv_protocol: Option<String>,
    #[serde(default)]
    pub context: Option<String>,
    /// v2c: the community. Stored encrypted.
    #[serde(default)]
    pub community: Option<String>,
    /// v3: the authentication key (at least 8 characters). Stored encrypted.
    #[serde(default)]
    pub auth_key: Option<String>,
    /// v3: the privacy key (at least 8 characters). Stored encrypted.
    #[serde(default)]
    pub priv_key: Option<String>,
}

impl std::fmt::Debug for SnmpInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SnmpInput")
            .field("version", &self.version)
            .field("security_level", &self.security_level)
            .field("auth_protocol", &self.auth_protocol)
            .field("priv_protocol", &self.priv_protocol)
            .field("context", &self.context)
            .finish_non_exhaustive()
    }
}

fn one_of(
    field: &str,
    value: Option<&str>,
    allowed: &[&str],
    default: &str,
) -> VaultResult<String> {
    let value = value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or(default);
    allowed
        .iter()
        .find(|a| **a == value)
        .map(|a| (*a).to_owned())
        .ok_or_else(|| VaultError::invalid(field, allowed.join(", ")))
}

fn printable(field: &str, value: &str, min: usize, max: usize) -> VaultResult<()> {
    let n = value.chars().count();
    if n < min || n > max {
        return Err(VaultError::invalid(
            field,
            format!("{min} to {max} characters"),
        ));
    }
    if value.chars().any(char::is_control) {
        return Err(VaultError::invalid(field, "contains control characters"));
    }
    Ok(())
}

/// A secret value as given: empty is none (spaces may matter).
fn given(value: Option<&String>) -> Option<String> {
    value.filter(|v| !v.is_empty()).cloned()
}

/// Checks the settings an input gives (and the v3 user name).
///
/// # Errors
/// What's wrong with them.
pub fn settings(input: &SnmpInput, username: &str) -> VaultResult<Settings> {
    let version = one_of("snmp/version", Some(&input.version), VERSIONS, "")?;
    if version == "v2c" {
        return Ok(Settings {
            version,
            security_level: None,
            auth_protocol: None,
            priv_protocol: None,
            context: None,
        });
    }
    printable("username", username, 1, MAX_NAME)
        .map_err(|_| VaultError::invalid("username", "the SNMPv3 user: 1 to 32 characters"))?;
    let level = one_of(
        "snmp/securityLevel",
        input.security_level.as_deref(),
        LEVELS,
        "authPriv",
    )?;
    let auth = (level != "noAuthNoPriv")
        .then(|| {
            one_of(
                "snmp/authProtocol",
                input.auth_protocol.as_deref(),
                AUTH_PROTOCOLS,
                "sha256",
            )
        })
        .transpose()?;
    let privacy = (level == "authPriv")
        .then(|| {
            one_of(
                "snmp/privProtocol",
                input.priv_protocol.as_deref(),
                PRIV_PROTOCOLS,
                "aes128",
            )
        })
        .transpose()?;
    let context = input
        .context
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(|c| printable("snmp/context", c, 1, MAX_NAME).map(|()| c.to_owned()))
        .transpose()?;
    Ok(Settings {
        version,
        security_level: Some(level),
        auth_protocol: auth,
        priv_protocol: privacy,
        context,
    })
}

/// The secret an input gives for `settings`: none when it gives nothing
/// (keep the current one), otherwise everything the settings need. A
/// plain `secret` is a v2c community (a client's answer to a secret
/// request can fill one).
///
/// # Errors
/// Something missing, too short, or that the settings don't use.
pub fn secret(
    settings: &Settings,
    input: Option<&SnmpInput>,
    plain: Option<&str>,
) -> VaultResult<Option<Zeroizing<String>>> {
    let mut s = Secret {
        community: input.and_then(|i| given(i.community.as_ref())),
        auth_key: input.and_then(|i| given(i.auth_key.as_ref())),
        priv_key: input.and_then(|i| given(i.priv_key.as_ref())),
    };
    if let Some(plain) = plain.filter(|p| !p.is_empty()) {
        if settings.is_v3() || s.community.is_some() {
            return Err(VaultError::invalid(
                "secret",
                "an SNMP item's community or keys go in snmp",
            ));
        }
        s.community = Some(plain.to_owned());
    }
    if s.is_empty() {
        return Ok(None);
    }
    if settings.is_v3() {
        if s.community.is_some() {
            return Err(VaultError::invalid(
                "snmp/community",
                "SNMPv3 has no community",
            ));
        }
        match (&s.auth_key, settings.needs_auth()) {
            (Some(k), true) => printable("snmp/authKey", k, MIN_KEY, MAX_KEY)?,
            (None, true) => {
                return Err(VaultError::invalid(
                    "snmp/authKey",
                    "this security level needs an authentication key",
                ));
            }
            (Some(_), false) => {
                return Err(VaultError::invalid(
                    "snmp/authKey",
                    "noAuthNoPriv has no authentication key",
                ));
            }
            (None, false) => {}
        }
        match (&s.priv_key, settings.needs_priv()) {
            (Some(k), true) => printable("snmp/privKey", k, MIN_KEY, MAX_KEY)?,
            (None, true) => {
                return Err(VaultError::invalid(
                    "snmp/privKey",
                    "authPriv needs a privacy key",
                ));
            }
            (Some(_), false) => {
                return Err(VaultError::invalid(
                    "snmp/privKey",
                    "only authPriv has a privacy key",
                ));
            }
            (None, false) => {}
        }
    } else {
        if s.auth_key.is_some() || s.priv_key.is_some() {
            return Err(VaultError::invalid(
                "snmp/authKey",
                "SNMP v2c has a community, not keys",
            ));
        }
        if let Some(c) = &s.community {
            printable("snmp/community", c, 1, MAX_COMMUNITY)?;
        }
    }
    Ok(Some(s.to_json()))
}

/// Whether a kept secret still fits new settings: the same version and
/// level need the same parts.
pub fn same_shape(before: &Settings, after: &Settings) -> bool {
    before.version == after.version && before.level() == after.level()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v3(level: &str) -> SnmpInput {
        SnmpInput {
            version: "v3".into(),
            security_level: Some(level.into()),
            ..SnmpInput::default()
        }
    }

    #[test]
    fn settings_are_checked_with_defaults() {
        let v2 = settings(
            &SnmpInput {
                version: "v2c".into(),
                auth_protocol: Some("sha1".into()),
                ..SnmpInput::default()
            },
            "",
        )
        .unwrap();
        assert_eq!(v2.version, "v2c");
        assert!(v2.auth_protocol.is_none(), "v2c keeps no v3 settings");
        let s = settings(
            &SnmpInput {
                version: "v3".into(),
                ..SnmpInput::default()
            },
            "monitor",
        )
        .unwrap();
        assert_eq!(s.level(), "authPriv");
        assert_eq!(s.auth_protocol.as_deref(), Some("sha256"));
        assert_eq!(s.priv_protocol.as_deref(), Some("aes128"));
        let s = settings(&v3("authNoPriv"), "monitor").unwrap();
        assert!(s.priv_protocol.is_none());
        for (bad, user) in [
            (
                SnmpInput {
                    version: "v1".into(),
                    ..SnmpInput::default()
                },
                "u",
            ),
            (v3("authPriv"), ""),
            (v3("authPriv"), "a-very-long-user-name-of-more-than-32"),
            (v3("everything"), "u"),
            (
                SnmpInput {
                    auth_protocol: Some("md5".into()),
                    ..v3("authPriv")
                },
                "u",
            ),
            (
                SnmpInput {
                    priv_protocol: Some("des".into()),
                    ..v3("authPriv")
                },
                "u",
            ),
        ] {
            assert!(settings(&bad, user).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn secrets_must_fit_the_settings() {
        let v2 = settings(
            &SnmpInput {
                version: "v2c".into(),
                ..SnmpInput::default()
            },
            "",
        )
        .unwrap();
        let community = SnmpInput {
            community: Some("s3cret".into()),
            ..SnmpInput::default()
        };
        let json = secret(&v2, Some(&community), None).unwrap().unwrap();
        assert_eq!(
            Secret::parse(&json).unwrap().community.as_deref(),
            Some("s3cret")
        );
        // A plain secret is a v2c community.
        let json = secret(&v2, None, Some("public2")).unwrap().unwrap();
        assert_eq!(
            Secret::parse(&json).unwrap().community.as_deref(),
            Some("public2")
        );
        assert!(
            secret(&v2, None, None).unwrap().is_none(),
            "nothing given: keep"
        );

        let priv_ = settings(&v3("authPriv"), "monitor").unwrap();
        let keys = SnmpInput {
            auth_key: Some("authpass1".into()),
            priv_key: Some("privpass1".into()),
            ..SnmpInput::default()
        };
        let json = secret(&priv_, Some(&keys), None).unwrap().unwrap();
        let parsed = Secret::parse(&json).unwrap();
        assert_eq!(parsed.priv_key.as_deref(), Some("privpass1"));
        assert!(
            !format!("{parsed:?}").contains("privpass1"),
            "never in Debug"
        );

        let auth = settings(&v3("authNoPriv"), "monitor").unwrap();
        for (s, input, plain) in [
            (
                &priv_,
                SnmpInput {
                    auth_key: Some("authpass1".into()),
                    ..SnmpInput::default()
                },
                None,
            ),
            (
                &priv_,
                SnmpInput {
                    auth_key: Some("short".into()),
                    priv_key: Some("privpass1".into()),
                    ..SnmpInput::default()
                },
                None,
            ),
            (&auth, keys.clone(), None),
            (&priv_, SnmpInput::default(), Some("a community")),
            (&v2, keys.clone(), None),
            (
                &v2,
                SnmpInput {
                    community: Some("bad\u{7}".into()),
                    ..SnmpInput::default()
                },
                None,
            ),
        ] {
            assert!(secret(s, Some(&input), plain).is_err(), "{s:?} {input:?}");
        }
    }

    #[test]
    fn a_kept_secret_must_still_fit() {
        let a = settings(&v3("authPriv"), "u").unwrap();
        let b = settings(
            &SnmpInput {
                auth_protocol: Some("sha512".into()),
                ..v3("authPriv")
            },
            "u",
        )
        .unwrap();
        assert!(same_shape(&a, &b), "a new protocol keeps the keys");
        let c = settings(&v3("authNoPriv"), "u").unwrap();
        assert!(!same_shape(&a, &c));
    }
}
