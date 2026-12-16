//! A report's parameters: the values given when it's rendered, checked
//! against their types, with defaults for the rest.

use serde_json::{Map, Value as Json};

use crate::doc::{Parameter, ParameterType};

/// Named ranges a `range` parameter takes (analytics' named ranges).
pub const RANGES: &[&str] = &[
    "today",
    "yesterday",
    "this_week",
    "last_week",
    "last_7_days",
    "this_month",
    "last_month",
    "last_30_days",
    "last_90_days",
    "this_quarter",
    "last_quarter",
    "this_year",
    "last_year",
    "last_12_months",
];

/// A value for a parameter, as its type wants it.
///
/// # Errors
/// What's wrong, in words.
pub fn coerce(p: &Parameter, value: &Json) -> Result<Json, String> {
    match (p.kind, value) {
        (_, Json::Null) => Ok(Json::Null),
        (ParameterType::Text, Json::String(s)) => {
            if s.chars().count() > 1000 {
                Err("at most 1,000 characters".into())
            } else {
                Ok(value.clone())
            }
        }
        (ParameterType::Number, Json::Number(_)) | (ParameterType::Boolean, Json::Bool(_)) => {
            Ok(value.clone())
        }
        (ParameterType::Number, Json::String(s)) => s
            .trim()
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(Json::Number)
            .ok_or_else(|| "a number".into()),
        (ParameterType::Boolean, Json::String(s)) => match s.as_str() {
            "true" => Ok(Json::Bool(true)),
            "false" => Ok(Json::Bool(false)),
            _ => Err("true or false".into()),
        },
        (ParameterType::Date, Json::String(s)) => {
            let format = time::format_description::parse_borrowed::<2>("[year]-[month]-[day]")
                .map_err(|e| e.to_string())?;
            time::Date::parse(s.trim(), &format)
                .map(|_| Json::String(s.trim().to_owned()))
                .map_err(|_| "a date, YYYY-MM-DD".into())
        }
        (ParameterType::Range, Json::String(s)) => {
            if RANGES.contains(&s.as_str()) {
                Ok(value.clone())
            } else {
                Err(format!("a range: {}", RANGES.join(", ")))
            }
        }
        (ParameterType::Org, Json::String(s)) => uuid::Uuid::parse_str(s.trim())
            .map(|u| Json::String(u.to_string()))
            .map_err(|_| "an organization's id".into()),
        _ => Err("the wrong type of value".into()),
    }
}

/// The parameters' values: given ones checked, defaults for the rest.
/// Values for unknown parameters are refused.
///
/// # Errors
/// `(key, problem)`.
pub fn resolve(params: &[Parameter], given: &Map<String, Json>) -> Result<Json, (String, String)> {
    if let Some(unknown) = given.keys().find(|k| !params.iter().any(|p| &p.key == *k)) {
        return Err((
            unknown.clone(),
            "isn't one of the report's parameters".into(),
        ));
    }
    let mut out = Map::new();
    for p in params {
        let value = match given.get(&p.key) {
            Some(v) if !v.is_null() && v.as_str() != Some("") => {
                coerce(p, v).map_err(|m| (p.key.clone(), m))?
            }
            _ => p.default.clone(),
        };
        if value.is_null() && p.required {
            return Err((p.key.clone(), "is required".into()));
        }
        out.insert(p.key.clone(), value);
    }
    Ok(Json::Object(out))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn param(kind: ParameterType, default: Json, required: bool) -> Parameter {
        Parameter {
            key: "p".into(),
            label: None,
            kind,
            default,
            required,
        }
    }

    #[test]
    fn values_are_checked_and_defaulted() {
        let range = param(ParameterType::Range, json!("last_month"), false);
        let given = Map::new();
        assert_eq!(
            resolve(std::slice::from_ref(&range), &given).unwrap(),
            json!({"p": "last_month"})
        );
        let given: Map<String, Json> = serde_json::from_value(json!({"p": "someday"})).unwrap();
        assert!(resolve(&[range], &given).is_err());
        let number = param(ParameterType::Number, Json::Null, true);
        let given: Map<String, Json> = serde_json::from_value(json!({"p": "4.5"})).unwrap();
        assert_eq!(
            resolve(std::slice::from_ref(&number), &given).unwrap(),
            json!({"p": 4.5})
        );
        assert_eq!(
            resolve(&[number], &Map::new()).unwrap_err().1,
            "is required"
        );
        let given: Map<String, Json> = serde_json::from_value(json!({"x": 1})).unwrap();
        assert!(resolve(&[], &given).is_err());
        let date = param(ParameterType::Date, Json::Null, false);
        assert!(coerce(&date, &json!("2026-02-30")).is_err());
        assert!(coerce(&date, &json!("2026-02-28")).is_ok());
    }
}
