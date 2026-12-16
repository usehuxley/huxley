//! Reading back the PDFs Huxley writes, for tests: their objects, and the
//! text of each page as a PDF reader extracts it (through each font's
//! `ToUnicode` map). Only for the files Huxley's writers make (a
//! cross-reference table, one-line dictionaries, one `BT … Tj ET` a line).

use std::collections::HashMap;
use std::io::Read as _;

/// A file's objects: number → (dictionary, decompressed stream).
pub type Objects = HashMap<usize, (String, Vec<u8>)>;

/// The file's objects, through its cross-reference table: number →
/// (dictionary, decompressed stream).
pub fn objects(pdf: &[u8]) -> Objects {
    let tail = String::from_utf8_lossy(&pdf[pdf.len() - 40..]).into_owned();
    let xref: usize = tail
        .split("startxref\n")
        .nth(1)
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let table = String::from_utf8_lossy(&pdf[xref..]).into_owned();
    let mut lines = table.lines().skip(1);
    let count: usize = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    lines.next(); // the free entry
    let mut out = HashMap::new();
    for n in 1..count {
        let offset: usize = lines.next().unwrap()[..10].parse().unwrap();
        let body = &pdf[offset..];
        assert!(
            body.starts_with(format!("{n} 0 obj\n").as_bytes()),
            "object {n}'s offset is wrong"
        );
        let body = &body[body.iter().position(|b| *b == b'\n').unwrap() + 1..];
        let dict_end = body.iter().position(|b| *b == b'\n').unwrap();
        let dict = String::from_utf8_lossy(&body[..dict_end]).into_owned();
        let rest = &body[dict_end + 1..];
        let data = if rest.starts_with(b"stream\n") {
            let len: usize = dict
                .split("/Length ")
                .nth(1)
                .unwrap()
                .split(' ')
                .next()
                .unwrap()
                .parse()
                .unwrap();
            let data = &rest[7..7 + len];
            if dict.contains("/FlateDecode") && !dict.contains("/Subtype /Image") {
                let mut out = Vec::new();
                flate2::read::ZlibDecoder::new(data)
                    .read_to_end(&mut out)
                    .unwrap();
                out
            } else {
                data.to_vec()
            }
        } else {
            Vec::new()
        };
        out.insert(n, (dict, data));
    }
    out
}

/// The object number `key` refers to in `dict` (`/Key 12 0 R`).
pub fn reference(dict: &str, key: &str) -> usize {
    dict.split(&format!("{key} "))
        .nth(1)
        .and_then(|r| r.split(' ').next())
        .unwrap_or_else(|| panic!("no {key} in {dict}"))
        .parse()
        .unwrap()
}

fn hex_units(hex: &str) -> Vec<u16> {
    (0..hex.len() / 4)
        .map(|i| u16::from_str_radix(&hex[i * 4..i * 4 + 4], 16).unwrap())
        .collect()
}

/// The `ToUnicode` `CMap`'s CID → text.
fn cmap(data: &[u8]) -> HashMap<u16, String> {
    let text = String::from_utf8(data.to_vec()).unwrap();
    let mut map = HashMap::new();
    for section in text.split("beginbfchar").skip(1) {
        let section = section.split("endbfchar").next().unwrap();
        for line in section.lines().filter(|l| l.starts_with('<')) {
            let mut parts = line.split(['<', '>', ' ']).filter(|p| !p.is_empty());
            let cid = u16::from_str_radix(parts.next().unwrap(), 16).unwrap();
            let units = hex_units(parts.next().unwrap());
            map.insert(cid, String::from_utf16(&units).unwrap());
        }
    }
    map
}

/// The text of every page, as a PDF reader extracts it: each shown
/// string's CIDs through its font's `ToUnicode` map, one line per
/// string. Every font must be an embedded `Identity-H` one.
pub fn extract(pdf: &[u8]) -> (Vec<String>, Objects) {
    let objects = objects(pdf);
    let pages = &objects[&2].0;
    let kids: Vec<usize> = pages
        .split("/Kids [")
        .nth(1)
        .unwrap()
        .split(" 0 R")
        .filter_map(|k| k.trim().parse().ok())
        .collect();
    let mut out = Vec::new();
    for kid in kids {
        let page = &objects[&kid].0;
        let fonts = page
            .split("/Font << ")
            .nth(1)
            .unwrap()
            .split(">>")
            .next()
            .unwrap();
        let mut maps = HashMap::new();
        let mut words = fonts.split_whitespace();
        while let Some(name) = words.next() {
            let n: usize = words.next().unwrap().parse().unwrap();
            words.next(); // 0
            words.next(); // R
            let type0 = &objects[&n].0;
            assert!(type0.contains("/Encoding /Identity-H"), "{type0}");
            maps.insert(
                name.to_owned(),
                cmap(&objects[&reference(type0, "/ToUnicode")].1),
            );
        }
        let content = String::from_utf8(objects[&reference(page, "/Contents")].1.clone()).unwrap();
        for line in content.lines().filter(|l| l.starts_with("BT ")) {
            let font = line
                .split(" Tf")
                .next()
                .unwrap()
                .rsplit(' ')
                .nth(1)
                .unwrap();
            let hex = line.split('<').nth(1).unwrap().split('>').next().unwrap();
            let map = &maps[font];
            out.push(hex_units(hex).iter().map(|cid| map[cid].as_str()).collect());
        }
    }
    (out, objects)
}

/// The embedded font files (decompressed) and their `/FontName`s, which
/// must all be subsets (`ABCDEF+NotoSans…`).
pub fn embedded_subsets(objects: &Objects) -> (Vec<&[u8]>, Vec<String>) {
    let files = objects
        .values()
        .filter(|(d, _)| d.contains("/Length1 "))
        .map(|(_, data)| data.as_slice())
        .collect();
    let names = objects
        .values()
        .map(|(d, _)| d)
        .filter(|d| d.contains("/FontDescriptor") && d.contains("/FontName"))
        .map(|d| {
            let name = d
                .split("/FontName /")
                .nth(1)
                .unwrap()
                .split(' ')
                .next()
                .unwrap()
                .to_owned();
            let (tag, base) = name.split_once('+').unwrap();
            assert!(
                tag.len() == 6 && tag.chars().all(|c| c.is_ascii_uppercase()),
                "{name}"
            );
            assert!(base.starts_with("NotoSans"), "{name}");
            name
        })
        .collect();
    (files, names)
}
