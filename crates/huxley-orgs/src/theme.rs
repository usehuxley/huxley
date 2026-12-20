//! Colour themes (docs/theming.md): which of the UI's design tokens an
//! organization may override, how a theme is validated, and the CSS built
//! from it.
//!
//! A theme is a small JSON document:
//!
//! ```json
//! { "light": { "accent": "#0b7285" }, "dark": { "accent": "#4dabf7" },
//!   "font": "inter", "radius": "large" }
//! ```
//!
//! Every key must be on the allowlist ([`ThemeToken`]) and every value must
//! parse as a colour; nothing else is accepted. The CSS is then written from
//! the *parsed* values, never from the text that was sent, so a value can't
//! close a rule, import a URL or reach another property.
//!
//! The token list is a supported interface: renaming or removing a token
//! needs a migration of stored themes.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// The largest theme accepted, as JSON text.
pub const MAX_THEME_CHARS: usize = 16 * 1024;

macro_rules! tokens {
    ($( $variant:ident = $name:literal, $group:literal; )*) => {
        /// A design token a theme may set (`--hx-<name>` in
        /// `packages/ui/src/styles/theme.css`), for light and dark mode
        /// separately.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema)]
        #[serde(rename_all = "kebab-case")]
        pub enum ThemeToken {
            $( $variant, )*
        }

        impl ThemeToken {
            /// Every token, in display order.
            pub const ALL: &[ThemeToken] = &[$( ThemeToken::$variant, )*];

            /// The name in a theme document (`fg-muted`).
            #[must_use]
            pub fn name(self) -> &'static str {
                match self { $( ThemeToken::$variant => $name, )* }
            }

            /// The settings screen's group for it.
            #[must_use]
            pub fn group(self) -> &'static str {
                match self { $( ThemeToken::$variant => $group, )* }
            }

            #[must_use]
            pub fn from_name(name: &str) -> Option<Self> {
                match name { $( $name => Some(ThemeToken::$variant), )* _ => None }
            }
        }
    };
}

tokens! {
    Bg = "bg", "surfaces";
    Surface = "surface", "surfaces";
    SurfaceRaised = "surface-raised", "surfaces";
    SurfaceSunken = "surface-sunken", "surfaces";
    Overlay = "overlay", "surfaces";
    Fg = "fg", "text";
    FgMuted = "fg-muted", "text";
    FgSubtle = "fg-subtle", "text";
    Border = "border", "borders";
    BorderStrong = "border-strong", "borders";
    Ring = "ring", "borders";
    Accent = "accent", "accent";
    AccentHover = "accent-hover", "accent";
    AccentFg = "accent-fg", "accent";
    AccentSoft = "accent-soft", "accent";
    Eye = "eye", "accent";
    Danger = "danger", "status";
    DangerFg = "danger-fg", "status";
    DangerSoft = "danger-soft", "status";
    Warning = "warning", "status";
    WarningSoft = "warning-soft", "status";
    Caution = "caution", "status";
    Success = "success", "status";
    SuccessSoft = "success-soft", "status";
    Info = "info", "status";
    InfoSoft = "info-soft", "status";
    Rail = "rail", "rail";
    RailRaised = "rail-raised", "rail";
    RailFg = "rail-fg", "rail";
    RailFgActive = "rail-fg-active", "rail";
    CodeKeyword = "code-keyword", "code";
    CodeString = "code-string", "code";
    CodeNumber = "code-number", "code";
    CodeComment = "code-comment", "code";
    CodeVariable = "code-variable", "code";
    CodeFunction = "code-function", "code";
    CodeType = "code-type", "code";
    CodeMeta = "code-meta", "code";
}

/// The interface font, from those bundled with Huxley (no remote fonts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeFont {
    /// Huxley's own.
    HankenGrotesk,
    Inter,
    IbmPlexSans,
    AtkinsonHyperlegibleNext,
    /// The operating system's interface font.
    System,
}

const SYSTEM_STACK: &str = "ui-sans-serif, system-ui, -apple-system, 'Segoe UI', Roboto, 'Helvetica Neue', Arial, sans-serif";

impl ThemeFont {
    pub const ALL: &[ThemeFont] = &[
        ThemeFont::HankenGrotesk,
        ThemeFont::Inter,
        ThemeFont::IbmPlexSans,
        ThemeFont::AtkinsonHyperlegibleNext,
        ThemeFont::System,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            ThemeFont::HankenGrotesk => "hanken-grotesk",
            ThemeFont::Inter => "inter",
            ThemeFont::IbmPlexSans => "ibm-plex-sans",
            ThemeFont::AtkinsonHyperlegibleNext => "atkinson-hyperlegible-next",
            ThemeFont::System => "system",
        }
    }

    /// The `font-family` list (the family names `@fontsource-variable`
    /// registers in theme.css).
    #[must_use]
    pub fn stack(self) -> String {
        let family = match self {
            ThemeFont::HankenGrotesk => "'Hanken Grotesk Variable', ",
            ThemeFont::Inter => "'Inter Variable', ",
            ThemeFont::IbmPlexSans => "'IBM Plex Sans Variable', ",
            ThemeFont::AtkinsonHyperlegibleNext => "'Atkinson Hyperlegible Next Variable', ",
            ThemeFont::System => "",
        };
        format!("{family}{SYSTEM_STACK}")
    }
}

/// Corner rounding, from a fixed scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeRadius {
    /// Square corners.
    None,
    Small,
    /// Huxley's own.
    Medium,
    Large,
    ExtraLarge,
}

impl ThemeRadius {
    pub const ALL: &[ThemeRadius] = &[
        ThemeRadius::None,
        ThemeRadius::Small,
        ThemeRadius::Medium,
        ThemeRadius::Large,
        ThemeRadius::ExtraLarge,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            ThemeRadius::None => "none",
            ThemeRadius::Small => "small",
            ThemeRadius::Medium => "medium",
            ThemeRadius::Large => "large",
            ThemeRadius::ExtraLarge => "extra-large",
        }
    }

    /// Controls' and cards' radius.
    #[must_use]
    pub fn values(self) -> (&'static str, &'static str) {
        match self {
            ThemeRadius::None => ("0", "0"),
            ThemeRadius::Small => ("0.25rem", "0.375rem"),
            ThemeRadius::Medium => ("0.375rem", "0.5rem"),
            ThemeRadius::Large => ("0.5rem", "0.75rem"),
            ThemeRadius::ExtraLarge => ("0.75rem", "1rem"),
        }
    }
}

/// A validated theme. Colours are kept in a normal form written by
/// [`parse_color`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, ToSchema)]
pub struct Theme {
    /// Light-mode colours, by token.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[schema(value_type = BTreeMap<String, String>)]
    pub light: BTreeMap<ThemeToken, String>,
    /// Dark-mode colours, by token.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[schema(value_type = BTreeMap<String, String>)]
    pub dark: BTreeMap<ThemeToken, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<ThemeFont>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<ThemeRadius>,
}

impl Theme {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.light.is_empty()
            && self.dark.is_empty()
            && self.font.is_none()
            && self.radius.is_none()
    }

    /// The normal form, as stored.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a theme serializes")
    }
}

/// A value quoted in an error, cut short.
fn quote(value: &str) -> String {
    let cut: String = value.chars().take(40).collect();
    if cut.len() < value.len() {
        format!("“{cut}…”")
    } else {
        format!("“{cut}”")
    }
}

/// Checks a theme document and returns it in normal form, or says what's
/// wrong with it.
pub fn parse(raw: &str) -> Result<Theme, String> {
    if raw.len() > MAX_THEME_CHARS {
        return Err(format!(
            "A theme can be at most {} KB.",
            MAX_THEME_CHARS / 1024
        ));
    }
    let doc: serde_json::Value =
        serde_json::from_str(raw).map_err(|_| "A theme must be a JSON object.".to_owned())?;
    let serde_json::Value::Object(doc) = doc else {
        return Err("A theme must be a JSON object.".into());
    };
    let mut theme = Theme::default();
    for (key, value) in &doc {
        match key.as_str() {
            "light" | "dark" => {
                let serde_json::Value::Object(colours) = value else {
                    return Err(format!("“{key}” must be an object of colours."));
                };
                let mut out = BTreeMap::new();
                for (name, colour) in colours {
                    let token = ThemeToken::from_name(name).ok_or_else(|| {
                        format!("{} isn't a theme token (in “{key}”).", quote(name))
                    })?;
                    let text = colour
                        .as_str()
                        .ok_or_else(|| format!("{key}.{name} must be a colour as text."))?;
                    let parsed = parse_color(text).ok_or_else(|| {
                        format!(
                            "{key}.{name}: {} isn't a colour. Use #rrggbb, rgb(), hsl() or oklch() with numbers.",
                            quote(text)
                        )
                    })?;
                    out.insert(token, parsed.css);
                }
                if key == "light" {
                    theme.light = out;
                } else {
                    theme.dark = out;
                }
            }
            "font" => {
                let name = value.as_str().unwrap_or_default();
                theme.font = Some(
                    ThemeFont::ALL
                        .iter()
                        .copied()
                        .find(|f| f.name() == name)
                        .ok_or_else(|| {
                            format!(
                                "“font” must be one of {}.",
                                ThemeFont::ALL
                                    .iter()
                                    .map(|f| f.name())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            )
                        })?,
                );
            }
            "radius" => {
                let name = value.as_str().unwrap_or_default();
                theme.radius = Some(
                    ThemeRadius::ALL
                        .iter()
                        .copied()
                        .find(|r| r.name() == name)
                        .ok_or_else(|| {
                            format!(
                                "“radius” must be one of {}.",
                                ThemeRadius::ALL
                                    .iter()
                                    .map(|r| r.name())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            )
                        })?,
                );
            }
            other => {
                return Err(format!(
                    "{} isn't part of a theme: use light, dark, font and radius.",
                    quote(other)
                ));
            }
        }
    }
    Ok(theme)
}

/// A parsed colour: CSS in normal form, and its sRGB value (0 to 1, with
/// alpha) for contrast.
#[derive(Debug, Clone, PartialEq)]
pub struct Color {
    pub css: String,
    pub rgba: [f64; 4],
}

/// A number written the short way (`0.5`, `12`, `0.125`).
fn num(x: f64) -> String {
    let s = format!("{x:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}

/// One argument of a colour function: a plain decimal number with an
/// optional `%` or `deg` unit. Signs, exponents and anything else are
/// refused.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Arg {
    Number(f64),
    Percent(f64),
    Degrees(f64),
}

fn parse_arg(text: &str) -> Option<Arg> {
    let (digits, unit) = if let Some(d) = text.strip_suffix('%') {
        (d, 1)
    } else if let Some(d) = text.strip_suffix("deg") {
        (d, 2)
    } else {
        (text, 0)
    };
    let (whole, frac) = digits.split_once('.').unwrap_or((digits, ""));
    let digits_ok = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if (whole.is_empty() && frac.is_empty())
        || !digits_ok(whole)
        || !digits_ok(frac)
        || (digits.contains('.') && frac.is_empty())
        || whole.len() > 6
        || frac.len() > 6
    {
        return None;
    }
    let value: f64 = digits.parse().ok()?;
    Some(match unit {
        1 => Arg::Percent(value),
        2 => Arg::Degrees(value),
        _ => Arg::Number(value),
    })
}

/// Splits `a b c / d` or `a, b, c[, d]` into three channels and an alpha.
fn split_args(inner: &str) -> Option<([Arg; 3], Option<Arg>)> {
    let parts: Vec<&str> = if inner.contains(',') {
        if inner.contains('/') {
            return None;
        }
        inner.split(',').map(str::trim).collect()
    } else {
        let (channels, alpha) = match inner.split_once('/') {
            Some((c, a)) => (c, Some(a.trim())),
            None => (inner, None),
        };
        let mut parts: Vec<&str> = channels.split_whitespace().collect();
        if parts.len() != 3 {
            return None;
        }
        if let Some(a) = alpha {
            if a.is_empty() || a.contains(char::is_whitespace) {
                return None;
            }
            parts.push(a);
        }
        parts
    };
    if !(3..=4).contains(&parts.len()) {
        return None;
    }
    let args: Vec<Arg> = parts.iter().map(|p| parse_arg(p)).collect::<Option<_>>()?;
    Some(([args[0], args[1], args[2]], args.get(3).copied()))
}

fn alpha(arg: Option<Arg>) -> Option<f64> {
    match arg {
        None => Some(1.0),
        Some(Arg::Number(a)) if a <= 1.0 => Some(a),
        Some(Arg::Percent(p)) if p <= 100.0 => Some(p / 100.0),
        _ => None,
    }
}

fn hue(arg: Arg) -> Option<f64> {
    match arg {
        Arg::Number(h) | Arg::Degrees(h) if h <= 360.0 => Some(h),
        _ => None,
    }
}

fn with_alpha(body: &str, a: f64) -> String {
    if (a - 1.0).abs() < f64::EPSILON {
        format!("{body})")
    } else {
        format!("{body} / {})", num(a))
    }
}

fn to_srgb_gamma(linear: f64) -> f64 {
    let c = linear.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Parses one colour: `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, or
/// `rgb()`/`rgba()`/`hsl()`/`hsla()`/`oklch()` with numeric arguments in
/// range. Anything else (names, `var()`, `url()`, comments, other
/// functions, stray characters) is `None`.
#[must_use]
#[allow(clippy::many_single_char_names)] // r, g, b, h, s, l, c: as in the CSS specs
pub fn parse_color(raw: &str) -> Option<Color> {
    let value = raw.trim().to_ascii_lowercase();
    if value.len() > 64 || !value.is_ascii() {
        return None;
    }
    if let Some(hex) = value.strip_prefix('#') {
        if !matches!(hex.len(), 3 | 4 | 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let full: String = if hex.len() <= 4 {
            hex.chars().flat_map(|c| [c, c]).collect()
        } else {
            hex.to_owned()
        };
        let byte =
            |i: usize| f64::from(u8::from_str_radix(&full[i..i + 2], 16).unwrap_or(0)) / 255.0;
        let a = if full.len() == 8 { byte(6) } else { 1.0 };
        return Some(Color {
            css: format!("#{hex}"),
            rgba: [byte(0), byte(2), byte(4), a],
        });
    }
    let (name, rest) = value.split_once('(')?;
    let inner = rest.strip_suffix(')')?;
    if inner.contains(['(', ')']) {
        return None;
    }
    let (channels, a) = split_args(inner)?;
    let a = alpha(a)?;
    match name {
        "rgb" | "rgba" => {
            let mut rgb = [0.0; 3];
            for (out, arg) in rgb.iter_mut().zip(channels) {
                *out = match arg {
                    Arg::Number(n) if n <= 255.0 => n,
                    Arg::Percent(p) if p <= 100.0 => p * 2.55,
                    _ => return None,
                };
            }
            Some(Color {
                css: with_alpha(
                    &format!("rgb({} {} {}", num(rgb[0]), num(rgb[1]), num(rgb[2])),
                    a,
                ),
                rgba: [rgb[0] / 255.0, rgb[1] / 255.0, rgb[2] / 255.0, a],
            })
        }
        "hsl" | "hsla" => {
            let h = hue(channels[0])?;
            let pct = |arg: Arg| match arg {
                Arg::Number(n) | Arg::Percent(n) if n <= 100.0 => Some(n),
                _ => None,
            };
            let (s, l) = (pct(channels[1])?, pct(channels[2])?);
            let (sf, lf) = (s / 100.0, l / 100.0);
            let k = |n: f64| (n + h / 30.0) % 12.0;
            let chroma = sf * lf.min(1.0 - lf);
            let f = |n: f64| lf - chroma * (k(n) - 3.0).min(9.0 - k(n)).clamp(-1.0, 1.0);
            Some(Color {
                css: with_alpha(&format!("hsl({}deg {}% {}%", num(h), num(s), num(l)), a),
                rgba: [f(0.0), f(8.0), f(4.0), a],
            })
        }
        "oklch" => {
            let l = match channels[0] {
                Arg::Number(n) if n <= 1.0 => n,
                Arg::Percent(p) if p <= 100.0 => p / 100.0,
                _ => return None,
            };
            let c = match channels[1] {
                Arg::Number(n) if n <= 0.5 => n,
                Arg::Percent(p) if p <= 100.0 => p / 100.0 * 0.4,
                _ => return None,
            };
            let h = hue(channels[2])?;
            let (sin, cos) = h.to_radians().sin_cos();
            let (ok_a, ok_b) = (c * cos, c * sin);
            let l_ = (l + 0.396_337_777_4 * ok_a + 0.215_803_757_3 * ok_b).powi(3);
            let m_ = (l - 0.105_561_345_8 * ok_a - 0.063_854_172_8 * ok_b).powi(3);
            let s_ = (l - 0.089_484_177_5 * ok_a - 1.291_485_548 * ok_b).powi(3);
            let r = 4.076_741_662_1 * l_ - 3.307_711_591_3 * m_ + 0.230_969_929_2 * s_;
            let g = -1.268_438_004_6 * l_ + 2.609_757_401_1 * m_ - 0.341_319_396_5 * s_;
            let b = -0.004_196_086_3 * l_ - 0.703_418_614_7 * m_ + 1.707_614_701 * s_;
            Some(Color {
                css: with_alpha(&format!("oklch({} {} {}", num(l), num(c), num(h)), a),
                rgba: [to_srgb_gamma(r), to_srgb_gamma(g), to_srgb_gamma(b), a],
            })
        }
        _ => None,
    }
}

/// WCAG relative luminance of an sRGB colour.
#[must_use]
pub fn luminance(rgba: [f64; 4]) -> f64 {
    let lin = |c: f64| {
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(rgba[0]) + 0.7152 * lin(rgba[1]) + 0.0722 * lin(rgba[2])
}

/// Where a theme is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// The staff app: nothing set means Huxley's own look.
    Staff,
    /// The client portal, whose built-in accent is indigo (the old
    /// `branding.accent_color` default).
    Portal,
}

/// The portal's accent when no theme sets one.
pub const PORTAL_ACCENT: &str = "#4f46e5";

/// One mode's custom properties: the theme's colours, plus the accent's
/// companions (hover, soft tint, text on it) worked out from the accent
/// when the theme leaves them unset.
fn mode_vars(colours: &BTreeMap<ThemeToken, String>, target: Target) -> Vec<(String, String)> {
    let mut colours = colours.clone();
    if target == Target::Portal {
        colours
            .entry(ThemeToken::Accent)
            .or_insert_with(|| PORTAL_ACCENT.to_owned());
    }
    if let Some(accent) = colours.get(&ThemeToken::Accent).cloned() {
        // `accent` was parsed when the theme was, so it's safe to reuse here.
        colours
            .entry(ThemeToken::AccentHover)
            .or_insert_with(|| format!("color-mix(in srgb, {accent} 85%, black)"));
        colours
            .entry(ThemeToken::AccentSoft)
            .or_insert_with(|| format!("color-mix(in srgb, {accent} 14%, transparent)"));
        if let (std::collections::btree_map::Entry::Vacant(slot), Some(parsed)) =
            (colours.entry(ThemeToken::AccentFg), parse_color(&accent))
        {
            slot.insert(
                if luminance(parsed.rgba) > 0.45 {
                    "#111827"
                } else {
                    "#ffffff"
                }
                .to_owned(),
            );
        }
    }
    colours
        .into_iter()
        .map(|(token, value)| (format!("--hx-{}", token.name()), value))
        .collect()
}

fn block(out: &mut String, selector: &str, vars: &[(String, String)]) {
    if vars.is_empty() {
        return;
    }
    let _ = write!(out, "{selector}{{");
    for (name, value) in vars {
        let _ = write!(out, "{name}:{value};");
    }
    out.push('}');
}

/// The CSS for a theme, or `None` when it changes nothing (the staff app
/// with no theme). It mirrors theme.css's selectors with `html` added, so
/// it wins over the built-in values whatever order the stylesheets load in,
/// and a mode the theme leaves unset keeps the built-in colours.
///
/// Only parsed values reach the output: every colour string was produced by
/// [`parse_color`] (when the theme was parsed), and fonts and radii come
/// from fixed tables.
#[must_use]
pub fn render(theme: &Theme, target: Target) -> Option<String> {
    if target == Target::Staff && theme.is_empty() {
        return None;
    }
    // Stored themes are re-checked: anything that doesn't parse now is
    // dropped rather than written out.
    let clean = |colours: &BTreeMap<ThemeToken, String>| -> BTreeMap<ThemeToken, String> {
        colours
            .iter()
            .filter_map(|(t, v)| parse_color(v).map(|c| (*t, c.css)))
            .collect()
    };
    let mut light = mode_vars(&clean(&theme.light), target);
    let dark = mode_vars(&clean(&theme.dark), target);
    if let Some(font) = theme.font {
        light.push(("--hx-font-sans".into(), font.stack()));
    }
    if let Some(radius) = theme.radius {
        let (control, card) = radius.values();
        light.push(("--hx-radius-control".into(), control.into()));
        light.push(("--hx-radius-card".into(), card.into()));
    }
    let mut css = String::new();
    block(&mut css, "html:root", &light);
    if !dark.is_empty() {
        css.push_str("@media (prefers-color-scheme: dark){");
        block(&mut css, "html:root:not([data-theme='light'])", &dark);
        css.push('}');
        block(&mut css, "html:root[data-theme='dark']", &dark);
    }
    Some(css)
}

/// Reads a stored theme (as the settings hold it) for rendering. A value
/// that no longer parses counts as no theme.
#[must_use]
pub fn stored(value: Option<&str>) -> Theme {
    value.and_then(|v| parse(v).ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_parse_to_a_normal_form() {
        let css = |v: &str| parse_color(v).map(|c| c.css);
        assert_eq!(css(" #ABCDEF ").as_deref(), Some("#abcdef"));
        assert_eq!(css("#fff").as_deref(), Some("#fff"));
        assert_eq!(css("#11223344").as_deref(), Some("#11223344"));
        assert_eq!(css("rgb(10, 20, 30)").as_deref(), Some("rgb(10 20 30)"));
        assert_eq!(
            css("rgba(10,20,30,0.5)").as_deref(),
            Some("rgb(10 20 30 / 0.5)")
        );
        assert_eq!(
            css("rgb(10 20 30 / 40%)").as_deref(),
            Some("rgb(10 20 30 / 0.4)")
        );
        assert_eq!(
            css("hsl(210deg 50% 40%)").as_deref(),
            Some("hsl(210deg 50% 40%)")
        );
        assert_eq!(
            css("HSL(210, 50%, 40%)").as_deref(),
            Some("hsl(210deg 50% 40%)")
        );
        assert_eq!(
            css("oklch(62.8% 0.2577 29.23)").as_deref(),
            Some("oklch(0.628 0.2577 29.23)")
        );
        // White and black come out as white and black whatever the syntax.
        for white in ["#fff", "rgb(255 255 255)", "hsl(0 0% 100%)", "oklch(1 0 0)"] {
            let c = parse_color(white).unwrap();
            assert!((luminance(c.rgba) - 1.0).abs() < 0.001, "{white}");
        }
        let red = parse_color("oklch(0.628 0.2577 29.23)").unwrap();
        assert!(red.rgba[0] > 0.99 && red.rgba[1] < 0.01 && red.rgba[2] < 0.01);
        let blue = parse_color("hsl(240 100% 50%)").unwrap();
        assert_eq!(blue.rgba[..3], [0.0, 0.0, 1.0]);
    }

    #[test]
    fn anything_but_a_colour_is_refused() {
        for bad in [
            "red",
            "red; } body{display:none}",
            "#fff; } body { display: none",
            "url(https://x)",
            "url(https://evil.example/x.png)",
            "var(--x)",
            "var(--hx-accent)",
            "/* hi */ #fff",
            "#fff /* hi */",
            "rgb(1 2 3) /**/",
            "expression(alert(1))",
            "calc(1px + 2px)",
            "rgb(calc(1) 2 3)",
            "rgb(var(--x) 2 3)",
            "rgb(256 0 0)",
            "rgb(-1 0 0)",
            "rgb(1e3 0 0)",
            "rgb(1 2)",
            "rgb(1 2 3 4)",
            "rgb(1, 2, 3 / 0.5)",
            "rgb(1 2 3 / 2)",
            "hsl(400 10% 10%)",
            "oklch(2 0.1 10)",
            "oklch(0.5 0.9 10)",
            "color-mix(in srgb, red 50%, blue)",
            "#ggg",
            "#12345",
            "",
            "#fff\u{0}",
            "rgb(1 2 3)\n}",
            "\"#fff\"",
            "rgb(1 2 3)rgb(1 2 3)",
            "rgb(1. 2 3)",
            "rgb(.5 2 3)x",
        ] {
            assert!(parse_color(bad).is_none(), "{bad:?}");
        }
        assert!(parse_color("rgb(.5 2 3)").is_some());
    }

    #[test]
    fn themes_accept_only_allowlisted_keys_and_colours() {
        let theme = parse(
            r##"{"light":{"accent":"#0B7285","fg":"rgb(1,2,3)"},"dark":{"accent":"oklch(70% 0.1 200)"},"font":"inter","radius":"large"}"##,
        )
        .unwrap();
        assert_eq!(theme.light[&ThemeToken::Accent], "#0b7285");
        assert_eq!(theme.light[&ThemeToken::Fg], "rgb(1 2 3)");
        assert_eq!(theme.dark[&ThemeToken::Accent], "oklch(0.7 0.1 200)");
        assert_eq!(theme.font, Some(ThemeFont::Inter));
        assert_eq!(theme.radius, Some(ThemeRadius::Large));
        // The normal form parses back to itself.
        assert_eq!(parse(&theme.to_json()).unwrap(), theme);
        assert_eq!(
            theme.to_json(),
            r##"{"light":{"fg":"rgb(1 2 3)","accent":"#0b7285"},"dark":{"accent":"oklch(0.7 0.1 200)"},"font":"inter","radius":"large"}"##
        );
        assert!(parse("{}").unwrap().is_empty());

        let err = |raw: &str| parse(raw).unwrap_err();
        assert!(
            err(r#"{"light":{"accent":"red; } body{display:none}"}}"#).contains("isn't a colour")
        );
        assert!(err(r#"{"light":{"bg":"url(https://x)"}}"#).contains("light.bg"));
        assert!(err(r#"{"dark":{"fg":"var(--x)"}}"#).contains("dark.fg"));
        assert!(err(r#"{"light":{"fg":"/* x */ #fff"}}"#).contains("isn't a colour"));
        assert!(err(r##"{"light":{"shadow":"#fff"}}"##).contains("isn't a theme token"));
        assert!(err(r##"{"light":{"--hx-accent":"#fff"}}"##).contains("isn't a theme token"));
        assert!(err(r##"{"light":{"accent;}":"#fff"}}"##).contains("isn't a theme token"));
        assert!(err(r##"{"extra":{"accent":"#fff"}}"##).contains("isn't part of a theme"));
        assert!(err(r#"{"light":{"accent":12}}"#).contains("as text"));
        assert!(err(r##"{"light":"#fff"}"##).contains("must be an object"));
        assert!(err(r#"{"font":"Comic Sans"}"#).contains("“font” must be one of"));
        assert!(err(r#"{"font":"inter; } *{x:y"}"#).contains("“font”"));
        assert!(err(r#"{"radius":"3px"}"#).contains("“radius”"));
        assert!(err("[]").contains("JSON object"));
        assert!(err("not json").contains("JSON object"));
        let huge = format!(
            r##"{{"light":{{"accent":"#fff"}},"x":"{}"}}"##,
            " ".repeat(MAX_THEME_CHARS)
        );
        assert!(err(&huge).contains("at most 16 KB"));
    }

    #[test]
    fn rendered_css_mirrors_the_built_in_selectors() {
        assert_eq!(render(&Theme::default(), Target::Staff), None);
        let theme =
            parse(r##"{"light":{"accent":"#0b7285","bg":"#fafafa"},"dark":{"bg":"rgb(1 2 3)"},"font":"system","radius":"none"}"##)
                .unwrap();
        let css = render(&theme, Target::Staff).unwrap();
        assert_eq!(
            css,
            "html:root{--hx-bg:#fafafa;--hx-accent:#0b7285;\
             --hx-accent-hover:color-mix(in srgb, #0b7285 85%, black);\
             --hx-accent-fg:#ffffff;\
             --hx-accent-soft:color-mix(in srgb, #0b7285 14%, transparent);\
             --hx-font-sans:ui-sans-serif, system-ui, -apple-system, 'Segoe UI', Roboto, 'Helvetica Neue', Arial, sans-serif;\
             --hx-radius-control:0;--hx-radius-card:0;}\
             @media (prefers-color-scheme: dark){html:root:not([data-theme='light']){--hx-bg:rgb(1 2 3);}}\
             html:root[data-theme='dark']{--hx-bg:rgb(1 2 3);}"
        );
        // Light only: dark mode keeps the built-in colours.
        let light = parse(r##"{"light":{"fg":"#000"}}"##).unwrap();
        assert_eq!(
            render(&light, Target::Staff).unwrap(),
            "html:root{--hx-fg:#000;}"
        );
        // A light accent gets dark text on it.
        let pale = parse(r##"{"light":{"accent":"#ffe066"}}"##).unwrap();
        assert!(
            render(&pale, Target::Staff)
                .unwrap()
                .contains("--hx-accent-fg:#111827;")
        );
    }

    #[test]
    fn the_portal_keeps_its_indigo_accent_by_default() {
        let css = render(&Theme::default(), Target::Portal).unwrap();
        for selector in [
            "html:root{",
            "html:root:not([data-theme='light']){",
            "html:root[data-theme='dark']{",
        ] {
            assert!(css.contains(selector), "{css}");
        }
        assert!(css.contains("--hx-accent:#4f46e5;"));
        assert!(css.contains("--hx-accent-hover:color-mix(in srgb, #4f46e5 85%, black);"));
        assert!(css.contains("--hx-accent-fg:#ffffff;"));
        let teal = parse(r##"{"light":{"accent":"#0b7285"}}"##).unwrap();
        let css = render(&teal, Target::Portal).unwrap();
        assert!(css.starts_with("html:root{--hx-accent:#0b7285;"));
        // Dark mode wasn't set, so it keeps the portal's default.
        assert!(css.contains("html:root[data-theme='dark']{--hx-accent:#4f46e5;"));
    }

    #[test]
    fn rendering_drops_stored_values_that_no_longer_parse() {
        let mut theme = Theme::default();
        theme
            .light
            .insert(ThemeToken::Bg, "red;}body{display:none".into());
        theme.light.insert(ThemeToken::Fg, "#000".into());
        let css = render(&theme, Target::Staff).unwrap();
        assert_eq!(css, "html:root{--hx-fg:#000;}");
        assert!(stored(Some("{\"light\":{\"bg\":\"url(x)\"}}")).is_empty());
        assert!(stored(None).is_empty());
    }

    #[test]
    fn token_names_are_their_serialized_names() {
        for token in ThemeToken::ALL {
            assert_eq!(serde_json::to_value(token).unwrap(), token.name());
            assert_eq!(ThemeToken::from_name(token.name()), Some(*token));
        }
    }

    /// The allowlist names real tokens: each is in theme.css's light block
    /// and both dark blocks.
    #[test]
    fn every_token_is_in_theme_css() {
        let css = include_str!("../../../packages/ui/src/styles/theme.css");
        for token in ThemeToken::ALL {
            let decl = format!("--hx-{}:", token.name());
            assert_eq!(
                css.matches(&decl).count(),
                3,
                "{} should be set in :root and both dark blocks",
                token.name()
            );
        }
        for var in [
            "--hx-font-sans:",
            "--hx-radius-control:",
            "--hx-radius-card:",
        ] {
            assert!(css.contains(var), "{var}");
        }
        for font in ThemeFont::ALL {
            if *font != ThemeFont::System {
                let family = font.stack();
                let family = family.split('\'').nth(1).unwrap();
                let package = family
                    .trim_end_matches(" Variable")
                    .to_ascii_lowercase()
                    .replace(' ', "-");
                assert!(
                    css.contains(&format!("@fontsource-variable/{package}")),
                    "{family} isn't bundled"
                );
            }
        }
    }
}
