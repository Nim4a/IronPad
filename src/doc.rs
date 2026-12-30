//! Text extraction for office/ebook formats (docx, epub, pdf).
//!
//! Self-contained: stored + deflate ZIP entries (inflate written here), a tiny
//! XML/HTML tag stripper, and a PDF text operator reader. No extra crates.

use std::path::Path;

/// Returns extracted text for a supported document, or `None` for plain files.
pub fn extract(path: &Path, bytes: &[u8]) -> Option<Result<String, String>> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "docx" => Some(docx(bytes)),
        "epub" => Some(epub(bytes)),
        "pdf" => Some(pdf(bytes)),
        _ => None,
    }
}

pub fn docx(bytes: &[u8]) -> Result<String, String> {
    let xml = zip_read(bytes, "word/document.xml")
        .ok_or_else(|| "docx: word/document.xml not found".to_string())?;
    Ok(xml_to_text(&xml, true))
}

pub fn epub(bytes: &[u8]) -> Result<String, String> {
    let names = zip_names(bytes);
    let mut docs: Vec<String> = names
        .iter()
        .filter(|n| {
            let l = n.to_ascii_lowercase();
            (l.ends_with(".xhtml") || l.ends_with(".html") || l.ends_with(".htm"))
                && !l.contains("nav.")
        })
        .cloned()
        .collect();
    if docs.is_empty() {
        return Err("epub: no HTML content found".into());
    }
    docs.sort();
    let mut out = String::new();
    for n in docs {
        if let Some(raw) = zip_read(bytes, &n) {
            let t = xml_to_text(&raw, false);
            if !t.trim().is_empty() {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_str(t.trim());
            }
        }
    }
    if out.is_empty() {
        Err("epub: content is empty".into())
    } else {
        Ok(out)
    }
}

pub fn pdf(bytes: &[u8]) -> Result<String, String> {
    if !bytes.starts_with(b"%PDF") {
        return Err("pdf: not a PDF file".into());
    }
    let mut out = String::new();
    let mut i = 0;
    while let Some(pos) = find(&bytes[i..], b"stream") {
        let mut s = i + pos + 6;
        if bytes.get(s) == Some(&b'\r') {
            s += 1;
        }
        if bytes.get(s) == Some(&b'\n') {
            s += 1;
        }
        let Some(end_rel) = find(&bytes[s..], b"endstream") else {
            break;
        };
        let data = &bytes[s..s + end_rel];
        i = s + end_rel + 9;
        // Only content streams carry text operators; skip fonts/images early.
        if !(data.windows(2).any(|w| w == b"BT")
            && data.windows(2).any(|w| w == b"Tj" || w == b"TJ"))
        {
            continue;
        }
        let decoded = match inflate(data) {
            Ok(d) => d,
            Err(_) => data.to_vec(),
        };
        let page = pdf_content_text(&decoded);
        if !page.trim().is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(page.trim());
        }
    }
    if out.is_empty() {
        Err("pdf: no extractable text (scanned or compressed streams)".into())
    } else {
        Ok(out)
    }
}

fn pdf_content_text(c: &[u8]) -> String {
    let mut out = String::new();
    let mut i = 0;
    let mut hex = false;
    while i < c.len() {
        match c[i] {
            b'(' => {
                i += 1;
                let mut depth = 1;
                let mut raw = Vec::new();
                while i < c.len() {
                    match c[i] {
                        b'\\' if i + 1 < c.len() => {
                            let n = c[i + 1];
                            raw.push(match n {
                                b'n' => b'\n',
                                b'r' => b'\r',
                                b't' => b'\t',
                                b'b' => 8,
                                b'f' => 12,
                                b'0'..=b'7' => {
                                    let mut v = 0u32;
                                    let mut k = 0;
                                    while k < 3
                                        && i + 1 + k < c.len()
                                        && (b'0'..=b'7').contains(&c[i + 1 + k])
                                    {
                                        v = v * 8 + (c[i + 1 + k] - b'0') as u32;
                                        k += 1;
                                    }
                                    i += k - 1;
                                    (v & 0xff) as u8
                                }
                                other => other,
                            });
                            i += 2;
                        }
                        b'(' => {
                            depth += 1;
                            raw.push(b'(');
                            i += 1;
                        }
                        b')' => {
                            depth -= 1;
                            i += 1;
                            if depth == 0 {
                                break;
                            }
                            raw.push(b')');
                        }
                        ch => {
                            raw.push(ch);
                            i += 1;
                        }
                    }
                }
                out.push_str(&pdf_bytes_to_string(&raw));
            }
            b'<' if c.get(i + 1) != Some(&b'<') => {
                i += 1;
                let mut nibbles = Vec::new();
                while i < c.len() && c[i] != b'>' {
                    if let Some(v) = (c[i] as char).to_digit(16) {
                        nibbles.push(v as u8);
                    }
                    i += 1;
                }
                i += 1;
                let mut raw = Vec::new();
                for pair in nibbles.chunks(2) {
                    if pair.len() == 2 {
                        raw.push(pair[0] * 16 + pair[1]);
                    }
                }
                hex = true;
                out.push_str(&pdf_bytes_to_string(&raw));
            }
            b'T' | b't' => {
                // Td/TD/Tm/T* move the text position; TJ/Tj are handled by the literal scan.
                let op = c.get(i..i + 2);
                if op == Some(b"T*") || op == Some(b"Td") || op == Some(b"TD") || op == Some(b"Tm")
                {
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    let _ = hex;
    out
}

fn pdf_bytes_to_string(raw: &[u8]) -> String {
    // UTF-16BE with BOM is common in PDF text strings.
    if raw.len() >= 2 && raw.len() % 2 == 0 && raw[0] == 0xfe && raw[1] == 0xff {
        let units: Vec<u16> = raw[2..]
            .chunks(2)
            .map(|p| u16::from_be_bytes([p[0], p[1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(raw).into_owned()
}

/// Strip XML/HTML tags, decode common entities, keep paragraph breaks.
fn xml_to_text(xml: &str, docx_mode: bool) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let mut tag = String::new();
    let mut chars = xml.chars().peekable();
    while let Some(c) = chars.next() {
        if in_tag {
            if c == '>' {
                in_tag = false;
                let t = tag.trim().to_ascii_lowercase();
                let name = t
                    .trim_start_matches('/')
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_end_matches('/');
                let closing = t.starts_with('/');
                if docx_mode {
                    if name == "w:p" || name == "w:tr" {
                        out.push('\n');
                    } else if name == "w:tab" {
                        out.push('\t');
                    } else if name == "w:br" {
                        out.push('\n');
                    }
                } else if name == "p"
                    || name == "div"
                    || name == "br"
                    || name == "h1"
                    || name == "h2"
                    || name == "h3"
                    || name == "h4"
                    || name == "li"
                    || name == "tr"
                {
                    out.push('\n');
                }
                let _ = closing;
                tag.clear();
            } else {
                tag.push(c);
            }
            continue;
        }
        if c == '<' {
            in_tag = true;
            continue;
        }
        if c == '&' {
            let mut ent = String::new();
            while let Some(&n) = chars.peek() {
                if n == ';' || ent.len() > 10 {
                    chars.next();
                    break;
                }
                ent.push(n);
                chars.next();
            }
            out.push_str(&decode_entity(&ent));
        } else {
            out.push(c);
        }
    }
    let mut cleaned = String::with_capacity(out.len());
    let mut blank = 0;
    for line in out.lines() {
        let l = line.trim_end();
        if l.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        cleaned.push_str(l);
        cleaned.push('\n');
    }
    cleaned
}

fn decode_entity(e: &str) -> String {
    match e {
        "amp" => "&".into(),
        "lt" => "<".into(),
        "gt" => ">".into(),
        "quot" => "\"".into(),
        "apos" => "'".into(),
        "nbsp" => " ".into(),
        _ if e.starts_with('#') => {
            let n = if let Some(h) = e.strip_prefix("#x").or_else(|| e.strip_prefix("#X")) {
                u32::from_str_radix(h, 16).ok()
            } else {
                e[1..].parse::<u32>().ok()
            };
            n.and_then(char::from_u32)
                .map(|c| c.to_string())
                .unwrap_or_default()
        }
        _ => String::new(),
    }
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    h.windows(n.len()).position(|w| w == n)
}

// ---------- ZIP ----------

fn u16le(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn zip_entries(bytes: &[u8]) -> Vec<(String, usize, usize, u16)> {
    // (name, data offset, compressed size, method)
    let mut out = Vec::new();
    let mut i = 0;
    while i + 30 <= bytes.len() {
        if u32le(bytes, i) != 0x04034b50 {
            i += 1;
            continue;
        }
        let method = u16le(bytes, i + 8);
        let csize = u32le(bytes, i + 18) as usize;
        let nlen = u16le(bytes, i + 26) as usize;
        let elen = u16le(bytes, i + 28) as usize;
        let name = String::from_utf8_lossy(&bytes[i + 30..i + 30 + nlen]).into_owned();
        let data = i + 30 + nlen + elen;
        if csize == 0xffffffff || data + csize > bytes.len() {
            break;
        }
        out.push((name, data, csize, method));
        i = data + csize;
    }
    out
}

fn zip_names(bytes: &[u8]) -> Vec<String> {
    zip_entries(bytes).into_iter().map(|e| e.0).collect()
}

fn zip_read(bytes: &[u8], name: &str) -> Option<String> {
    let (_, data, csize, method) = zip_entries(bytes).into_iter().find(|e| e.0 == name)?;
    let raw = &bytes[data..data + csize];
    let buf = match method {
        0 => raw.to_vec(),
        8 => inflate(raw).ok()?,
        _ => return None,
    };
    Some(String::from_utf8_lossy(&buf).into_owned())
}

// ---------- raw DEFLATE (RFC 1951) ----------

struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
    bit: u32,
    n: u32,
}
impl<'a> Bits<'a> {
    fn get(&mut self, k: u32) -> Option<u32> {
        while self.n < k {
            let b = *self.d.get(self.pos)? as u32;
            self.pos += 1;
            self.bit |= b << self.n;
            self.n += 8;
        }
        let v = self.bit & ((1u32 << k) - 1);
        self.bit >>= k;
        self.n -= k;
        Some(v)
    }
}

fn inflate(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut b = Bits {
        d: data,
        pos: 0,
        bit: 0,
        n: 0,
    };
    let mut out = Vec::new();
    loop {
        let last = b.get(1).ok_or("deflate: eof")?;
        let typ = b.get(2).ok_or("deflate: eof")?;
        match typ {
            0 => {
                b.bit = 0;
                b.n = 0;
                let len = u16le(data, b.pos) as usize;
                b.pos += 4;
                out.extend_from_slice(&data[b.pos..b.pos + len]);
                b.pos += len;
            }
            1 => {
                let (lit, dist) = (huff(&fixed_lit()), huff(&fixed_dist()));
                block(&mut b, &mut out, &lit, &dist)?;
            }
            2 => {
                let hlit = b.get(5).ok_or("deflate: eof")? as usize + 257;
                let hdist = b.get(5).ok_or("deflate: eof")? as usize + 1;
                let hclen = b.get(4).ok_or("deflate: eof")? as usize + 4;
                const ORDER: [usize; 19] = [
                    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
                ];
                let mut cl = [0u8; 19];
                for &o in ORDER.iter().take(hclen) {
                    cl[o] = b.get(3).ok_or("deflate: eof")? as u8;
                }
                let clh = huff(&cl);
                let mut lens = Vec::with_capacity(hlit + hdist);
                while lens.len() < hlit + hdist {
                    let s = dec(&mut b, &clh)?;
                    match s {
                        0..=15 => lens.push(s as u8),
                        16 => {
                            let prev = *lens.last().ok_or("deflate: bad repeat")?;
                            let n = 3 + b.get(2).ok_or("deflate: eof")?;
                            for _ in 0..n {
                                lens.push(prev);
                            }
                        }
                        17 => {
                            let n = 3 + b.get(3).ok_or("deflate: eof")?;
                            for _ in 0..n {
                                lens.push(0);
                            }
                        }
                        18 => {
                            let n = 11 + b.get(7).ok_or("deflate: eof")?;
                            for _ in 0..n {
                                lens.push(0);
                            }
                        }
                        _ => return Err("deflate: bad code".into()),
                    }
                }
                let lit = huff(&lens[..hlit]);
                let dist = huff(&lens[hlit..hlit + hdist]);
                block(&mut b, &mut out, &lit, &dist)?;
            }
            _ => return Err("deflate: bad block type".into()),
        }
        if last == 1 {
            return Ok(out);
        }
    }
}

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

fn fixed_lit() -> Vec<u8> {
    let mut l = vec![8u8; 144];
    l.extend(vec![9u8; 112]);
    l.extend(vec![7u8; 24]);
    l.extend(vec![8u8; 8]);
    l
}
fn fixed_dist() -> Vec<u8> {
    vec![5u8; 32]
}

/// Canonical Huffman table: (code, length) per symbol.
fn huff(lens: &[u8]) -> Vec<(u32, u8)> {
    let mut bl_count = [0u32; 16];
    for &l in lens {
        if l > 0 {
            bl_count[l as usize] += 1;
        }
    }
    let mut next = [0u32; 16];
    let mut code = 0u32;
    for bits in 1..16 {
        code = (code + bl_count[bits - 1]) << 1;
        next[bits] = code;
    }
    let mut t = vec![(0u32, 0u8); lens.len()];
    for (s, &l) in lens.iter().enumerate() {
        if l > 0 {
            t[s] = (next[l as usize], l);
            next[l as usize] += 1;
        }
    }
    t
}

fn dec(b: &mut Bits, t: &[(u32, u8)]) -> Result<u32, String> {
    let mut code = 0u32;
    for len in 1..=15u8 {
        code = (code << 1) | b.get(1).ok_or("deflate: eof")?;
        for (s, &(c, l)) in t.iter().enumerate() {
            if l == len && c == code {
                return Ok(s as u32);
            }
        }
    }
    Err("deflate: invalid code".into())
}

fn block(
    b: &mut Bits,
    out: &mut Vec<u8>,
    lit: &[(u32, u8)],
    dist: &[(u32, u8)],
) -> Result<(), String> {
    loop {
        let s = dec(b, lit)?;
        match s {
            0..=255 => out.push(s as u8),
            256 => return Ok(()),
            257..=285 => {
                let i = (s - 257) as usize;
                let len = LEN_BASE[i] as usize
                    + b.get(LEN_EXTRA[i] as u32).ok_or("deflate: eof")? as usize;
                let ds = dec(b, dist)? as usize;
                if ds >= 30 {
                    return Err("deflate: bad distance".into());
                }
                let d = DIST_BASE[ds] as usize
                    + b.get(DIST_EXTRA[ds] as u32).ok_or("deflate: eof")? as usize;
                if d > out.len() {
                    return Err("deflate: distance too far".into());
                }
                for _ in 0..len {
                    let c = out[out.len() - d];
                    out.push(c);
                }
            }
            _ => return Err("deflate: bad symbol".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inflate_stored_and_deflated_zip() {
        // Built by python zipfile: a.docx with deflated word/document.xml
        let path = std::env::temp_dir().join("ironpad_doc_test.docx");
        let _ = std::fs::remove_file(&path);
        let st = std::process::Command::new("python")
            .args(["-c", "import zipfile,sys;z=zipfile.ZipFile(sys.argv[1],'w',zipfile.ZIP_DEFLATED);z.writestr('word/document.xml','<w:document><w:body><w:p><w:r><w:t>Hello world</w:t></w:r></w:p><w:p><w:r><w:t>سلام دنیا</w:t></w:r></w:p></w:body></w:document>');z.close()", path.to_str().unwrap()])
            .status();
        if !st.map(|s| s.success()).unwrap_or(false) {
            return;
        }
        let bytes = std::fs::read(&path).unwrap();
        let t = docx(&bytes).unwrap();
        assert!(t.contains("Hello world"), "{t}");
        assert!(t.contains("سلام دنیا"), "{t}");
        assert!(t.contains("\nسلام دنیا"), "{t}");
    }

    #[test]
    fn pdf_literal_and_hex_text() {
        let sample = b"%PDF-1.4\n1 0 obj\n<< /Length 60 >>\nstream\nBT /F1 12 Tf 72 720 Td (Hello) Tj 0 -14 Td <FEFF0633064406270645> Tj ET\nendstream\nendobj\n";
        let t = pdf(sample).unwrap();
        assert!(t.contains("Hello"), "{t}");
        assert!(t.contains("سلام"), "{t}");
    }
}
