//! The designer's blocks compiled to a template: report markup with
//! minijinja in it. This is what the designer's code view shows, and what
//! "Edit as code" starts from.

use std::fmt::Write as _;

use crate::doc::{Block, ChartKind, TableColumn, TextStyle};

/// Escapes literal text for markup.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Text that may hold minijinja: the literal parts escaped (with
/// `**bold**` and new lines turned into markup when `rich`), the `{{ }}`
/// and `{% %}` parts kept.
fn text(source: &str, rich: bool) -> String {
    let mut out = String::new();
    let mut rest = source;
    let mut bold = false;
    let literal = |s: &str, out: &mut String, bold: &mut bool| {
        if !rich {
            out.push_str(&escape(s));
            return;
        }
        let parts: Vec<&str> = s.split("**").collect();
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                out.push_str(if *bold { "</b>" } else { "<b>" });
                *bold = !*bold;
            }
            out.push_str(&escape(part).replace('\n', "<br/>"));
        }
    };
    loop {
        let next = ["{{", "{%", "{#"]
            .iter()
            .filter_map(|d| rest.find(d).map(|i| (i, *d)))
            .min_by_key(|(i, _)| *i);
        let Some((at, open)) = next else {
            literal(rest, &mut out, &mut bold);
            break;
        };
        literal(&rest[..at], &mut out, &mut bold);
        let close = match open {
            "{{" => "}}",
            "{%" => "%}",
            _ => "#}",
        };
        let Some(end) = rest[at + 2..].find(close) else {
            // Unclosed: left for minijinja to report.
            out.push_str(&rest[at..]);
            break;
        };
        out.push_str(&rest[at..at + 2 + end + 2]);
        rest = &rest[at + 2 + end + 2..];
    }
    if bold {
        out.push_str("</b>");
    }
    out
}

fn attr(out: &mut String, name: &str, value: Option<impl std::fmt::Display>) {
    if let Some(v) = value {
        let _ = write!(out, " {name}=\"{}\"", escape(&v.to_string()));
    }
}

fn style_attrs(style: Option<&TextStyle>) -> String {
    let mut out = String::new();
    if let Some(s) = style {
        attr(&mut out, "align", s.align.as_ref());
        attr(&mut out, "size", s.size);
        attr(&mut out, "color", s.color.as_ref());
        attr(&mut out, "bold", s.bold);
        attr(&mut out, "italic", s.italic);
        attr(&mut out, "font", s.font.as_ref());
    }
    out
}

fn widths(columns: &[TableColumn]) -> String {
    columns
        .iter()
        .map(|c| {
            let w = c.width.unwrap_or(1.0);
            let s = format!("{w:.2}");
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn indent(depth: usize) -> String {
    "  ".repeat(depth)
}

fn blocks(out: &mut String, list: &[Block], depth: usize) {
    for b in list {
        block(out, b, depth);
    }
}

#[allow(clippy::too_many_lines)] // one arm per block type
fn block(out: &mut String, b: &Block, depth: usize) {
    let pad = indent(depth);
    match b {
        Block::Heading {
            text: t,
            level,
            style,
        } => {
            let tag = format!("h{}", level.unwrap_or(1).clamp(1, 3));
            let _ = writeln!(
                out,
                "{pad}<{tag}{}>{}</{tag}>",
                style_attrs(style.as_ref()),
                text(t, false)
            );
        }
        Block::Text { text: t, style } => {
            let _ = writeln!(
                out,
                "{pad}<p{}>{}</p>",
                style_attrs(style.as_ref()),
                text(t, true)
            );
        }
        Block::Table {
            source,
            columns,
            header,
            border,
            stripe,
            empty,
            style,
        } => {
            let mut a = format!(" widths=\"{}\"", widths(columns));
            attr(&mut a, "border", border.as_ref());
            attr(&mut a, "stripe", stripe.as_ref());
            a.push_str(&style_attrs(style.as_ref()));
            let _ = writeln!(out, "{pad}<table{a}>");
            if header.unwrap_or(true) {
                let _ = write!(out, "{pad}  <tr>");
                for c in columns {
                    let mut ca = String::new();
                    attr(&mut ca, "align", c.align.as_ref());
                    let _ = write!(out, "<th{ca}>{}</th>", text(&c.label, false));
                }
                out.push_str("</tr>\n");
            }
            let _ = writeln!(out, "{pad}  {{% for row in {} %}}", source.trim());
            let _ = write!(out, "{pad}  <tr>");
            for c in columns {
                let mut ca = String::new();
                attr(&mut ca, "align", c.align.as_ref());
                let _ = write!(out, "<td{ca}>{}</td>", text(&c.value, false));
            }
            out.push_str("</tr>\n");
            if let Some(e) = empty {
                let _ = writeln!(out, "{pad}  {{% else %}}");
                let _ = writeln!(
                    out,
                    "{pad}  <tr><td colspan=\"{}\">{}</td></tr>",
                    columns.len(),
                    text(e, false)
                );
            }
            let _ = writeln!(out, "{pad}  {{% endfor %}}");
            let _ = writeln!(out, "{pad}</table>");
        }
        Block::Chart {
            chart,
            source,
            label,
            value,
            title,
            height,
        } => {
            let mut a = format!(
                " type=\"{}\"",
                match chart {
                    ChartKind::Bar => "bar",
                    ChartKind::Line => "line",
                    ChartKind::Pie => "pie",
                }
            );
            if let Some(t) = title {
                let _ = write!(a, " title=\"{}\"", text(t, false));
            }
            attr(&mut a, "height", *height);
            let _ = writeln!(out, "{pad}<chart{a}>");
            let _ = writeln!(
                out,
                "{pad}  {{% for row in {} %}}<point label=\"{}\" value=\"{}\"/>{{% endfor %}}",
                source.trim(),
                text(label, false),
                text(value, false)
            );
            let _ = writeln!(out, "{pad}</chart>");
        }
        Block::Image {
            src,
            width,
            height,
            align,
            optional,
        } => {
            let mut a = String::new();
            attr(&mut a, "width", *width);
            attr(&mut a, "height", *height);
            attr(&mut a, "align", align.as_ref());
            if *optional {
                a.push_str(" optional=\"true\"");
            }
            let _ = writeln!(out, "{pad}<img src=\"{}\"{a}/>", text(src, false));
        }
        Block::Columns { columns, gap } => {
            let mut a = String::new();
            attr(&mut a, "gap", *gap);
            let _ = writeln!(out, "{pad}<columns{a}>");
            for c in columns {
                let mut ca = String::new();
                attr(&mut ca, "width", c.width);
                let _ = writeln!(out, "{pad}  <column{ca}>");
                blocks(out, &c.blocks, depth + 2);
                let _ = writeln!(out, "{pad}  </column>");
            }
            let _ = writeln!(out, "{pad}</columns>");
        }
        Block::Section {
            when,
            repeat,
            name,
            background,
            border,
            padding,
            keep_together,
            blocks: inner,
        } => {
            let mut depth = depth;
            if let Some(w) = when {
                let _ = writeln!(out, "{}{{% if {} %}}", indent(depth), w.trim());
                depth += 1;
            }
            if let Some(r) = repeat {
                let _ = writeln!(
                    out,
                    "{}{{% for {} in {} %}}",
                    indent(depth),
                    name.as_deref().unwrap_or("item"),
                    r.trim()
                );
                depth += 1;
            }
            let boxed =
                background.is_some() || border.is_some() || padding.is_some() || *keep_together;
            if boxed {
                let mut a = String::new();
                attr(&mut a, "background", background.as_ref());
                attr(&mut a, "border", border.as_ref());
                attr(&mut a, "padding", *padding);
                if *keep_together {
                    a.push_str(" keep-together=\"true\"");
                }
                let _ = writeln!(out, "{}<div{a}>", indent(depth));
                blocks(out, inner, depth + 1);
                let _ = writeln!(out, "{}</div>", indent(depth));
            } else {
                blocks(out, inner, depth);
            }
            if repeat.is_some() {
                depth -= 1;
                let _ = writeln!(out, "{}{{% endfor %}}", indent(depth));
            }
            if when.is_some() {
                depth -= 1;
                let _ = writeln!(out, "{}{{% endif %}}", indent(depth));
            }
        }
        Block::Spacer { height } => {
            let mut a = String::new();
            attr(&mut a, "height", *height);
            let _ = writeln!(out, "{pad}<spacer{a}/>");
        }
        Block::Divider { color } => {
            let mut a = String::new();
            attr(&mut a, "color", color.as_ref());
            let _ = writeln!(out, "{pad}<hr{a}/>");
        }
        Block::PageBreak => {
            let _ = writeln!(out, "{pad}<page-break/>");
        }
        Block::PageNumber { format, style } => {
            let f = format.as_deref().unwrap_or("Page {page} of {pages}");
            let body = text(f, false)
                .replace("{page}", "<page-number/>")
                .replace("{pages}", "<page-count/>");
            let _ = writeln!(out, "{pad}<p{}>{body}</p>", style_attrs(style.as_ref()));
        }
        Block::Header { blocks: inner } | Block::Footer { blocks: inner } => {
            let tag = if matches!(b, Block::Header { .. }) {
                "header"
            } else {
                "footer"
            };
            let _ = writeln!(out, "{pad}<{tag}>");
            blocks(out, inner, depth + 1);
            let _ = writeln!(out, "{pad}</{tag}>");
        }
        Block::Block { key } => {
            let _ = writeln!(out, "{pad}{{% include \"block:{key}\" %}}");
        }
        Block::Markup { content } => {
            for line in content.lines() {
                let _ = writeln!(out, "{pad}{line}");
            }
        }
    }
}

/// A report's blocks as its template.
pub fn compile(list: &[Block]) -> String {
    let mut out = String::new();
    blocks(&mut out, list, 0);
    out
}

/// A report block's blocks as a template to include.
pub fn compile_fragment(list: &[Block]) -> String {
    compile(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_escapes_literals_and_keeps_jinja() {
        assert_eq!(
            text("a < b & **{{ x }}**\nnext", true),
            "a &lt; b &amp; <b>{{ x }}</b><br/>next"
        );
        assert_eq!(
            text("{% if a < b %}x{% endif %}", false),
            "{% if a < b %}x{% endif %}"
        );
        assert_eq!(text("**open", true), "<b>open</b>");
    }

    #[test]
    fn tables_and_sections_compile() {
        let blocks: Vec<Block> = serde_saphyr::from_str(
            "- type: table\n  source: record.lines\n  empty: Nothing\n  columns:\n    - { label: Item, value: '{{ row.name }}', width: 3 }\n    - { label: Total, value: '{{ row.total }}', align: right }\n- type: section\n  if: record.notes\n  padding: 6\n  blocks: [{ type: text, text: '{{ record.notes }}' }]\n- { type: block, key: company-header }\n",
        )
        .unwrap();
        let t = compile(&blocks);
        assert!(t.contains("<table widths=\"3,1\">"), "{t}");
        assert!(t.contains("{% for row in record.lines %}"));
        assert!(t.contains("<td align=\"right\">{{ row.total }}</td>"));
        assert!(t.contains("{% else %}"));
        assert!(t.contains("{% if record.notes %}"));
        assert!(t.contains("<div padding=\"6\">"));
        assert!(t.contains("{% include \"block:company-header\" %}"));
    }
}
