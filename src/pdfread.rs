//! PDF object parser and text extractor used by `pdf()` below.

use std::collections::{BTreeMap, HashMap};

/// One PDF object from a file, keyed by object number.
#[derive(Clone)]
pub struct Obj {
    pub dict: Vec<(String, Vec<u8>)>,
    pub stream: Option<Vec<u8>>,
    pub raw: Vec<u8>,
}

impl Obj {
    fn get(&self, key: &str) -> Option<&[u8]> {
        self.dict
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_slice())
    }
    fn is_type(&self, t: &str) -> bool {
        self.name("Type").as_deref() == Some(t)
    }
    fn is_subtype(&self, t: &str) -> bool {
        self.name("Subtype").as_deref() == Some(t)
    }
    fn ref_to(&self, key: &str) -> Option<u32> {
        self.get(key).and_then(parse_ref)
    }
    fn name(&self, key: &str) -> Option<String> {
        self.get(key).and_then(|v| {
            let t = trim_tok(v);
            if t.starts_with(b"/") {
                Some(String::from_utf8_lossy(&t[1..]).into_owned())
            } else {
                None
            }
        })
    }
}

fn is_delim(c: u8) -> bool {
    c.is_ascii_whitespace()
        || matches!(
            c,
            b'/' | b'<' | b'>' | b'[' | b']' | b'(' | b')' | b'{' | b'}'
        )
}

fn trim_tok(v: &[u8]) -> &[u8] {
    let mut a = 0;
    while a < v.len() && v[a].is_ascii_whitespace() {
        a += 1;
    }
    let mut b = v.len();
    while b > a && v[b - 1].is_ascii_whitespace() {
        b -= 1;
    }
    &v[a..b]
}

fn parse_ref(v: &[u8]) -> Option<u32> {
    let t = trim_tok(v);
    let s = std::str::from_utf8(t).ok()?;
    let mut it = s.split_whitespace();
    let n: u32 = it.next()?.parse().ok()?;
    let genr: u32 = it.next()?.parse().ok()?;
    if it.next() == Some("R") && genr < 65536 {
        Some(n)
    } else {
        None
    }
}

/// Find the first `name` token and return the slice just after it.
fn after(h: &[u8], name: &[u8]) -> Option<usize> {
    if name.is_empty() || h.len() < name.len() {
        return None;
    }
    h.windows(name.len())
        .position(|w| w == name)
        .map(|p| p + name.len())
}

/// Read a balanced `<< ... >>` dictionary body starting at `start` (must point at `<<`).
/// Returns the index just past the closing `>>`.
fn skip_dict(b: &[u8], start: usize) -> Option<usize> {
    if b.get(start..start + 2) != Some(b"<<") {
        return None;
    }
    let mut i = start + 2;
    let mut depth = 1;
    while i + 1 < b.len() {
        match &b[i..i + 2] {
            b"<<" => {
                depth += 1;
                i += 2;
            }
            b">>" => {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => i += 1,
        }
    }
    None
}

/// Split a dictionary body into key/value pairs. Values are raw token slices.
fn parse_dict(body: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut i = 0;
    let n = body.len();
    while i < n {
        // skip whitespace
        while i < n && body[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= n {
            break;
        }
        if body[i] != b'/' {
            i += 1;
            continue;
        }
        let ks = i + 1;
        i = ks;
        while i < n && !is_delim(body[i]) {
            i += 1;
        }
        let key = String::from_utf8_lossy(&body[ks..i]).into_owned();
        let vstart = i;
        // parse value
        while i < n && body[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= n {
            out.push((key, body[vstart..i].to_vec()));
            break;
        }
        match body[i] {
            b'<' if body.get(i + 1) == Some(&b'<') => {
                i = match skip_dict(body, i) {
                    Some(e) => e,
                    None => n,
                };
            }
            b'[' => {
                let mut depth = 0i32;
                while i < n {
                    match body[i] {
                        b'[' => depth += 1,
                        b']' => {
                            depth -= 1;
                            if depth == 0 {
                                i += 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                    i += 1;
                }
            }
            b'(' => {
                i += 1;
                let mut d = 1;
                while i < n && d > 0 {
                    match body[i] {
                        b'\\' => i += 1,
                        b'(' => d += 1,
                        b')' => d -= 1,
                        _ => {}
                    }
                    i += 1;
                }
            }
            b'<' => {
                while i < n && body[i] != b'>' {
                    i += 1;
                }
                if i < n {
                    i += 1;
                }
            }
            b'/' => {
                i += 1;
                while i < n && !is_delim(body[i]) {
                    i += 1;
                }
            }
            _ => {
                // number, reference (three tokens) or keyword
                let first = i;
                let tok_end = |from: usize| -> usize {
                    let mut j = from;
                    while j < n && !is_delim(body[j]) {
                        j += 1;
                    }
                    j
                };
                i = tok_end(i);
                let t1 = &body[first..i];
                if !t1.contains(&b'.') && t1.iter().all(|c| c.is_ascii_digit()) {
                    // maybe "n g R"
                    let save = i;
                    let mut j = i;
                    while j < n && body[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    let g0 = j;
                    j = tok_end(j);
                    if j > g0 && body[g0..j].iter().all(|c| c.is_ascii_digit()) {
                        let mut k = j;
                        while k < n && body[k].is_ascii_whitespace() {
                            k += 1;
                        }
                        if body.get(k) == Some(&b'R') && (k + 1 >= n || is_delim(body[k + 1])) {
                            i = k + 1;
                        } else {
                            i = save;
                        }
                    } else {
                        i = save;
                    }
                }
            }
        }
        let vend = i;
        out.push((key, trim_tok(&body[vstart..vend]).to_vec()));
    }
    out
}

/// Collect all indirect objects in a PDF, including those inside object streams.
pub fn parse_objects(bytes: &[u8]) -> BTreeMap<u32, Obj> {
    let mut objs: BTreeMap<u32, Obj> = BTreeMap::new();
    let mut i = 0;
    while i + 3 < bytes.len() {
        // find "N G obj"
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let ns = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        let num: u32 = match std::str::from_utf8(&bytes[ns..i])
            .ok()
            .and_then(|s| s.parse().ok())
        {
            Some(n) => n,
            None => continue,
        };
        let mut j = i;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        let gs = j;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j == gs {
            continue;
        }
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if bytes.get(j..j + 3) != Some(b"obj") {
            i = gs;
            continue;
        }
        let mut body_start = j + 3;
        while body_start < bytes.len() && bytes[body_start].is_ascii_whitespace() {
            body_start += 1;
        }
        // dictionary (optional for streams)
        let mut dict = Vec::new();
        let mut dict_end = body_start;
        if bytes.get(body_start..body_start + 2) == Some(b"<<") {
            if let Some(e) = skip_dict(bytes, body_start) {
                dict_end = e;
                dict = parse_dict(&bytes[body_start + 2..e - 2]);
            }
        }
        // stream?
        let mut k = dict_end;
        while k < bytes.len() && bytes[k].is_ascii_whitespace() {
            k += 1;
        }
        let mut stream: Option<Vec<u8>> = None;
        let mut obj_end;
        if bytes.get(k..k + 6) == Some(b"stream") {
            let mut s = k + 6;
            if bytes.get(s) == Some(&b'\r') {
                s += 1;
            }
            if bytes.get(s) == Some(&b'\n') {
                s += 1;
            }
            // Length from dict (direct integer), else find endstream
            let mut e = None;
            for (dk, dv) in &dict {
                if dk == "Length" {
                    if let Ok(sl) = std::str::from_utf8(trim_tok(dv)) {
                        if let Ok(l) = sl.parse::<usize>() {
                            if s + l <= bytes.len() {
                                let mut t = s + l;
                                while t < bytes.len() && (bytes[t] == b'\r' || bytes[t] == b'\n') {
                                    t += 1;
                                }
                                if bytes.get(t..t + 9) == Some(b"endstream") {
                                    e = Some(s + l);
                                }
                            }
                        }
                    }
                }
            }
            let eend = match e {
                Some(e) => e,
                None => match after(&bytes[s..], b"endstream") {
                    Some(r) => s + r - 9,
                    None => bytes.len(),
                },
            };
            let eend = eend.min(bytes.len());
            stream = Some(bytes[s..eend].to_vec());
            obj_end = match after(&bytes[eend..], b"endstream") {
                Some(r) => eend + r,
                None => bytes.len(),
            };
        } else {
            obj_end = dict_end;
        }
        // skip to endobj if present
        if let Some(r) = after(&bytes[obj_end..bytes.len().min(obj_end + 64)], b"endobj") {
            obj_end += r;
        }
        objs.insert(
            num,
            Obj {
                dict,
                stream,
                raw: bytes[body_start..obj_end].to_vec(),
            },
        );
        i = obj_end.max(body_start);
    }
    // object streams (/ObjStm): expand contained objects
    let mut extra: Vec<(u32, Obj)> = Vec::new();
    for o in objs.values() {
        if o.is_type("ObjStm") {
            if let Some(st) = &o.stream {
                if let Ok(dec) = decode_stream(o, st) {
                    if let Some(n) = o.dict.iter().find(|(k, _)| k == "N").and_then(|(_, v)| {
                        std::str::from_utf8(trim_tok(v))
                            .ok()
                            .and_then(|s| s.parse::<usize>().ok())
                    }) {
                        if let Some(first) =
                            o.dict
                                .iter()
                                .find(|(k, _)| k == "First")
                                .and_then(|(_, v)| {
                                    std::str::from_utf8(trim_tok(v))
                                        .ok()
                                        .and_then(|s| s.parse::<usize>().ok())
                                })
                        {
                            let mut nums = Vec::with_capacity(n);
                            let head = &dec[..first.min(dec.len())];
                            let hs = String::from_utf8_lossy(head);
                            let mut it = hs.split_whitespace();
                            for _ in 0..n {
                                let (Some(a), Some(b)) = (it.next(), it.next()) else {
                                    break;
                                };
                                if let (Ok(on), Ok(off)) = (a.parse::<u32>(), b.parse::<usize>()) {
                                    nums.push((on, off));
                                }
                            }
                            for idx in 0..nums.len() {
                                let (on, off) = nums[idx];
                                let s = first + off;
                                let e = if idx + 1 < nums.len() {
                                    first + nums[idx + 1].1
                                } else {
                                    dec.len()
                                };
                                if s >= e || e > dec.len() {
                                    continue;
                                }
                                let body = &dec[s..e];
                                let dict = if body.starts_with(b"<<") {
                                    skip_dict(body, 0)
                                        .map(|x| parse_dict(&body[2..x - 2]))
                                        .unwrap_or_default()
                                } else {
                                    Vec::new()
                                };
                                extra.push((
                                    on,
                                    Obj {
                                        dict,
                                        stream: None,
                                        raw: body.to_vec(),
                                    },
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    for (n, o) in extra {
        objs.entry(n).or_insert(o);
    }
    objs
}

/// Decode a stream's bytes applying /Filter (FlateDecode, ASCIIHexDecode, ASCII85Decode).
pub fn decode_stream(o: &Obj, data: &[u8]) -> Result<Vec<u8>, String> {
    let filter = o
        .get("Filter")
        .map(|v| trim_tok(v).to_vec())
        .unwrap_or_default();
    let names: Vec<String> = if filter.starts_with(b"/") {
        vec![String::from_utf8_lossy(&filter[1..]).into_owned()]
    } else if filter.starts_with(b"[") {
        let mut out = Vec::new();
        let mut i = 0;
        while i < filter.len() {
            if filter[i] == b'/' {
                let s = i + 1;
                let mut e = s;
                while e < filter.len() && !filter[e].is_ascii_whitespace() && filter[e] != b']' {
                    e += 1;
                }
                out.push(String::from_utf8_lossy(&filter[s..e]).into_owned());
                i = e;
            } else {
                i += 1;
            }
        }
        out
    } else {
        Vec::new()
    };
    let mut cur = data.to_vec();
    for n in names {
        match n.as_str() {
            "FlateDecode" | "Fl" => {
                // PDF FlateDecode is zlib-wrapped; our inflate() is raw DEFLATE.
                let body: &[u8] = if cur.len() >= 2
                    && (cur[0] & 0x0f) == 8
                    && ((cur[0] as u16) << 8 | cur[1] as u16) % 31 == 0
                {
                    &cur[2..]
                } else {
                    &cur[..]
                };
                cur = crate::doc::inflate(body)?;
            }
            "ASCIIHexDecode" | "AHx" => cur = ascii_hex_decode(&cur),
            "ASCII85Decode" | "A85" => cur = ascii85_decode(&cur),
            _ => {}
        }
    }
    Ok(cur)
}

fn ascii_hex_decode(d: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut nib = Vec::new();
    for &c in d {
        if c == b'>' {
            break;
        }
        if let Some(v) = (c as char).to_digit(16) {
            nib.push(v as u8);
            if nib.len() == 2 {
                out.push(nib[0] * 16 + nib[1]);
                nib.clear();
            }
        }
    }
    out
}

fn ascii85_decode(d: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut tup = [0u32; 5];
    let mut n = 0;
    let mut i = 0;
    let body = d.strip_prefix(b"<~").unwrap_or(d);
    for &c in body {
        if c == b'~' {
            break;
        }
        if c.is_ascii_whitespace() {
            continue;
        }
        if c == b'z' && n == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        if c < b'!' || c > b'u' {
            continue;
        }
        tup[n] = (c - b'!') as u32;
        n += 1;
        if n == 5 {
            let mut v = 0u32;
            for &t in &tup {
                v = v.wrapping_mul(85).wrapping_add(t);
            }
            out.extend_from_slice(&v.to_be_bytes());
            n = 0;
            i += 1;
        }
    }
    let _ = i;
    if n > 1 {
        for k in n..5 {
            tup[k] = 84;
        }
        let mut v = 0u32;
        for &t in &tup {
            v = v.wrapping_mul(85).wrapping_add(t);
        }
        out.extend_from_slice(&v.to_be_bytes()[..n - 1]);
    }
    out
}

// ---------- fonts / CMaps ----------

/// A font's text-decoding info: CMap (CID -> Unicode) and byte width (1 or 2).
pub struct PdfFont {
    pub cmap: HashMap<u32, String>,
    pub width_code: usize, // bytes per code (2 for Identity-H etc.)
}

impl PdfFont {
    fn decode(&self, bytes: &[u8]) -> String {
        if self.width_code != 2
            && bytes.len() >= 2
            && bytes.len() % 2 == 0
            && bytes[0] == 0xFE
            && bytes[1] == 0xFF
        {
            let units: Vec<u16> = bytes[2..]
                .chunks(2)
                .map(|p| u16::from_be_bytes([p[0], p[1]]))
                .collect();
            return String::from_utf16_lossy(&units);
        }
        if self.width_code == 2
            && self.cmap.is_empty()
            && bytes.len() >= 2
            && bytes[0] == 0xFE
            && bytes[1] == 0xFF
        {
            let units: Vec<u16> = bytes[2..]
                .chunks(2)
                .map(|p| u16::from_be_bytes([p[0], p[1]]))
                .collect();
            return String::from_utf16_lossy(&units);
        }
        let mut out = String::new();
        if self.width_code == 2 {
            for ch in bytes.chunks(2) {
                if ch.len() < 2 {
                    break;
                }
                let code = u16::from_be_bytes([ch[0], ch[1]]) as u32;
                if let Some(s) = self.cmap.get(&code) {
                    out.push_str(s);
                }
            }
        } else {
            for &b in bytes {
                match self.cmap.get(&(b as u32)) {
                    Some(s) => out.push_str(s),
                    None => out.push(b as char),
                }
            }
        }
        out
    }
}

fn parse_cmap(text: &str) -> HashMap<u32, String> {
    let mut m = HashMap::new();
    let mut rest = text;
    while let Some(p) = rest.find("beginbfchar") {
        let body = &rest[p + "beginbfchar".len()..];
        let end = body.find("endbfchar").unwrap_or(body.len());
        let body = &body[..end];
        let (s, e) = (body.as_bytes(), body.len());
        let mut i = 0;
        loop {
            // find <hex1> <hex2>
            while i < e && s[i] != b'<' {
                i += 1;
            }
            if i >= e {
                break;
            }
            let a0 = i + 1;
            let mut a1 = a0;
            while a1 < e && s[a1] != b'>' {
                a1 += 1;
            }
            i = a1 + 1;
            while i < e && s[i] != b'<' {
                i += 1;
            }
            if i >= e {
                break;
            }
            let b0 = i + 1;
            let mut b1 = b0;
            while b1 < e && s[b1] != b'>' {
                b1 += 1;
            }
            i = b1 + 1;
            let ah = &body[a0..a1];
            let bh = &body[b0..b1];
            let Ok(code) = u32::from_str_radix(trim_str(ah), 16) else {
                continue;
            };
            let mut dst = String::new();
            let bh = trim_str(bh);
            let mut k = 0;
            while k + 4 <= bh.len() {
                if let Ok(u) = u16::from_str_radix(&bh[k..k + 4], 16) {
                    if let Some(c) = char::from_u32(u as u32) {
                        dst.push(c);
                    }
                }
                k += 4;
            }
            if !dst.is_empty() {
                m.entry(code).or_insert(dst);
            }
        }
        rest = &rest[p + "beginbfchar".len()..];
        rest = match rest.find("endbfchar") {
            Some(q) => &rest[q + 9..],
            None => "",
        };
    }
    let mut rest = text;
    while let Some(p) = rest.find("beginbfrange") {
        let body = &rest[p + "beginbfrange".len()..];
        let end = body.find("endbfrange").unwrap_or(body.len());
        let body = &body[..end];
        let s = body.as_bytes();
        let e = body.len();
        let mut i = 0;
        loop {
            while i < e && s[i] != b'<' {
                i += 1;
            }
            if i >= e {
                break;
            }
            let a0 = i + 1;
            let mut a1 = a0;
            while a1 < e && s[a1] != b'>' {
                a1 += 1;
            }
            i = a1 + 1;
            while i < e && s[i] != b'<' {
                i += 1;
            }
            if i >= e {
                break;
            }
            let b0 = i + 1;
            let mut b1 = b0;
            while b1 < e && s[b1] != b'>' {
                b1 += 1;
            }
            i = b1 + 1;
            while i < e && s[i] != b'<' {
                i += 1;
            }
            if i >= e {
                break;
            }
            let c0 = i + 1;
            let mut c1 = c0;
            while c1 < e && s[c1] != b'>' {
                c1 += 1;
            }
            i = c1 + 1;
            let (ah, bh, ch) = (&body[a0..a1], &body[b0..b1], &body[c0..c1]);
            let (Ok(lo), Ok(hi)) = (
                u32::from_str_radix(trim_str(ah), 16),
                u32::from_str_radix(trim_str(bh), 16),
            ) else {
                continue;
            };
            let Ok(base) = u32::from_str_radix(trim_str(ch), 16) else {
                continue;
            };
            if hi >= lo && hi - lo < 65536 {
                for k in lo..=hi {
                    if let Some(c) = char::from_u32(base + (k - lo)) {
                        m.entry(k).or_insert_with(|| c.to_string());
                    }
                }
            }
        }
        rest = match rest[p + "beginbfrange".len()..].find("endbfrange") {
            Some(q) => &rest[p + "beginbfrange".len() + q + 10..],
            None => "",
        };
    }
    m
}

fn trim_str(s: &str) -> &str {
    s.trim()
}

/// Build the font table for a page's /Resources/Font dictionary.
fn page_fonts(objs: &BTreeMap<u32, Obj>, resources: &Obj) -> HashMap<String, PdfFont> {
    let mut out = HashMap::new();
    let Some(font_val) = resources.get("Font") else {
        return out;
    };
    let fv = trim_tok(font_val);
    // Either an indirect ref (N 0 R) or an inline dictionary << ... >>.
    let entries: Vec<(String, Vec<u8>)> = if let Some(r) = parse_ref(fv) {
        match objs.get(&r) {
            Some(o) => o.dict.clone(),
            None => return out,
        }
    } else if fv.starts_with(b"<<") {
        parse_dict(&fv[2..fv.len().saturating_sub(2)])
    } else {
        return out;
    };
    for (name, val) in &entries {
        let Some(fref) = parse_ref(val) else { continue };
        let Some(fo) = objs.get(&fref) else { continue };
        let subtype = fo.name("Subtype").unwrap_or_default();
        let is_cid = subtype == "Type0";
        let mut cmap = HashMap::new();
        if let Some(tu) = fo.ref_to("ToUnicode") {
            if let Some(cu) = objs.get(&tu) {
                if let Some(data) = &cu.stream {
                    if let Ok(dec) = decode_stream(cu, data) {
                        cmap = parse_cmap(&String::from_utf8_lossy(&dec));
                    }
                }
            }
        }
        out.insert(
            name.clone(),
            PdfFont {
                cmap,
                width_code: if is_cid { 2 } else { 1 },
            },
        );
    }
    out
}

// ---------- page text ----------

fn pdf_page_text(content: &[u8], fonts: &HashMap<String, PdfFont>) -> String {
    let mut out = String::new();
    let mut cur: Option<String> = None;
    let mut i = 0usize;
    let n = content.len();
    // pending text-showing operands: last (Tj/TJ) string or array bytes
    let mut buf: Vec<u8> = Vec::new();
    let mut last_was_tm_or_td = false;
    while i < n {
        let c = content[i];
        match c {
            b'(' => {
                let (bytes, ni) = read_literal(content, i);
                buf.extend_from_slice(&bytes);
                i = ni;
                last_was_tm_or_td = false;
            }
            b'<' if content.get(i + 1) != Some(&b'<') => {
                let (bytes, ni) = read_hex(content, i);
                buf.extend_from_slice(&bytes);
                i = ni;
                last_was_tm_or_td = false;
            }
            b'/' => {
                let s = i + 1;
                let mut e = s;
                while e < n
                    && !content[e].is_ascii_whitespace()
                    && content[e] != b'('
                    && content[e] != b'<'
                    && content[e] != b'['
                    && content[e] != b'/'
                {
                    e += 1;
                }
                let name = String::from_utf8_lossy(&content[s..e]).into_owned();
                // if previous token was an operator "Tf", this name selects the font
                // (handled when Tf is seen below using a saved name)
                LAST_NAME.with(|ln| *ln.borrow_mut() = Some(name));
                i = e;
            }
            b'T' => {
                let op = content.get(i..i + 2);
                match op {
                    Some(b"Tf") => {
                        let fname = LAST_NAME.with(|ln| ln.borrow().clone());
                        if let Some(f) = fname {
                            cur = Some(f);
                        }
                        i += 2;
                        continue;
                    }
                    Some(b"Tm") | Some(b"Td") | Some(b"TD") | Some(b"T*") => {
                        i += 2;
                        last_was_tm_or_td = true;
                        continue;
                    }
                    Some(b"TJ") | Some(b"Tj") => {
                        // flush pending bytes as text
                        if !buf.is_empty() {
                            if last_was_tm_or_td && !out.is_empty() && !out.ends_with('\n') {
                                out.push('\n');
                            }
                            let decoded =
                                decode_with(cur.as_ref().and_then(|k| fonts.get(k)), &buf);
                            out.push_str(&decoded);
                            buf.clear();
                        }
                        last_was_tm_or_td = false;
                        i += 2;
                        continue;
                    }
                    _ => {}
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    if !buf.is_empty() {
        let decoded = decode_with(cur.as_ref().and_then(|k| fonts.get(k)), &buf);
        out.push_str(&decoded);
    }
    out
}

fn decode_with(font: Option<&PdfFont>, buf: &[u8]) -> String {
    match font {
        Some(f) => f.decode(buf),
        None => {
            if buf.len() >= 2 && buf.len() % 2 == 0 && buf[0] == 0xFE && buf[1] == 0xFF {
                let units: Vec<u16> = buf[2..]
                    .chunks(2)
                    .map(|p| u16::from_be_bytes([p[0], p[1]]))
                    .collect();
                return String::from_utf16_lossy(&units);
            }
            String::from_utf8_lossy(buf).into_owned()
        }
    }
}

thread_local! {
    static LAST_NAME: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

fn read_literal(c: &[u8], start: usize) -> (Vec<u8>, usize) {
    let mut i = start + 1;
    let mut depth = 1;
    let mut raw = Vec::new();
    while i < c.len() {
        match c[i] {
            b'\\' if i + 1 < c.len() => {
                let n = c[i + 1];
                match n {
                    b'n' => raw.push(b'\n'),
                    b'r' => raw.push(b'\r'),
                    b't' => raw.push(b'\t'),
                    b'b' => raw.push(8),
                    b'f' => raw.push(12),
                    b'0'..=b'7' => {
                        let mut v = 0u32;
                        let mut k = 0;
                        while k < 3 && i + 1 + k < c.len() && (b'0'..=b'7').contains(&c[i + 1 + k])
                        {
                            v = v * 8 + (c[i + 1 + k] - b'0') as u32;
                            k += 1;
                        }
                        i += k;
                        raw.push((v & 0xff) as u8);
                        continue;
                    }
                    other => raw.push(other),
                }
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
    (raw, i)
}

fn read_hex(c: &[u8], start: usize) -> (Vec<u8>, usize) {
    let mut i = start + 1;
    let mut nib = Vec::new();
    while i < c.len() && c[i] != b'>' {
        if let Some(v) = (c[i] as char).to_digit(16) {
            nib.push(v as u8);
        }
        i += 1;
    }
    if i < c.len() {
        i += 1;
    }
    let mut raw = Vec::new();
    for p in nib.chunks(2) {
        if p.len() == 2 {
            raw.push(p[0] * 16 + p[1]);
        }
    }
    (raw, i)
}

/// Extract text for every page of a PDF in page-tree order.
pub fn pdf(bytes: &[u8]) -> Result<String, String> {
    if !bytes.starts_with(b"%PDF") {
        return Err("pdf: not a PDF file".into());
    }
    let objs = parse_objects(bytes);
    // find catalog -> pages -> kids
    let mut pages: Vec<u32> = Vec::new();
    if let Some(cat) = objs.values().find(|o| o.is_type("Catalog")) {
        if let Some(root) = cat.ref_to("Pages") {
            collect_pages(&objs, root, &mut pages, 0);
        }
    }
    if pages.is_empty() {
        // fallback: any Page object in file order
        for (n, o) in &objs {
            if o.is_type("Page") {
                pages.push(*n);
            }
        }
    }
    if pages.is_empty() {
        // last resort: a PDF without page tree — scan every stream for text ops
        let mut out = String::new();
        for o in objs.values() {
            let Some(data) = &o.stream else { continue };
            let dec = decode_stream(o, data).unwrap_or_else(|_| data.clone());
            if !dec.windows(2).any(|w| w == b"BT") {
                continue;
            }
            let t = pdf_page_text(&dec, &HashMap::new());
            let t = t.trim();
            if !t.is_empty() {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                out.push_str(t);
            }
        }
        return if out.trim().is_empty() {
            Err("pdf: no extractable text (scanned or image-only)".into())
        } else {
            Ok(out)
        };
    }
    let mut out = String::new();
    for pn in pages {
        let Some(page) = objs.get(&pn) else { continue };
        // resources (inherit from parent if absent)
        let mut res_inline: Option<Obj> = None;
        let mut res_obj: Option<&Obj> = None;
        if let Some(r) = page.ref_to("Resources") {
            res_obj = objs.get(&r);
        }
        if res_obj.is_none() {
            // inline /Resources << ... >> dictionary on the page
            if let Some(rv) = page.get("Resources") {
                let t = trim_tok(rv);
                if t.starts_with(b"<<") {
                    let inline = Obj {
                        dict: parse_dict(&t[2..t.len().saturating_sub(2)]),
                        stream: None,
                        raw: t.to_vec(),
                    };
                    // leak-free: borrow from a temporary stored below
                    res_inline = Some(inline);
                }
            }
        }
        let mut res_obj = res_obj.or(res_inline.as_ref());
        if res_obj.is_none() {
            let mut parent = page.ref_to("Parent");
            for _ in 0..16 {
                let Some(p) = parent.and_then(|x| objs.get(&x)) else {
                    break;
                };
                if let Some(r) = p.ref_to("Resources") {
                    res_obj = objs.get(&r);
                    break;
                }
                parent = p.ref_to("Parent");
            }
        }
        let fonts = match res_obj {
            Some(r) => page_fonts(&objs, r),
            None => HashMap::new(),
        };
        // contents: ref or array of refs
        let mut contents: Vec<u32> = Vec::new();
        if let Some(c) = page.get("Contents") {
            let t = trim_tok(c);
            if let Some(r) = parse_ref(t) {
                contents.push(r);
            } else if t.starts_with(b"[") {
                let s = String::from_utf8_lossy(t);
                for part in s.split(" 0 R") {
                    if let Some(last) = part.split_whitespace().last() {
                        if let Ok(n) = last.parse::<u32>() {
                            contents.push(n);
                        }
                    }
                }
            }
        }
        let mut page_out = String::new();
        for cn in contents {
            let Some(co) = objs.get(&cn) else { continue };
            let Some(data) = &co.stream else { continue };
            let dec = decode_stream(co, data).unwrap_or_else(|_| data.clone());
            let t = pdf_page_text(&dec, &fonts);
            if !t.trim().is_empty() {
                if !page_out.is_empty() && !page_out.ends_with('\n') {
                    page_out.push('\n');
                }
                page_out.push_str(t.trim());
            }
        }
        if !page_out.trim().is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(page_out.trim());
        }
    }
    if out.trim().is_empty() {
        Err("pdf: no extractable text (scanned or image-only)".into())
    } else {
        Ok(out)
    }
}

fn collect_pages(objs: &BTreeMap<u32, Obj>, node: u32, out: &mut Vec<u32>, depth: u32) {
    if depth > 64 {
        return;
    }
    let Some(o) = objs.get(&node) else { return };
    if o.is_type("Page") {
        out.push(node);
        return;
    }
    if let Some(kids) = o.get("Kids") {
        let s = String::from_utf8_lossy(trim_tok(kids));
        for part in s.split(" 0 R") {
            if let Some(last) = part.split_whitespace().last() {
                if let Ok(n) = last.parse::<u32>() {
                    collect_pages(objs, n, out, depth + 1);
                }
            }
        }
    }
}

impl Obj {
    pub fn is_type_dbg(&self, t: &str) -> bool {
        self.is_type(t)
    }
    pub fn ref_dbg(&self, key: &str) -> Option<u32> {
        self.ref_to(key)
    }
}

pub fn parse_ref_dbg(v: &[u8]) -> Option<u32> {
    parse_ref(v)
}
impl Obj {
    pub fn name_dbg(&self, k: &str) -> Option<String> {
        self.name(k)
    }
    pub fn get_dbg(&self, k: &str) -> Option<Vec<u8>> {
        self.get(k).map(|x| x.to_vec())
    }
}
