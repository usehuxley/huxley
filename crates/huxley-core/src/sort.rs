//! The `sort` parameter of list endpoints: a comma-separated field list, a
//! leading `-` for descending (docs/api-conventions.md).

/// The `ORDER BY` list for `spec`, or `None` when it's blank. `fields` maps
/// each sortable field to its SQL, written in code and never by the caller;
/// `tie` breaks ties, so pages neither repeat nor skip a row. Nulls go last
/// both ways.
///
/// # Errors
/// Says which fields sort when `spec` names another one.
pub fn order_by(
    spec: Option<&str>,
    fields: &[(&str, &str)],
    tie: &str,
) -> Result<Option<String>, String> {
    let Some(spec) = spec.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let mut order = Vec::new();
    for field in spec.split(',').map(str::trim) {
        let (name, direction) = field
            .strip_prefix('-')
            .map_or((field, "ASC"), |name| (name, "DESC"));
        let Some((_, sql)) = fields.iter().find(|(key, _)| *key == name) else {
            let known: Vec<&str> = fields.iter().map(|(key, _)| *key).collect();
            return Err(format!(
                "any of {}, with a leading - for descending",
                known.join(", ")
            ));
        };
        order.push(format!("{sql} {direction} NULLS LAST"));
    }
    order.push(tie.to_owned());
    Ok(Some(order.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::order_by;

    const FIELDS: &[(&str, &str)] = &[("name", "lower(a.name)"), ("updatedAt", "a.updated_at")];

    #[test]
    fn builds_the_order() {
        assert_eq!(order_by(None, FIELDS, "a.id"), Ok(None));
        assert_eq!(order_by(Some(" "), FIELDS, "a.id"), Ok(None));
        assert_eq!(
            order_by(Some("-updatedAt,name"), FIELDS, "a.id").unwrap(),
            Some("a.updated_at DESC NULLS LAST, lower(a.name) ASC NULLS LAST, a.id".to_owned())
        );
    }

    #[test]
    fn refuses_unknown_fields() {
        for spec in ["id; DROP TABLE assets", "--name", "name,", "a.name"] {
            assert!(order_by(Some(spec), FIELDS, "a.id").is_err(), "{spec}");
        }
    }
}
