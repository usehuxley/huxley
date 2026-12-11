//! An engine project's knowledge pages as files (ADR-127), the same in a
//! pack and in Git sync: `knowledge/<NN>-<slug>.md`, `NN` keeping the
//! project's order. Each starts with YAML frontmatter, its `title` (and its
//! `slug`, when the file's name doesn't say it), then the page's markdown,
//! byte for byte:
//!
//! ```text
//! ---
//! title: Conventions
//! ---
//! # Conventions
//! ```

use serde::{Deserialize, Serialize};

/// The folder pages go in, in a pack or a project's folder.
pub const FOLDER: &str = "knowledge";

/// A page as its file says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageFile {
    /// The number in its name: pages are in this order (then by slug).
    pub position: u32,
    pub slug: String,
    pub title: String,
    /// Markdown, as written after the frontmatter.
    pub body: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Frontmatter {
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    slug: Option<String>,
}

/// Whether `slug` can name a page: `^[a-z][a-z0-9-]{0,63}$`.
pub fn valid_slug(slug: &str) -> bool {
    (1..=64).contains(&slug.len())
        && slug.starts_with(|c: char| c.is_ascii_lowercase())
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The file name of the page at `index` (from 0) of `count`, with two
/// digits at least, and more when there are more pages than two hold, so
/// names sort in order.
pub fn file_name(index: usize, count: usize, slug: &str) -> String {
    let width = count.to_string().len().max(2);
    format!("{:0width$}-{slug}.md", index + 1)
}

/// A page's file: its frontmatter, then its body as it is.
pub fn render(title: &str, body: &str) -> String {
    let front = serde_saphyr::to_string(&Frontmatter {
        title: title.to_owned(),
        slug: None,
    })
    .unwrap_or_else(|_| format!("title: {title:?}\n"));
    format!("---\n{front}---\n{body}")
}

/// The position and slug a page file's name gives: `03-conventions.md`.
pub fn parse_name(name: &str) -> Result<(u32, String), String> {
    let stem = name
        .strip_suffix(".md")
        .ok_or_else(|| format!("{name}: a knowledge page is a .md file"))?;
    let (number, slug) = stem
        .split_once('-')
        .ok_or_else(|| format!("{name}: name it <number>-<slug>.md, like 01-overview.md"))?;
    let position = number
        .parse::<u32>()
        .ok()
        .filter(|_| !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()))
        .ok_or_else(|| format!("{name}: name it <number>-<slug>.md, like 01-overview.md"))?;
    Ok((position, slug.to_owned()))
}

/// Reads a page file named `name` (without its folder).
pub fn parse(name: &str, text: &str) -> Result<PageFile, String> {
    let (position, from_name) = parse_name(name)?;
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
        .ok_or_else(|| format!("{name}: start it with frontmatter (---, title: ..., ---)"))?;
    let (front, body) = split_frontmatter(rest)
        .ok_or_else(|| format!("{name}: its frontmatter has no closing ---"))?;
    let front: Frontmatter = serde_saphyr::from_str(front)
        .map_err(|e| format!("{name}: its frontmatter isn't valid: {e}"))?;
    let slug = front.slug.unwrap_or(from_name);
    if !valid_slug(&slug) {
        return Err(format!(
            "{name}: {slug:?} isn't a slug (a lowercase letter, then lowercase letters, digits or dashes)"
        ));
    }
    let title = front.title.trim().to_owned();
    if title.is_empty() {
        return Err(format!("{name}: its title is empty"));
    }
    Ok(PageFile {
        position,
        slug,
        title,
        body: body.to_owned(),
    })
}

/// The frontmatter and what follows its closing `---` line.
fn split_frontmatter(rest: &str) -> Option<(&str, &str)> {
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end_matches(['\n', '\r']) == "---" {
            return Some((&rest[..at], &rest[at + line.len()..]));
        }
        at += line.len();
    }
    // A closing line with nothing after it.
    (rest[at..].trim_end() == "---").then(|| (&rest[..at], ""))
}

/// Reads a project's page files (name without folder, text), in order:
/// by their numbers, then slugs. A slug twice is an error.
pub fn parse_all<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<Vec<PageFile>, String> {
    let mut pages = files
        .into_iter()
        .map(|(name, text)| parse(name, text))
        .collect::<Result<Vec<_>, _>>()?;
    pages.sort_by(|a, b| (a.position, &a.slug).cmp(&(b.position, &b.slug)));
    let mut seen = std::collections::BTreeSet::new();
    for page in &pages {
        if !seen.insert(page.slug.as_str()) {
            return Err(format!("two knowledge pages are {:?}", page.slug));
        }
    }
    Ok(pages)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_round_trip() {
        let text = render("Conventions: how we work", "# Conventions\n\n- one\n");
        assert_eq!(
            text,
            "---\ntitle: \"Conventions: how we work\"\n---\n# Conventions\n\n- one\n"
        );
        let page = parse("02-conventions.md", &text).unwrap();
        assert_eq!(page.position, 2);
        assert_eq!(page.slug, "conventions");
        assert_eq!(page.title, "Conventions: how we work");
        assert_eq!(page.body, "# Conventions\n\n- one\n");
        // An empty body, and a body that has its own --- rules.
        assert_eq!(parse("01-a.md", &render("A", "")).unwrap().body, "");
        let ruled = render("A", "one\n---\ntwo\n");
        assert_eq!(parse("01-a.md", &ruled).unwrap().body, "one\n---\ntwo\n");
    }

    #[test]
    fn names_keep_the_order() {
        assert_eq!(file_name(0, 2, "overview"), "01-overview.md");
        assert_eq!(file_name(9, 120, "x"), "010-x.md");
        assert_eq!(parse_name("010-x.md").unwrap(), (10, "x".to_owned()));
        for bad in ["overview.md", "1-a.txt", "-a.md", "x1-a.md"] {
            assert!(parse_name(bad).is_err(), "{bad}");
        }
        // The frontmatter's slug wins over the name's.
        let page = parse("01-whatever.md", "---\ntitle: A\nslug: notes\n---\nhi\n").unwrap();
        assert_eq!(page.slug, "notes");
        assert!(parse("01-a.md", "no frontmatter").is_err());
        assert!(parse("01-a.md", "---\ntitle: A\n").is_err());
        assert!(parse("01-Bad.md", "---\ntitle: A\n---\n").is_err());
        assert!(parse("01-a.md", "---\ntitle: A\nother: 1\n---\n").is_err());
    }

    #[test]
    fn pages_are_ordered_and_unique() {
        let a = render("A", "a");
        let b = render("B", "b");
        let pages = parse_all([("02-b.md", b.as_str()), ("01-a.md", a.as_str())]).unwrap();
        assert_eq!(
            pages.iter().map(|p| p.slug.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert!(parse_all([("01-a.md", a.as_str()), ("02-a.md", b.as_str())]).is_err());
    }
}
