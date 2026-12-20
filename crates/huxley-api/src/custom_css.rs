//! Operator custom CSS (docs/theming.md): one stylesheet for the staff app
//! and one for the client portal, set only in the server's configuration
//! (`[ui]`, `HUXLEY_UI__*`). Read once at startup, size-capped, and served
//! here for the web apps to pass on from their own origin, after the theme.
//! There's no UI or API to change them.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

use crate::AppState;

/// The largest custom stylesheet accepted.
pub const MAX_CUSTOM_CSS_BYTES: u64 = 256 * 1024;

/// The look of the web apps beyond organization themes (`[ui]` in
/// `huxley.toml`, or `HUXLEY_UI__*`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    /// A CSS file the staff app loads after its theme. Unsupported: class
    /// names and page structure change between releases.
    pub staff_custom_css: Option<PathBuf>,
    /// A CSS file the client portal loads after its theme.
    pub portal_custom_css: Option<PathBuf>,
}

/// A loaded stylesheet.
#[derive(Debug, Clone)]
pub struct CssFile {
    pub css: Arc<str>,
    /// A fingerprint of the content (its `ETag`, and the web apps'
    /// cache-busting version).
    pub version: String,
}

/// The custom stylesheets the server was started with.
#[derive(Debug, Clone, Default)]
pub struct CustomCss {
    pub staff: Option<CssFile>,
    pub portal: Option<CssFile>,
}

impl CustomCss {
    /// Reads the configured files. A missing, unreadable, oversized or
    /// non-UTF-8 file is an error, so a typo stops the server rather than
    /// quietly dropping the operator's styles.
    pub fn load(config: &UiConfig) -> Result<Self, String> {
        Ok(Self {
            staff: config.staff_custom_css.as_deref().map(read).transpose()?,
            portal: config.portal_custom_css.as_deref().map(read).transpose()?,
        })
    }
}

fn read(path: &Path) -> Result<CssFile, String> {
    let shown = path.display();
    let size = std::fs::metadata(path)
        .map_err(|e| format!("custom CSS {shown}: {e}"))?
        .len();
    if size > MAX_CUSTOM_CSS_BYTES {
        return Err(format!(
            "custom CSS {shown} is {size} bytes; the most is {MAX_CUSTOM_CSS_BYTES}"
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("custom CSS {shown}: {e}"))?;
    let css = String::from_utf8(bytes).map_err(|_| format!("custom CSS {shown} isn't UTF-8"))?;
    let digest = Sha256::digest(css.as_bytes());
    let version = digest[..6].iter().fold(String::new(), |mut out, b| {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
        out
    });
    Ok(CssFile {
        css: css.into(),
        version,
    })
}

fn serve(file: Option<&CssFile>, headers: &HeaderMap) -> Response {
    let Some(file) = file else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let etag = format!("\"{}\"", file.version);
    let cache = [
        (header::ETAG, etag.clone()),
        (header::CACHE_CONTROL, "public, max-age=60".to_owned()),
    ];
    if headers
        .get(header::IF_NONE_MATCH)
        .is_some_and(|v| v.as_bytes() == etag.as_bytes())
    {
        return (StatusCode::NOT_MODIFIED, cache).into_response();
    }
    (
        cache,
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        file.css.to_string(),
    )
        .into_response()
}

/// The staff app's custom stylesheet, as the operator configured it (404
/// without one). No session needed: the sign-in page uses it too.
#[utoipa::path(get, path = "/api/v1/auth/custom.css", tag = "auth",
    responses((status = 200, description = "The stylesheet", content_type = "text/css", body = String),
        (status = 304, description = "Unchanged"),
        (status = 404, description = "None configured")))]
pub async fn staff_custom_css(State(state): State<AppState>, headers: HeaderMap) -> Response {
    serve(state.custom_css.staff.as_ref(), &headers)
}

/// The client portal's custom stylesheet, as the operator configured it
/// (404 without one).
#[utoipa::path(get, path = "/api/portal/v1/custom.css", tag = "portal",
    responses((status = 200, description = "The stylesheet", content_type = "text/css", body = String),
        (status = 304, description = "Unchanged"),
        (status = 404, description = "None configured")))]
pub async fn portal_custom_css(State(state): State<AppState>, headers: HeaderMap) -> Response {
    serve(state.custom_css.portal.as_ref(), &headers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_read_and_capped() {
        let dir = std::env::temp_dir().join(format!("huxley-css-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let staff = dir.join("staff.css");
        std::fs::write(&staff, ".rail { letter-spacing: 0.02em; }\n").unwrap();
        let loaded = CustomCss::load(&UiConfig {
            staff_custom_css: Some(staff.clone()),
            portal_custom_css: None,
        })
        .unwrap();
        let file = loaded.staff.unwrap();
        assert_eq!(&*file.css, ".rail { letter-spacing: 0.02em; }\n");
        assert_eq!(file.version.len(), 12);
        assert!(loaded.portal.is_none());

        let big = dir.join("big.css");
        std::fs::write(&big, "a".repeat(300 * 1024)).unwrap();
        let err = CustomCss::load(&UiConfig {
            portal_custom_css: Some(big),
            ..UiConfig::default()
        })
        .unwrap_err();
        assert!(err.contains("the most is 262144"), "{err}");
        let err = CustomCss::load(&UiConfig {
            staff_custom_css: Some(dir.join("missing.css")),
            ..UiConfig::default()
        })
        .unwrap_err();
        assert!(err.contains("missing.css"), "{err}");
        let latin1 = dir.join("latin1.css");
        std::fs::write(&latin1, [0x2f, 0x2a, 0xe9, 0x2a, 0x2f]).unwrap();
        assert!(
            CustomCss::load(&UiConfig {
                staff_custom_css: Some(latin1),
                ..UiConfig::default()
            })
            .unwrap_err()
            .contains("UTF-8")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
