//! Minimal FITS reader / writer for 2-D images.
//!
//! Reads the first HDU holding a 2-D image (JWST/HST keep it in extension 1)
//! with BITPIX 8/16/32/64/-32/-64 and BSCALE/BZERO scaling, like astropy.
//! Writes a single primary HDU carrying the source header, in the source's
//! own data type: the stored pixel values are copied unchanged and only the
//! masked pixels are set to the stored value of 0 (with unsigned 16-bit
//! data, -32768 and BZERO 32768). A file whose scaling can't store an exact
//! 0 is written as 32-bit floats instead. The Python app writes the same.
//! Tile-compressed (fpack .fz) files are not supported.

use crate::grid::{Image, Mask};
use crate::io::{Provenance, ProvValue};
use anyhow::{Context, Result, bail};
use std::path::Path;

const BLOCK: usize = 2880;
const CARD: usize = 80;

pub struct FitsSource {
    /// Raw 80-byte header cards of the image HDU (without END).
    cards: Vec<Vec<u8>>,
    bitpix: i64,
    bscale: f64,
    bzero: f64,
    /// The image data exactly as stored (big-endian, `bitpix` type).
    data: Vec<u8>,
}

impl FitsSource {
    /// A numeric header keyword, e.g. EXPTIME.
    pub fn keyword_f64(&self, key: &str) -> Option<f64> {
        self.cards.iter().find(|c| card_key(c) == key).and_then(|c| num(card_value(c)))
    }
}

fn card_key(card: &[u8]) -> String {
    String::from_utf8_lossy(&card[..8.min(card.len())]).trim_end().to_string()
}

/// Value field of a "KEY     = value / comment" card (numbers and logicals).
fn card_value(card: &[u8]) -> Option<String> {
    if card.len() < 10 || &card[8..10] != b"= " {
        return None;
    }
    let s = String::from_utf8_lossy(&card[10..]).to_string();
    let s = s.trim_start();
    if let Some(rest) = s.strip_prefix('\'') {
        // quoted string ('' escapes a quote)
        let mut out = String::new();
        let mut chars = rest.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\'' {
                if chars.peek() == Some(&'\'') {
                    out.push('\'');
                    chars.next();
                } else {
                    break;
                }
            } else {
                out.push(c);
            }
        }
        return Some(out.trim_end().to_string());
    }
    Some(s.split('/').next().unwrap_or("").trim().to_string())
}

fn num(card_val: Option<String>) -> Option<f64> {
    card_val.and_then(|v| v.replace(['D', 'd'], "E").parse::<f64>().ok())
}

struct Hdu {
    cards: Vec<Vec<u8>>,
    data_start: usize,
    bitpix: i64,
    naxes: Vec<usize>,
    xtension: Option<String>,
}

fn parse_hdus(bytes: &[u8]) -> Result<Vec<Hdu>> {
    let mut hdus = Vec::new();
    let mut pos = 0usize;
    while pos + BLOCK <= bytes.len() {
        let mut cards = Vec::new();
        let mut end_found = false;
        let mut p = pos;
        while p + CARD <= bytes.len() {
            let card = &bytes[p..p + CARD];
            p += CARD;
            if card.starts_with(b"END") && card[3..].iter().all(|&b| b == b' ') {
                end_found = true;
                break;
            }
            cards.push(card.to_vec());
        }
        if !end_found {
            break;
        }
        let header_len = (p - pos).div_ceil(BLOCK) * BLOCK;
        let find = |k: &str| cards.iter().find(|c| card_key(c) == k).map(|c| card_value(c));
        let bitpix = num(find("BITPIX").flatten()).context("FITS header without BITPIX")? as i64;
        let naxis = num(find("NAXIS").flatten()).unwrap_or(0.0) as usize;
        let naxes: Vec<usize> = (1..=naxis)
            .map(|i| num(find(&format!("NAXIS{i}")).flatten()).unwrap_or(0.0) as usize)
            .collect();
        let pcount = num(find("PCOUNT").flatten()).unwrap_or(0.0) as usize;
        let gcount = num(find("GCOUNT").flatten()).unwrap_or(1.0) as usize;
        let xtension = find("XTENSION").flatten();
        let n: usize = if naxis == 0 { 0 } else { naxes.iter().product() };
        let data_len = (bitpix.unsigned_abs() as usize / 8) * gcount * (pcount + n);
        let data_start = pos + header_len;
        hdus.push(Hdu { cards, data_start, bitpix, naxes, xtension });
        pos = data_start + data_len.div_ceil(BLOCK) * BLOCK;
    }
    if hdus.is_empty() {
        bail!("not a FITS file (no header found)");
    }
    Ok(hdus)
}

pub fn read(path: &Path) -> Result<(Image, FitsSource)> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let hdus = parse_hdus(&bytes)?;
    let hdu = hdus
        .iter()
        .find(|h| {
            let n: usize = h.naxes.iter().product();
            let is_image = h.xtension.as_deref().is_none_or(|x| x.trim() == "IMAGE");
            is_image && n > 0 && h.naxes.iter().filter(|&&d| d > 1).count() == 2
        })
        .context("No 2-D image HDU found.")?;
    let dims: Vec<usize> = hdu.naxes.iter().copied().filter(|&d| d > 1).collect();
    let (w, h) = (dims[0], dims[1]);
    let find = |k: &str| hdu.cards.iter().find(|c| card_key(c) == k).map(|c| card_value(c)).flatten();
    let bscale = num(find("BSCALE")).unwrap_or(1.0);
    let bzero = num(find("BZERO")).unwrap_or(0.0);
    let n = w * h;
    let data = bytes
        .get(hdu.data_start..hdu.data_start + n * (hdu.bitpix.unsigned_abs() as usize / 8))
        .context("FITS file is truncated")?;
    let px = decode(hdu.bitpix, bscale, bzero, data)?;
    let src = FitsSource { cards: hdu.cards.clone(), bitpix: hdu.bitpix, bscale, bzero, data: data.to_vec() };
    Ok((Image::from_vec(w, h, px), src))
}

/// Physical pixel values (stored * BSCALE + BZERO) of FITS image data.
fn decode(bitpix: i64, bscale: f64, bzero: f64, data: &[u8]) -> Result<Vec<f32>> {
    let scale = |v: f64| (v * bscale + bzero) as f32;
    Ok(match bitpix {
        8 => data.iter().map(|&b| scale(b as f64)).collect(),
        16 => data.chunks_exact(2).map(|c| scale(i16::from_be_bytes([c[0], c[1]]) as f64)).collect(),
        32 => data.chunks_exact(4).map(|c| scale(i32::from_be_bytes(c.try_into().unwrap()) as f64)).collect(),
        64 => data.chunks_exact(8).map(|c| scale(i64::from_be_bytes(c.try_into().unwrap()) as f64)).collect(),
        -32 => data
            .chunks_exact(4)
            .map(|c| {
                let v = f32::from_be_bytes(c.try_into().unwrap());
                if bscale == 1.0 && bzero == 0.0 { v } else { scale(v as f64) }
            })
            .collect(),
        -64 => data.chunks_exact(8).map(|c| scale(f64::from_be_bytes(c.try_into().unwrap()))).collect(),
        b => bail!("unsupported BITPIX {b}"),
    })
}

/// The stored bytes that read back as exactly 0 for this data type and
/// scaling, or None when there are none (then the file is written as floats).
fn stored_zero(bitpix: i64, bscale: f64, bzero: f64) -> Option<Vec<u8>> {
    if bscale == 0.0 || !bscale.is_finite() || !bzero.is_finite() {
        return None;
    }
    let z = -bzero / bscale + 0.0; // + 0.0: never store a negative zero
    let int = |lo: f64, hi: f64| z.fract() == 0.0 && z >= lo && z <= hi && z * bscale + bzero == 0.0;
    match bitpix {
        8 if int(0.0, 255.0) => Some(vec![z as u8]),
        16 if int(i16::MIN as f64, i16::MAX as f64) => Some((z as i16).to_be_bytes().to_vec()),
        32 if int(i32::MIN as f64, i32::MAX as f64) => Some((z as i32).to_be_bytes().to_vec()),
        64 if int(i64::MIN as f64, i64::MAX as f64) => Some((z as i64).to_be_bytes().to_vec()),
        -32 if (z as f32) as f64 * bscale + bzero == 0.0 => Some((z as f32).to_be_bytes().to_vec()),
        -64 if z * bscale + bzero == 0.0 => Some(z.to_be_bytes().to_vec()),
        _ => None,
    }
}

fn pad_card(s: &str) -> Vec<u8> {
    let mut b: Vec<u8> = s.bytes().map(|c| if c.is_ascii() && !c.is_ascii_control() { c } else { b'?' }).collect();
    b.truncate(CARD);
    b.resize(CARD, b' ');
    b
}

fn value_card(key: &str, value: &str, comment: &str, is_string: bool) -> Vec<u8> {
    let field = if is_string {
        let quoted = format!("'{:<8}'", value.replace('\'', "''"));
        format!("{quoted:<20}")
    } else {
        format!("{value:>20}")
    };
    let mut s = format!("{key:<8}= {field}");
    if !comment.is_empty() {
        s.push_str(" / ");
        s.push_str(comment);
    }
    pad_card(&s)
}

fn prov_card(key: &str, value: &ProvValue, comment: &str) -> Vec<u8> {
    match value {
        ProvValue::Bool(b) => value_card(key, if *b { "T" } else { "F" }, comment, false),
        ProvValue::Int(i) => value_card(key, &i.to_string(), comment, false),
        ProvValue::Float(f) => value_card(key, &format_float(*f), comment, false),
        ProvValue::Str(s) => value_card(key, s, comment, true),
    }
}

/// Float formatting like astropy: always a decimal point, upper-case 'E'.
fn format_float(f: f64) -> String {
    let s = format!("{f:?}");
    if s.contains('e') {
        s.replace('e', "E")
    } else if s.contains('.') {
        s
    } else {
        format!("{s}.0")
    }
}

const STRUCTURAL: &[&str] = &[
    "SIMPLE", "XTENSION", "BITPIX", "NAXIS", "PCOUNT", "GCOUNT", "EXTEND", "BZERO", "BSCALE", "BLANK",
    "CHECKSUM", "DATASUM",
];

fn is_structural(key: &str) -> bool {
    STRUCTURAL.contains(&key)
        || (key.starts_with("NAXIS") && key[5..].chars().all(|c| c.is_ascii_digit()) && key.len() > 5)
}

/// Write the source frame with the `mask` pixels set to 0.
pub fn write(path: &Path, mask: &Mask, src: &FitsSource, prov: &Provenance) -> Result<()> {
    let zero = stored_zero(src.bitpix, src.bscale, src.bzero);
    let bitpix = if zero.is_some() { src.bitpix } else { -32 };
    let mut cards: Vec<Vec<u8>> = vec![
        value_card("SIMPLE", "T", "conforms to FITS standard", false),
        value_card("BITPIX", &bitpix.to_string(), "array data type", false),
        value_card("NAXIS", "2", "number of array dimensions", false),
        value_card("NAXIS1", &mask.w.to_string(), "", false),
        value_card("NAXIS2", &mask.h.to_string(), "", false),
    ];
    if zero.is_some() {
        // The source's own scaling (and integer BLANK) cards, unchanged.
        let keep: &[&str] = if src.bitpix > 0 { &["BZERO", "BSCALE", "BLANK"] } else { &["BZERO", "BSCALE"] };
        cards.extend(src.cards.iter().filter(|c| keep.contains(&card_key(c).as_str())).cloned());
    }
    let mut body: Vec<Vec<u8>> =
        src.cards.iter().filter(|c| !is_structural(&card_key(c))).cloned().collect();
    // Provenance: replace an existing card in place, otherwise append.
    for (key, value, comment) in prov {
        let card = prov_card(key, value, comment);
        match body.iter_mut().find(|c| card_key(c) == *key) {
            Some(existing) => *existing = card,
            None => body.push(card),
        }
    }
    cards.extend(body);
    cards.push(pad_card("END"));
    let mut out: Vec<u8> = cards.concat();
    out.resize(out.len().div_ceil(BLOCK) * BLOCK, b' ');
    let data_start = out.len();
    match &zero {
        Some(z) => {
            let size = z.len();
            out.extend_from_slice(&src.data);
            for (i, &m) in mask.data.iter().enumerate() {
                if m {
                    let at = data_start + i * size;
                    out[at..at + size].copy_from_slice(z);
                }
            }
        }
        None => {
            let px = decode(src.bitpix, src.bscale, src.bzero, &src.data)?;
            out.reserve(px.len() * 4 + BLOCK);
            for (&v, &m) in px.iter().zip(&mask.data) {
                out.extend_from_slice(&(if m { 0.0f32 } else { v }).to_be_bytes());
            }
        }
    }
    let data_len = out.len() - data_start;
    out.resize(data_start + data_len.div_ceil(BLOCK) * BLOCK, 0);
    std::fs::write(path, out).with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_is_stored_in_the_source_type() {
        // Unsigned 16-bit camera data: 0 is stored as -32768 with BZERO 32768.
        assert_eq!(stored_zero(16, 1.0, 32768.0), Some((-32768i16).to_be_bytes().to_vec()));
        assert_eq!(stored_zero(16, 1.0, 0.0), Some(vec![0, 0]));
        assert_eq!(stored_zero(8, 1.0, 0.0), Some(vec![0]));
        assert_eq!(stored_zero(32, 1.0, 2147483648.0), Some(i32::MIN.to_be_bytes().to_vec()));
        assert_eq!(stored_zero(-32, 1.0, 0.0), Some(0f32.to_be_bytes().to_vec()));
        // No exact stored 0: falls back to floats.
        assert_eq!(stored_zero(16, 1.0, 0.5), None);
        assert_eq!(stored_zero(8, 1.0, 100.0), None);
    }

    #[test]
    fn writes_unsigned_16_bit_in_place() {
        let dir = std::env::temp_dir().join(format!("satmasker-fits-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (w, h) = (4usize, 3usize);
        let physical: Vec<u16> = (0..w * h).map(|i| 1000 + 7 * i as u16).collect();
        // Build a minimal unsigned 16-bit FITS file.
        let mut bytes: Vec<u8> = [
            value_card("SIMPLE", "T", "", false),
            value_card("BITPIX", "16", "", false),
            value_card("NAXIS", "2", "", false),
            value_card("NAXIS1", &w.to_string(), "", false),
            value_card("NAXIS2", &h.to_string(), "", false),
            value_card("BZERO", "32768", "", false),
            value_card("BSCALE", "1", "", false),
            pad_card("END"),
        ]
        .concat();
        bytes.resize(BLOCK, b' ');
        for &v in &physical {
            bytes.extend_from_slice(&((v as i32 - 32768) as i16).to_be_bytes());
        }
        bytes.resize(2 * BLOCK, 0);
        let src_path = dir.join("in.fits");
        std::fs::write(&src_path, &bytes).unwrap();

        let (img, src) = read(&src_path).unwrap();
        assert_eq!(img.data[5], physical[5] as f32);
        let mut mask = Mask::new(w, h, false);
        mask.set(1, 1, true);
        let out_path = dir.join("out.fits");
        write(&out_path, &mask, &src, &Vec::new()).unwrap();

        let out = std::fs::read(&out_path).unwrap();
        assert_eq!(out.len(), bytes.len(), "same size as the source");
        let (back, _) = read(&out_path).unwrap();
        for i in 0..w * h {
            let want = if i == w + 1 { 0.0 } else { physical[i] as f32 };
            assert_eq!(back.data[i], want, "pixel {i}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
