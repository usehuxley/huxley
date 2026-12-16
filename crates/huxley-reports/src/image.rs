//! Images from `data:` URLs: JPEG goes into the PDF as is; PNG's
//! compressed samples go in with their predictors, except with
//! transparency, where the samples are unfiltered and split into color and
//! an alpha mask.

use std::io::Read as _;

use base64::Engine as _;

use crate::pdf::{Image, ImageColor, ImageData};

/// Largest image accepted, in bytes (decoded).
pub const MAX_IMAGE_BYTES: usize = 2 * 1024 * 1024;
/// Most pixels an image may have (both sides multiplied).
const MAX_PIXELS: u64 = 25_000_000;

/// An image from a `data:image/png;base64,…` or `data:image/jpeg;…` URL.
///
/// # Errors
/// Why the image can't be used, in words.
pub fn from_data_url(url: &str) -> Result<Image, String> {
    let rest = url
        .trim()
        .strip_prefix("data:")
        .ok_or("images are data: URLs (PNG or JPEG)")?;
    let (meta, data) = rest.split_once(',').ok_or("not a data: URL")?;
    if !meta.ends_with(";base64") {
        return Err("the image must be base64".into());
    }
    if data.len() > MAX_IMAGE_BYTES * 4 / 3 + 4 {
        return Err("the image is larger than 2 MB".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.trim().replace(['\n', '\r', ' '], ""))
        .map_err(|_| "the image's base64 is broken")?;
    let mut image = decode(&bytes)?;
    image.source = Some(url.trim().to_owned());
    Ok(image)
}

/// An image from a PNG or JPEG file's bytes.
///
/// # Errors
/// Why the image can't be used, in words.
pub fn decode(bytes: &[u8]) -> Result<Image, String> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err("the image is larger than 2 MB".into());
    }
    if bytes.starts_with(&[0xff, 0xd8]) {
        jpeg(bytes)
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(bytes)
    } else {
        Err("only PNG and JPEG images can be used".into())
    }
}

fn check_size(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err("the image's size isn't usable".into());
    }
    Ok(())
}

fn jpeg(bytes: &[u8]) -> Result<Image, String> {
    let broken = || "the JPEG is broken".to_owned();
    let mut i = 2;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xff {
            return Err(broken());
        }
        let marker = bytes[i + 1];
        if marker == 0xff {
            i += 1;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]));
        // Start of frame: baseline, extended or progressive (not lossless
        // or arithmetic, which readers rarely support).
        if matches!(marker, 0xc0..=0xc2) {
            let f = bytes.get(i + 4..i + 2 + len).ok_or_else(broken)?;
            if f.len() < 6 {
                return Err(broken());
            }
            let height = u32::from(u16::from_be_bytes([f[1], f[2]]));
            let width = u32::from(u16::from_be_bytes([f[3], f[4]]));
            let components = f[5];
            if !matches!(components, 1 | 3 | 4) {
                return Err(broken());
            }
            check_size(width, height)?;
            return Ok(Image {
                width,
                height,
                data: ImageData::Jpeg { components },
                bytes: bytes.to_vec(),
                source: None,
            });
        }
        if matches!(marker, 0xc3 | 0xc5..=0xcf) && marker != 0xc8 && marker != 0xcc {
            return Err("this kind of JPEG isn't supported".into());
        }
        i += 2 + len;
    }
    Err(broken())
}

struct Png<'a> {
    width: u32,
    height: u32,
    bits: u8,
    color_type: u8,
    palette: Option<&'a [u8]>,
    idat: Vec<u8>,
}

fn png_chunks(bytes: &[u8]) -> Result<Png<'_>, String> {
    let broken = || "the PNG is broken".to_owned();
    let mut i = 8;
    let mut header = None;
    let mut palette = None;
    let mut idat = Vec::new();
    while i + 8 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        let len = usize::try_from(len).map_err(|_| broken())?;
        let kind = &bytes[i + 4..i + 8];
        let data = bytes.get(i + 8..i + 8 + len).ok_or_else(broken)?;
        match kind {
            b"IHDR" if data.len() == 13 => {
                header = Some((
                    u32::from_be_bytes([data[0], data[1], data[2], data[3]]),
                    u32::from_be_bytes([data[4], data[5], data[6], data[7]]),
                    data[8],
                    data[9],
                    data[12],
                ));
            }
            b"PLTE" => palette = Some(data),
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
        i += 12 + len;
    }
    let (width, height, bits, color_type, interlace) = header.ok_or_else(broken)?;
    if interlace != 0 {
        return Err("interlaced PNGs aren't supported: save it without interlacing".into());
    }
    check_size(width, height)?;
    Ok(Png {
        width,
        height,
        bits,
        color_type,
        palette,
        idat,
    })
}

fn png(bytes: &[u8]) -> Result<Image, String> {
    let p = png_chunks(bytes)?;
    let unsupported = || "this kind of PNG isn't supported".to_owned();
    match (p.color_type, p.bits) {
        (0, 1 | 2 | 4 | 8 | 16) | (2, 8 | 16) => Ok(Image {
            width: p.width,
            height: p.height,
            data: ImageData::Flate {
                color: if p.color_type == 0 {
                    ImageColor::Gray
                } else {
                    ImageColor::Rgb
                },
                bits: p.bits,
                png_predictor: true,
                alpha: None,
            },
            bytes: p.idat,
            source: None,
        }),
        (3, 1 | 2 | 4 | 8) => {
            let palette = p.palette.ok_or_else(unsupported)?;
            if palette.is_empty() || palette.len() % 3 != 0 {
                return Err(unsupported());
            }
            Ok(Image {
                width: p.width,
                height: p.height,
                data: ImageData::Flate {
                    color: ImageColor::Indexed(palette.to_vec()),
                    bits: p.bits,
                    png_predictor: true,
                    alpha: None,
                },
                bytes: p.idat,
                source: None,
            })
        }
        (4 | 6, 8 | 16) => with_alpha(&p),
        _ => Err(unsupported()),
    }
}

/// Splits gray-alpha or RGBA samples into color and an alpha mask.
fn with_alpha(p: &Png<'_>) -> Result<Image, String> {
    let broken = || "the PNG is broken".to_owned();
    let channels: usize = if p.color_type == 4 { 2 } else { 4 };
    let sample = usize::from(p.bits / 8);
    let bpp = channels * sample;
    let width = usize::try_from(p.width).map_err(|_| broken())?;
    let height = usize::try_from(p.height).map_err(|_| broken())?;
    let stride = width * bpp;
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(&p.idat[..])
        .take(u64::try_from((stride + 1) * height).unwrap_or(u64::MAX) + 1)
        .read_to_end(&mut raw)
        .map_err(|_| broken())?;
    if raw.len() < (stride + 1) * height {
        return Err(broken());
    }
    let mut prev = vec![0u8; stride];
    let mut color = Vec::with_capacity(width * height * (channels - 1) * sample);
    let mut alpha = Vec::with_capacity(width * height * sample);
    for row in 0..height {
        let start = row * (stride + 1);
        let filter = raw[start];
        let mut line = raw[start + 1..start + 1 + stride].to_vec();
        unfilter(filter, &mut line, &prev, bpp).ok_or_else(broken)?;
        for px in line.chunks_exact(bpp) {
            let split = (channels - 1) * sample;
            color.extend_from_slice(&px[..split]);
            alpha.extend_from_slice(&px[split..]);
        }
        prev = line;
    }
    Ok(Image {
        width: p.width,
        height: p.height,
        data: ImageData::Flate {
            color: if channels == 2 {
                ImageColor::Gray
            } else {
                ImageColor::Rgb
            },
            bits: p.bits,
            png_predictor: false,
            alpha: Some(compress(&alpha)),
        },
        bytes: compress(&color),
        source: None,
    })
}

fn compress(data: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = z.write_all(data);
    z.finish().unwrap_or_default()
}

/// Undoes a PNG scanline filter in place.
fn unfilter(filter: u8, line: &mut [u8], prev: &[u8], bpp: usize) -> Option<()> {
    match filter {
        0 => {}
        1 => {
            for i in bpp..line.len() {
                line[i] = line[i].wrapping_add(line[i - bpp]);
            }
        }
        2 => {
            for (b, up) in line.iter_mut().zip(prev) {
                *b = b.wrapping_add(*up);
            }
        }
        3 => {
            for i in 0..line.len() {
                let left = if i >= bpp {
                    u16::from(line[i - bpp])
                } else {
                    0
                };
                let avg = u8::try_from(u16::midpoint(left, u16::from(prev[i]))).unwrap_or(0);
                line[i] = line[i].wrapping_add(avg);
            }
        }
        4 => {
            for i in 0..line.len() {
                let a = if i >= bpp {
                    i16::from(line[i - bpp])
                } else {
                    0
                };
                let b = i16::from(prev[i]);
                let c = if i >= bpp {
                    i16::from(prev[i - bpp])
                } else {
                    0
                };
                let p = a + b - c;
                let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
                let predictor = if pa <= pb && pa <= pc {
                    a
                } else if pb <= pc {
                    b
                } else {
                    c
                };
                line[i] = line[i].wrapping_add(u8::try_from(predictor).unwrap_or(0));
            }
        }
        _ => return None,
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(kind: &[u8], data: &[u8]) -> Vec<u8> {
        let mut c = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
        c.extend_from_slice(kind);
        c.extend_from_slice(data);
        c.extend_from_slice(&[0, 0, 0, 0]); // CRC (not checked)
        c
    }

    fn png_file(color_type: u8, rows: &[u8]) -> Vec<u8> {
        let mut f = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&2u32.to_be_bytes());
        ihdr.extend_from_slice(&1u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, color_type, 0, 0, 0]);
        f.extend(chunk(b"IHDR", &ihdr));
        f.extend(chunk(b"IDAT", &compress(rows)));
        f.extend(chunk(b"IEND", &[]));
        f
    }

    #[test]
    fn rgb_png_keeps_its_samples() {
        let file = png_file(2, &[0, 255, 0, 0, 0, 0, 255]);
        let img = decode(&file).unwrap();
        assert_eq!((img.width, img.height), (2, 1));
        assert!(matches!(
            img.data,
            ImageData::Flate {
                png_predictor: true,
                alpha: None,
                ..
            }
        ));
    }

    #[test]
    fn rgba_png_splits_out_alpha() {
        // Sub filter: the second pixel adds to the first.
        let file = png_file(6, &[1, 10, 20, 30, 255, 1, 1, 1, 0]);
        let img = decode(&file).unwrap();
        let ImageData::Flate { alpha: Some(a), .. } = &img.data else {
            panic!("alpha expected");
        };
        let mut alpha = Vec::new();
        flate2::read::ZlibDecoder::new(&a[..])
            .read_to_end(&mut alpha)
            .unwrap();
        assert_eq!(alpha, vec![255, 255]);
        let mut color = Vec::new();
        flate2::read::ZlibDecoder::new(&img.bytes[..])
            .read_to_end(&mut color)
            .unwrap();
        assert_eq!(color, vec![10, 20, 30, 11, 21, 31]);
    }

    #[test]
    fn jpeg_size_comes_from_its_frame() {
        let mut f = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0];
        f.extend_from_slice(&[0xff, 0xc0, 0, 11, 8, 0, 3, 0, 5, 3, 1, 0x11, 0]);
        let img = decode(&f).unwrap();
        assert_eq!((img.width, img.height), (5, 3));
        assert!(from_data_url("https://example.com/x.png").is_err());
        assert!(decode(b"GIF89a").is_err());
    }
}
