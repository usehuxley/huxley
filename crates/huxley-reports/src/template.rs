//! Rendering a report's template to markup with minijinja: values are
//! escaped for markup, report blocks are included as `block:<key>`, and
//! fuel and an output limit bound the work. Filters for documents:
//! `money`, `number`, `percent`, `date` and `lines`.

use std::collections::BTreeMap;

use minijinja::value::Value;
use minijinja::{AutoEscape, Environment, Error, ErrorKind, UndefinedBehavior};
use serde_json::Value as Json;

use crate::RenderError;

/// Longest markup a template may render to, in bytes.
pub const MAX_MARKUP_BYTES: usize = 4 * 1024 * 1024;
const FUEL: u64 = 5_000_000;
/// The name the report's own template has (in messages).
pub const MAIN: &str = "report";

fn to_f64(v: &Value) -> Option<f64> {
    if let Some(s) = v.as_str() {
        return s.trim().replace(',', "").parse().ok();
    }
    f64::try_from(v.clone()).ok()
}

/// `1234567.5` → `1,234,567.50` (with `places` decimals).
pub fn group(n: f64, places: usize) -> String {
    let s = format!("{:.*}", places, n.abs());
    let (int, frac) = s.split_once('.').map_or((s.as_str(), ""), |(a, b)| (a, b));
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let sign = if n < 0.0 && s.chars().any(|c| c.is_ascii_digit() && c != '0') {
        "-"
    } else {
        ""
    };
    if frac.is_empty() {
        format!("{sign}{grouped}")
    } else {
        format!("{sign}{grouped}.{frac}")
    }
}

/// `{{ 1234.5 | money("USD") }}` → `USD 1,234.50`.
fn money(value: &Value, currency: Option<String>) -> String {
    let Some(n) = to_f64(value) else {
        return if value.is_none() || value.is_undefined() {
            String::new()
        } else {
            value.to_string()
        };
    };
    let amount = group(n, 2);
    match currency.filter(|c| !c.is_empty()) {
        Some(c) => format!("{c} {amount}"),
        None => amount,
    }
}

/// `{{ 1234.5 | number }}` → `1,234.5`; `number(0)` → `1,235`.
fn number(value: &Value, places: Option<usize>) -> String {
    let Some(n) = to_f64(value) else {
        return if value.is_none() || value.is_undefined() {
            String::new()
        } else {
            value.to_string()
        };
    };
    if let Some(p) = places {
        return group(n, p.min(10));
    }
    let s = group(n, 2);
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        s
    }
}

/// `{{ 45.2 | percent }}` → `45%`.
fn percent(value: &Value, places: Option<usize>) -> String {
    match to_f64(value) {
        Some(n) => format!("{}%", group(n, places.unwrap_or(0).min(10))),
        None => String::new(),
    }
}

/// `{{ org.address | lines }}`: a text's lines (or a list's items), each
/// escaped, with a line break between them.
fn lines(value: &Value) -> Value {
    let escape = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    };
    let parts: Vec<String> = if value.is_none() || value.is_undefined() {
        Vec::new()
    } else if let Some(s) = value.as_str() {
        s.lines().map(|l| escape(l.trim_end())).collect()
    } else if value.kind() == minijinja::value::ValueKind::Seq
        && let Ok(items) = value.try_iter()
    {
        items
            .filter(|v| !v.is_none() && !v.is_undefined())
            .map(|v| escape(&v.to_string()))
            .collect()
    } else {
        vec![escape(&value.to_string())]
    };
    Value::from_safe_string(parts.join("<br/>"))
}

/// The environment templates render in, with the report blocks
/// (`block:<key>` → template) they may include.
///
/// # Errors
/// A report block's template doesn't parse.
pub fn environment(blocks: &BTreeMap<String, String>) -> Result<Environment<'static>, RenderError> {
    let mut env = Environment::new();
    env.set_undefined_behavior(UndefinedBehavior::Chainable);
    env.set_fuel(Some(FUEL));
    env.set_recursion_limit(64);
    env.set_auto_escape_callback(|_| AutoEscape::Html);
    env.set_unknown_method_callback(minijinja_contrib::pycompat::unknown_method_callback);
    minijinja_contrib::add_to_environment(&mut env);
    env.add_filter("money", money);
    env.add_filter("number", number);
    env.add_filter("percent", percent);
    env.add_filter("date", minijinja_contrib::filters::dateformat);
    env.add_filter("lines", lines);
    for (key, template) in blocks {
        env.add_template_owned(format!("block:{key}"), template.clone())
            .map_err(|e| error(&e))?;
    }
    Ok(env)
}

/// A minijinja error as a render error, at its template and line.
pub fn error(e: &Error) -> RenderError {
    let message = match e.kind() {
        ErrorKind::TemplateNotFound => format!(
            "there's no published report block {:?}",
            e.detail().and_then(|d| d.split('"').nth(1)).map_or_else(
                || e.to_string(),
                |n| n.trim_start_matches("block:").to_owned()
            )
        ),
        ErrorKind::OutOfFuel => "the template does too much work".into(),
        _ => e
            .detail()
            .map_or_else(|| e.kind().to_string(), str::to_owned),
    };
    RenderError::Template {
        name: e
            .name()
            .filter(|n| *n != MAIN)
            .map(|n| n.trim_start_matches("block:").to_owned()),
        line: e.line(),
        message,
    }
}

/// Checks a template's syntax.
///
/// # Errors
/// The first syntax error, at its line.
pub fn check(template: &str) -> Result<(), RenderError> {
    let env = environment(&BTreeMap::new())?;
    env.template_from_named_str(MAIN, template)
        .map(|_| ())
        .map_err(|e| error(&e))
}

/// Renders a template to markup with `context`.
///
/// # Errors
/// A template error (at its line), or markup that's too large.
pub fn render(
    template: &str,
    blocks: &BTreeMap<String, String>,
    context: &Json,
) -> Result<String, RenderError> {
    let env = environment(blocks)?;
    let t = env
        .template_from_named_str(MAIN, template)
        .map_err(|e| error(&e))?;
    let out = t
        .render(Value::from(minijinja::value::Serde(context)))
        .map_err(|e| error(&e))?;
    if out.len() > MAX_MARKUP_BYTES {
        return Err(RenderError::Limit("the report is larger than 4 MB".into()));
    }
    Ok(out)
}

/// Renders the strings in a JSON value that hold minijinja (a data
/// query's, with `params`), leaving the rest. A string that renders empty
/// becomes `null`.
///
/// # Errors
/// A template error.
pub fn render_value(value: &Json, context: &Json) -> Result<Json, RenderError> {
    fn walk(env: &Environment<'_>, v: &Json, ctx: &Value) -> Result<Json, Error> {
        Ok(match v {
            // Exactly one `{{ … }}`: its value, keeping its type.
            Json::String(s)
                if s.trim().starts_with("{{")
                    && s.trim().ends_with("}}")
                    && s.matches("{{").count() == 1
                    && !s.contains("{%") =>
            {
                let inner = s.trim()[2..s.trim().len() - 2].trim_matches('-');
                let value = env.compile_expression(inner)?.eval(ctx.clone())?;
                if value.is_none() || value.is_undefined() {
                    Json::Null
                } else {
                    serde_json::to_value(&value)
                        .map_err(|e| Error::new(ErrorKind::BadSerialization, e.to_string()))?
                }
            }
            Json::String(s) if s.contains("{{") || s.contains("{%") => {
                let mut env = env.clone();
                env.set_auto_escape_callback(|_| AutoEscape::None);
                let out = env.render_str(s, ctx.clone())?;
                if out.trim().is_empty() {
                    Json::Null
                } else {
                    Json::String(out)
                }
            }
            Json::Array(items) => Json::Array(
                items
                    .iter()
                    .map(|i| walk(env, i, ctx))
                    .collect::<Result<_, _>>()?,
            ),
            Json::Object(map) => Json::Object(
                map.iter()
                    .map(|(k, v)| Ok((k.clone(), walk(env, v, ctx)?)))
                    .collect::<Result<_, Error>>()?,
            ),
            other => other.clone(),
        })
    }
    let env = environment(&BTreeMap::new())?;
    let ctx = Value::from(minijinja::value::Serde(context));
    walk(&env, value, &ctx).map_err(|e| error(&e))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn values_are_escaped_and_filters_format() {
        let out = render(
            "<p>{{ name }}: {{ total | money(cur) }} · {{ n | number }} · {{ p | percent }}</p>",
            &BTreeMap::new(),
            &json!({"name": "Tom & <Jerry>", "total": "1234.5", "cur": "USD", "n": 1234.567, "p": 45.4}),
        )
        .unwrap();
        assert_eq!(
            out,
            "<p>Tom &amp; &lt;Jerry&gt;: USD 1,234.50 · 1,234.57 · 45%</p>"
        );
        assert_eq!(group(-1234.0, 0), "-1,234");
        assert_eq!(group(999.999, 2), "1,000.00");
    }

    #[test]
    fn lines_break_and_escape() {
        let out = render(
            "<p>{{ a | lines }}|{{ b | lines }}|{{ c | lines }}</p>",
            &BTreeMap::new(),
            &json!({"a": "1 High St\nLeeds & <Co>", "b": ["x", null, "y"], "c": null}),
        )
        .unwrap();
        assert_eq!(out, "<p>1 High St<br/>Leeds &amp; &lt;Co&gt;|x<br/>y|</p>");
    }

    #[test]
    fn blocks_are_included_and_errors_say_where() {
        let mut blocks = BTreeMap::new();
        blocks.insert("hdr".to_owned(), "<p>{{ brand.name }}</p>".to_owned());
        let out = render(
            "{% include \"block:hdr\" %}",
            &blocks,
            &json!({"brand": {"name": "Acme"}}),
        )
        .unwrap();
        assert_eq!(out, "<p>Acme</p>");
        let e = render("{% include \"block:nope\" %}", &blocks, &json!({})).unwrap_err();
        assert!(e.to_string().contains("nope"), "{e}");
        let e = check("<p>\n{% if %}</p>").unwrap_err();
        let RenderError::Template { line, .. } = e else {
            panic!()
        };
        assert_eq!(line, Some(2));
        let e = render(
            "{% for i in range(100000) %}{% for j in range(1000) %}x{% endfor %}{% endfor %}",
            &blocks,
            &json!({}),
        )
        .unwrap_err();
        assert!(
            e.to_string().contains("too much work") || e.to_string().contains("4 MB"),
            "{e}"
        );
    }

    #[test]
    fn query_values_render_with_params() {
        let q = json!({"source": "tickets", "filters": [{"field": "created_at", "op": "within", "value": "{{ params.range }}"}], "orgId": "{{ params.org }}"});
        let out =
            render_value(&q, &json!({"params": {"range": "last_month", "org": null}})).unwrap();
        assert_eq!(out["filters"][0]["value"], "last_month");
        assert_eq!(out["orgId"], Json::Null);
    }
}
