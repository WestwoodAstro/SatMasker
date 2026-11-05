//! XISF (PixInsight) reader / writer for the first image in a file.
//!
//! Reads attached data blocks in UInt8/16/32 or Float32/64, planar or
//! normal pixel storage, little or big endian, uncompressed or compressed
//! with zlib / lz4 / lz4hc / zstd (optionally byte-shuffled, optionally in
//! sub-blocks). Multi-channel images are averaged to mono for detection.
//!
//! Writing keeps the original XML header and pixel format: the image data
//! is written back uncompressed with masked pixels set to 0 in every
//! channel, the provenance FITS keywords are added, and only the file
//! <Metadata> and the first <Image> are kept (like the Python app).

use crate::grid::{Image, Mask};
use crate::io::{Provenance, ProvValue};
use anyhow::{Context, Result, anyhow, bail};
use quick_xml::events::attributes::Attribute;
use quick_xml::events::{BytesEnd, BytesStart, Event};
use quick_xml::name::QName;
use std::borrow::Cow;
use quick_xml::{Reader, Writer, XmlVersion};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

const SIGNATURE: &[u8; 8] = b"XISF0100";

#[derive(Clone, Copy, Debug)]
enum Sample {
    U8,
    U16,
    U32,
    F32,
    F64,
}

impl Sample {
    fn parse(s: &str) -> Result<Sample> {
        Ok(match s {
            "UInt8" | "Byte" => Sample::U8,
            "UInt16" | "UShort" => Sample::U16,
            "UInt32" | "UInt" => Sample::U32,
            "Float32" | "Float" => Sample::F32,
            "Float64" | "Double" => Sample::F64,
            other => bail!("XISF sampleFormat {other} not supported"),
        })
    }
    fn size(self) -> usize {
        match self {
            Sample::U8 => 1,
            Sample::U16 => 2,
            Sample::U32 | Sample::F32 => 4,
            Sample::F64 => 8,
        }
    }
}

pub struct XisfSource {
    xml: String,
    /// Uncompressed pixel bytes in the file's own layout and byte order.
    raw: Vec<u8>,
    sample: Sample,
    w: usize,
    h: usize,
    channels: usize,
    planar: bool,
}

impl XisfSource {
    /// A numeric FITS keyword stored in the XISF header, e.g. EXPTIME.
    pub fn keyword_f64(&self, key: &str) -> Option<f64> {
        let mut rest = self.xml.as_str();
        while let Some(i) = rest.find("<FITSKeyword") {
            rest = &rest[i + 12..];
            let tag = &rest[..rest.find('>').unwrap_or(rest.len())];
            let attr = |name: &str| {
                let pat = format!("{name}=\"");
                tag.find(&pat).map(|j| {
                    let v = &tag[j + pat.len()..];
                    v[..v.find('"').unwrap_or(v.len())].to_string()
                })
            };
            if attr("name").as_deref() == Some(key) {
                return attr("value").and_then(|v| v.trim().trim_matches('\'').trim().parse::<f64>().ok());
            }
        }
        None
    }
}

fn attrs_of(e: &BytesStart) -> Result<HashMap<String, String>> {
    let mut m = HashMap::new();
    for a in e.attributes() {
        let a = a?;
        let key = a.key.local_name().as_ref().to_string();
        let val = a.normalized_value(XmlVersion::Implicit1_0)?.to_string();
        m.insert(key, val);
    }
    Ok(m)
}

fn local(e: &BytesStart) -> String {
    e.local_name().as_ref().to_string()
}

/// Attributes of the first top-level <Image> element.
fn first_image_attrs(xml: &str) -> Result<HashMap<String, String>> {
    let mut reader = Reader::from_str(xml);
    let mut depth = 0usize;
    loop {
        match reader.read_event()? {
            Event::Start(e) => {
                depth += 1;
                if depth == 2 && local(&e) == "Image" {
                    return attrs_of(&e);
                }
            }
            Event::Empty(e) => {
                if depth == 1 && local(&e) == "Image" {
                    return attrs_of(&e);
                }
            }
            Event::End(_) => depth = depth.saturating_sub(1),
            Event::Eof => bail!("No images found in XISF file."),
            _ => {}
        }
    }
}

fn decompress(data: &[u8], spec: &str, subblocks: Option<&str>) -> Result<Vec<u8>> {
    // compression="codec:uncompressed-size[:item-size]"
    let parts: Vec<&str> = spec.split(':').collect();
    let codec = parts[0];
    let usize_total: usize = parts.get(1).context("bad compression attribute")?.parse()?;
    let item_size: Option<usize> = parts.get(2).map(|s| s.parse()).transpose()?;
    let base = codec.trim_end_matches("+sh");
    let one = |chunk: &[u8], usz: usize| -> Result<Vec<u8>> {
        Ok(match base {
            "zlib" => {
                let mut out = Vec::with_capacity(usz);
                flate2::read::ZlibDecoder::new(chunk).read_to_end(&mut out)?;
                out
            }
            "lz4" | "lz4hc" => lz4_flex::block::decompress(chunk, usz).map_err(|e| anyhow!("lz4: {e}"))?,
            "zstd" => {
                let mut out = Vec::with_capacity(usz);
                ruzstd::decoding::StreamingDecoder::new(chunk)
                    .map_err(|e| anyhow!("zstd: {e}"))?
                    .read_to_end(&mut out)?;
                out
            }
            other => bail!("XISF compression codec {other} not supported"),
        })
    };
    let mut out = match subblocks {
        // subblocks="cs0,us0:cs1,us1:..."
        Some(sb) => {
            let mut out = Vec::with_capacity(usize_total);
            let mut pos = 0usize;
            for item in sb.split(':') {
                let (cs, us) = item.split_once(',').context("bad subblocks attribute")?;
                let (cs, us): (usize, usize) = (cs.trim().parse()?, us.trim().parse()?);
                out.extend(one(data.get(pos..pos + cs).context("truncated sub-block")?, us)?);
                pos += cs;
            }
            out
        }
        None => one(data, usize_total)?,
    };
    if let Some(n) = item_size.filter(|&n| n > 1 && codec.ends_with("+sh")) {
        let count = out.len() / n;
        let mut un = out.clone();
        for i in 0..count {
            for k in 0..n {
                un[i * n + k] = out[k * count + i];
            }
        }
        out = un;
    }
    if out.len() != usize_total {
        bail!("XISF data block decompressed to {} bytes, expected {usize_total}", out.len());
    }
    Ok(out)
}

pub fn read(path: &Path) -> Result<(Image, XisfSource)> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    if bytes.len() < 16 || &bytes[..8] != SIGNATURE {
        bail!("not an XISF 1.0 file");
    }
    let hlen = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let xml = std::str::from_utf8(bytes.get(16..16 + hlen).context("truncated XISF header")?)?.to_string();
    let a = first_image_attrs(&xml)?;
    let geom: Vec<usize> = a
        .get("geometry")
        .context("Image without geometry")?
        .split(':')
        .map(|v| v.trim().parse())
        .collect::<Result<_, _>>()?;
    let (w, h, channels) = match geom.as_slice() {
        [w, h] => (*w, *h, 1),
        [w, h, c] => (*w, *h, *c),
        g => bail!("Assumed 2D channels (width, height, channels), found geometry {g:?}"),
    };
    let sample = Sample::parse(a.get("sampleFormat").map(String::as_str).unwrap_or("UInt16"))?;
    let loc: Vec<&str> = a.get("location").context("Image without location")?.split(':').collect();
    if loc[0] != "attachment" || loc.len() != 3 {
        bail!("XISF data block location '{}' not supported", loc.join(":"));
    }
    let (pos, size): (usize, usize) = (loc[1].parse()?, loc[2].parse()?);
    let block = bytes.get(pos..pos + size).context("XISF data block beyond end of file")?;
    let raw = match a.get("compression") {
        Some(spec) => decompress(block, spec, a.get("subblocks").map(String::as_str))?,
        None => block.to_vec(),
    };
    let expected = w * h * channels * sample.size();
    if raw.len() < expected {
        bail!("XISF data block holds {} bytes, expected {expected}", raw.len());
    }
    let big = a.get("byteOrder").is_some_and(|b| b == "big");
    let planar = a.get("pixelStorage").is_none_or(|p| p != "Normal");

    let value = |i: usize| -> f64 {
        let s = sample.size();
        let b = &raw[i * s..(i + 1) * s];
        macro_rules! rd {
            ($t:ty) => {{
                let arr = b.try_into().unwrap();
                (if big { <$t>::from_be_bytes(arr) } else { <$t>::from_le_bytes(arr) }) as f64
            }};
        }
        match sample {
            Sample::U8 => b[0] as f64,
            Sample::U16 => rd!(u16),
            Sample::U32 => rd!(u32),
            Sample::F32 => rd!(f32),
            Sample::F64 => rd!(f64),
        }
    };
    let n = w * h;
    let index = |p: usize, c: usize| if planar { c * n + p } else { p * channels + c };
    let data: Vec<f32> = (0..n)
        .map(|p| {
            if channels == 1 {
                value(index(p, 0)) as f32
            } else {
                ((0..channels).map(|c| value(index(p, c))).sum::<f64>() / channels as f64) as f32
            }
        })
        .collect();
    let src = XisfSource { xml, raw, sample, w, h, channels, planar };
    Ok((Image::from_vec(w, h, data), src))
}

fn prov_string(v: &ProvValue) -> String {
    match v {
        ProvValue::Bool(b) => (if *b { "T" } else { "F" }).to_string(),
        ProvValue::Int(i) => i.to_string(),
        ProvValue::Float(f) => {
            let s = format!("{f:?}");
            if s.contains('.') || s.contains('e') { s } else { format!("{s}.0") }
        }
        // FITS string convention: single-quoted, embedded quotes doubled.
        ProvValue::Str(s) => format!("'{}'", s.replace('\'', "''")),
    }
}

/// Add an attribute escaping only what a double-quoted XML attribute needs
/// (& < > "), so FITS-style values keep literal apostrophes ('LIGHT') the
/// way PixInsight itself writes them.
fn push_attr(e: &mut BytesStart, key: &str, value: &str) {
    let escaped = value.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    // `value` of an Attribute is stored raw (already escaped).
    e.push_attribute(Attribute { key: QName(key), value: Cow::Owned(escaped) });
}

/// Rewrite the header: keep <Metadata> and the first <Image> (with a new
/// location, no compression, provenance keywords); drop everything that
/// points at data blocks this file no longer carries.
fn rewrite_header(xml: &str, location: &str, prov: &Provenance) -> Result<String> {
    let prov_keys: Vec<&str> = prov.iter().map(|(k, _, _)| k.as_str()).collect();
    let mut reader = Reader::from_str(xml);
    let mut writer = Writer::new(Vec::new());
    let mut depth = 0usize;
    let mut skip: Option<usize> = None;
    let mut image_done = false;
    let mut in_image = false;

    let image_start = |e: &BytesStart| -> Result<BytesStart<'static>> {
        let mut out = BytesStart::new(e.name().as_ref().to_string());
        for a in e.attributes() {
            let a = a?;
            let key = a.key.as_ref().to_string();
            if matches!(key.as_str(), "location" | "compression" | "subblocks" | "checksum") {
                continue;
            }
            push_attr(&mut out, &key, &a.normalized_value(XmlVersion::Implicit1_0)?);
        }
        push_attr(&mut out, "location", location);
        Ok(out)
    };
    let drop_child = |e: &BytesStart| -> Result<bool> {
        let a = attrs_of(e)?;
        if local(e) == "FITSKeyword" && a.get("name").is_some_and(|n| prov_keys.contains(&n.as_str())) {
            return Ok(true); // re-added with this run's values
        }
        Ok(a.get("location").is_some_and(|l| l.starts_with("attachment")))
    };
    let write_prov = |w: &mut Writer<Vec<u8>>| -> Result<()> {
        for (key, value, comment) in prov {
            let mut kw = BytesStart::new("FITSKeyword");
            push_attr(&mut kw, "name", key);
            push_attr(&mut kw, "value", &prov_string(value));
            push_attr(&mut kw, "comment", comment);
            w.write_event(Event::Empty(kw))?;
        }
        Ok(())
    };

    loop {
        let ev = reader.read_event()?;
        match ev {
            Event::Eof => break,
            Event::Start(e) => {
                depth += 1;
                if skip.is_some() {
                    continue;
                }
                if depth == 2 {
                    let name = local(&e);
                    if name == "Image" && !image_done {
                        in_image = true;
                        writer.write_event(Event::Start(image_start(&e)?))?;
                        continue;
                    }
                    if name != "Metadata" {
                        skip = Some(depth);
                        continue;
                    }
                }
                if in_image && depth == 3 && drop_child(&e)? {
                    skip = Some(depth);
                    continue;
                }
                writer.write_event(Event::Start(e.into_owned()))?;
            }
            Event::End(e) => {
                if let Some(d) = skip {
                    if depth == d {
                        skip = None;
                    }
                    depth -= 1;
                    continue;
                }
                if in_image && depth == 2 {
                    write_prov(&mut writer)?;
                    in_image = false;
                    image_done = true;
                }
                writer.write_event(Event::End(e.into_owned()))?;
                depth -= 1;
            }
            Event::Empty(e) => {
                if skip.is_some() {
                    continue;
                }
                if depth == 1 {
                    let name = local(&e);
                    if name == "Image" && !image_done {
                        let start = image_start(&e)?;
                        let end_name = e.name().as_ref().to_string();
                        writer.write_event(Event::Start(start))?;
                        write_prov(&mut writer)?;
                        writer.write_event(Event::End(BytesEnd::new(end_name)))?;
                        image_done = true;
                        continue;
                    }
                    if name != "Metadata" {
                        continue;
                    }
                }
                if in_image && depth == 2 && drop_child(&e)? {
                    continue;
                }
                writer.write_event(Event::Empty(e.into_owned()))?;
            }
            other => {
                if skip.is_none() {
                    writer.write_event(other.into_owned())?;
                }
            }
        }
    }
    Ok(String::from_utf8(writer.into_inner())?)
}

pub fn write(path: &Path, mask: &Mask, src: &XisfSource, prov: &Provenance) -> Result<()> {
    let n = src.w * src.h;
    let size = n * src.channels * src.sample.size();
    let mut data = src.raw[..size].to_vec();
    let s = src.sample.size();
    for p in 0..n {
        if !mask.data[p] {
            continue;
        }
        for c in 0..src.channels {
            let i = if src.planar { c * n + p } else { p * src.channels + c };
            data[i * s..(i + 1) * s].fill(0);
        }
    }
    // The data block starts after the header, but the header contains the
    // block's position. Plain decimal only — PixInsight reads a leading 0 as
    // octal — so iterate until the 4096-aligned position stops moving (the
    // alignment absorbs the few extra digits; this settles in 1-2 passes).
    let header_for = |pos: usize| rewrite_header(&src.xml, &format!("attachment:{pos}:{size}"), prov);
    let mut data_pos = 4096;
    let xml = loop {
        let xml = header_for(data_pos)?;
        let needed = (16 + xml.len()).div_ceil(4096) * 4096;
        if needed == data_pos {
            break xml;
        }
        data_pos = needed;
    };

    let mut out = Vec::with_capacity(data_pos + size);
    out.extend_from_slice(SIGNATURE);
    out.extend_from_slice(&(xml.len() as u32).to_le_bytes());
    out.extend_from_slice(&[0u8; 4]);
    out.extend_from_slice(xml.as_bytes());
    out.resize(data_pos, 0);
    out.extend_from_slice(&data);
    std::fs::write(path, out).with_context(|| format!("writing {}", path.display()))
}
