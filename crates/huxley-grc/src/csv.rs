//! Reads a framework from CSV (RFC 4180: quoted fields may hold commas,
//! quotes as `""`, and line breaks).
//!
//! The first row names the columns, in any order and case: `ref`
//! (required), `title`, `statement`, `guidance`, `kind`, `parent` (the
//! `ref` of a row above it) and `assessable` (`yes`/`no`). The key, name
//! and version come from the import's settings, since a CSV has nowhere
//! to say them.

use std::collections::HashMap;

use crate::format::{FORMAT, Framework, Requirement};
use crate::{GrcError, GrcResult};

fn bad(message: impl Into<String>) -> GrcError {
    GrcError::invalid("file", message)
}

/// Splits CSV text into rows of fields.
pub fn rows(text: &str) -> GrcResult<Vec<Vec<String>>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    let mut any = false;
    while let Some(c) = chars.next() {
        any = true;
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => quoted = false,
                _ => field.push(c),
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => quoted = true,
            ',' => row.push(std::mem::take(&mut field)),
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\r' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
                any = false;
            }
            _ => field.push(c),
        }
    }
    if quoted {
        return Err(bad("a quoted field isn't closed"));
    }
    if any {
        row.push(field);
        rows.push(row);
    }
    rows.retain(|r| r.iter().any(|f| !f.trim().is_empty()));
    Ok(rows)
}

fn yes_no(value: &str, line: usize) -> GrcResult<Option<bool>> {
    match value.trim().to_ascii_lowercase().as_str() {
        "" => Ok(None),
        "yes" | "y" | "true" | "1" => Ok(Some(true)),
        "no" | "n" | "false" | "0" => Ok(Some(false)),
        other => Err(bad(format!(
            "row {line}: assessable is {other:?}; use yes or no"
        ))),
    }
}

pub fn read(text: &str) -> GrcResult<Framework> {
    let mut all = rows(text)?.into_iter();
    let header: Vec<String> = all
        .next()
        .ok_or_else(|| bad("the file is empty"))?
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();
    let col = |name: &str| header.iter().position(|h| h == name);
    let reference = col("ref")
        .or_else(|| col("id"))
        .ok_or_else(|| bad("the first row needs a ref column"))?;
    let (title, statement, guidance, kind, parent, assessable) = (
        col("title"),
        col("statement"),
        col("guidance"),
        col("kind"),
        col("parent"),
        col("assessable"),
    );
    // Rows in order, with each one's parent index.
    let mut items: Vec<(Requirement, Option<usize>)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for (n, row) in all.enumerate() {
        let line = n + 2;
        let get = |i: Option<usize>| {
            i.and_then(|i| row.get(i))
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let r = get(Some(reference)).ok_or_else(|| bad(format!("row {line} has no ref")))?;
        let up = match get(parent) {
            None => None,
            Some(p) => Some(
                *index
                    .get(&p)
                    .ok_or_else(|| bad(format!("row {line}: parent {p} isn't a row above it")))?,
            ),
        };
        let req = Requirement {
            reference: r.clone(),
            title: get(title),
            kind: get(kind),
            statement: get(statement),
            guidance: get(guidance),
            assessable: yes_no(&get(assessable).unwrap_or_default(), line)?,
            children: Vec::new(),
        };
        if index.insert(r.clone(), items.len()).is_some() {
            return Err(bad(format!("row {line}: {r} is there twice")));
        }
        items.push((req, up));
    }
    if items.is_empty() {
        return Err(bad("the file has no requirements"));
    }
    // Attach children to parents, last first, so indexes stay valid.
    let mut slots: Vec<Option<Requirement>> = Vec::with_capacity(items.len());
    let mut parents = Vec::with_capacity(items.len());
    for (req, up) in items {
        slots.push(Some(req));
        parents.push(up);
    }
    for i in (0..slots.len()).rev() {
        if let Some(p) = parents[i] {
            let child = slots[i].take().expect("each row is taken once");
            slots[p]
                .as_mut()
                .expect("parents come before their children")
                .children
                .insert(0, child);
        }
    }
    Ok(Framework {
        format: FORMAT.to_owned(),
        key: String::new(),
        name: String::new(),
        version: String::new(),
        publisher: None,
        description: None,
        url: None,
        licence: None,
        profiles: Vec::new(),
        requirements: slots.into_iter().flatten().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::{Overrides, read as read_any};

    #[test]
    fn splits_quoted_fields() {
        let r = rows("a,b\r\n\"x, \"\"y\"\"\",\"two\nlines\"\n\n").unwrap();
        assert_eq!(r, [vec!["a", "b"], vec!["x, \"y\"", "two\nlines"]]);
        assert!(rows("\"open").is_err());
    }

    #[test]
    fn builds_the_tree_from_parents() {
        let text = "Ref,Title,Statement,Parent,Assessable\nA,Access,,,no\nA.1,,Use MFA.,A,\nA.2,Reviews,,A,yes\nB,Backups,Back up daily.,,\n";
        let (f, flat) = read_any(
            text.as_bytes(),
            &Overrides {
                key: Some("mine".into()),
                name: Some("Mine".into()),
                version: Some("1".into()),
                ..Overrides::default()
            },
        )
        .unwrap();
        assert_eq!(f.requirements.len(), 2);
        let refs: Vec<_> = flat
            .iter()
            .map(|r| (r.reference.as_str(), r.depth, r.assessable))
            .collect();
        assert_eq!(
            refs,
            [
                ("A", 0, false),
                ("A.1", 1, true),
                ("A.2", 1, true),
                ("B", 0, true)
            ]
        );
    }

    #[test]
    fn needs_identity_and_known_parents() {
        let none = Overrides::default();
        assert!(read_any(b"ref,title\nA,x\n", &none).is_err());
        assert!(read("ref,parent,title\nA.1,A,x\n").is_err());
        assert!(read("title\nx\n").is_err());
    }
}
