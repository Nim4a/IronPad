//! Arabic/Persian shaping for egui-drawn labels (egui 0.31 lays out text
//! strictly left-to-right without bidi reordering). Presentation forms are
//! generated from the arabic-reshaper letter tables (isolated, initial, medial, final).

/// (base, [isolated, initial, medial, final]) — 0 = form not available.
const FORMS: &[(u32, [u32; 4])] = &[
    (0x0621, [0xFE80, 0x0000, 0x0000, 0x0000]),
    (0x0622, [0xFE81, 0x0000, 0x0000, 0xFE82]),
    (0x0623, [0xFE83, 0x0000, 0x0000, 0xFE84]),
    (0x0624, [0xFE85, 0x0000, 0x0000, 0xFE86]),
    (0x0625, [0xFE87, 0x0000, 0x0000, 0xFE88]),
    (0x0626, [0xFE89, 0xFE8B, 0xFE8C, 0xFE8A]),
    (0x0627, [0xFE8D, 0x0000, 0x0000, 0xFE8E]),
    (0x0628, [0xFE8F, 0xFE91, 0xFE92, 0xFE90]),
    (0x0629, [0xFE93, 0x0000, 0x0000, 0xFE94]),
    (0x062A, [0xFE95, 0xFE97, 0xFE98, 0xFE96]),
    (0x062B, [0xFE99, 0xFE9B, 0xFE9C, 0xFE9A]),
    (0x062C, [0xFE9D, 0xFE9F, 0xFEA0, 0xFE9E]),
    (0x062D, [0xFEA1, 0xFEA3, 0xFEA4, 0xFEA2]),
    (0x062E, [0xFEA5, 0xFEA7, 0xFEA8, 0xFEA6]),
    (0x062F, [0xFEA9, 0x0000, 0x0000, 0xFEAA]),
    (0x0630, [0xFEAB, 0x0000, 0x0000, 0xFEAC]),
    (0x0631, [0xFEAD, 0x0000, 0x0000, 0xFEAE]),
    (0x0632, [0xFEAF, 0x0000, 0x0000, 0xFEB0]),
    (0x0633, [0xFEB1, 0xFEB3, 0xFEB4, 0xFEB2]),
    (0x0634, [0xFEB5, 0xFEB7, 0xFEB8, 0xFEB6]),
    (0x0635, [0xFEB9, 0xFEBB, 0xFEBC, 0xFEBA]),
    (0x0636, [0xFEBD, 0xFEBF, 0xFEC0, 0xFEBE]),
    (0x0637, [0xFEC1, 0xFEC3, 0xFEC4, 0xFEC2]),
    (0x0638, [0xFEC5, 0xFEC7, 0xFEC8, 0xFEC6]),
    (0x0639, [0xFEC9, 0xFECB, 0xFECC, 0xFECA]),
    (0x063A, [0xFECD, 0xFECF, 0xFED0, 0xFECE]),
    (0x0640, [0x0640, 0x0640, 0x0640, 0x0640]),
    (0x0641, [0xFED1, 0xFED3, 0xFED4, 0xFED2]),
    (0x0642, [0xFED5, 0xFED7, 0xFED8, 0xFED6]),
    (0x0643, [0xFED9, 0xFEDB, 0xFEDC, 0xFEDA]),
    (0x0644, [0xFEDD, 0xFEDF, 0xFEE0, 0xFEDE]),
    (0x0645, [0xFEE1, 0xFEE3, 0xFEE4, 0xFEE2]),
    (0x0646, [0xFEE5, 0xFEE7, 0xFEE8, 0xFEE6]),
    (0x0647, [0xFEE9, 0xFEEB, 0xFEEC, 0xFEEA]),
    (0x0648, [0xFEED, 0x0000, 0x0000, 0xFEEE]),
    (0x0649, [0xFEEF, 0xFBE8, 0xFBE9, 0xFEF0]),
    (0x064A, [0xFEF1, 0xFEF3, 0xFEF4, 0xFEF2]),
    (0x0671, [0xFB50, 0x0000, 0x0000, 0xFB51]),
    (0x0677, [0xFBDD, 0x0000, 0x0000, 0x0000]),
    (0x0679, [0xFB66, 0xFB68, 0xFB69, 0xFB67]),
    (0x067A, [0xFB5E, 0xFB60, 0xFB61, 0xFB5F]),
    (0x067B, [0xFB52, 0xFB54, 0xFB55, 0xFB53]),
    (0x067E, [0xFB56, 0xFB58, 0xFB59, 0xFB57]),
    (0x067F, [0xFB62, 0xFB64, 0xFB65, 0xFB63]),
    (0x0680, [0xFB5A, 0xFB5C, 0xFB5D, 0xFB5B]),
    (0x0683, [0xFB76, 0xFB78, 0xFB79, 0xFB77]),
    (0x0684, [0xFB72, 0xFB74, 0xFB75, 0xFB73]),
    (0x0686, [0xFB7A, 0xFB7C, 0xFB7D, 0xFB7B]),
    (0x0687, [0xFB7E, 0xFB80, 0xFB81, 0xFB7F]),
    (0x0688, [0xFB88, 0x0000, 0x0000, 0xFB89]),
    (0x068C, [0xFB84, 0x0000, 0x0000, 0xFB85]),
    (0x068D, [0xFB82, 0x0000, 0x0000, 0xFB83]),
    (0x068E, [0xFB86, 0x0000, 0x0000, 0xFB87]),
    (0x0691, [0xFB8C, 0x0000, 0x0000, 0xFB8D]),
    (0x0695, [0x0695, 0x0000, 0x0000, 0xE001]),
    (0x0698, [0xFB8A, 0x0000, 0x0000, 0xFB8B]),
    (0x06A4, [0xFB6A, 0xFB6C, 0xFB6D, 0xFB6B]),
    (0x06A6, [0xFB6E, 0xFB70, 0xFB71, 0xFB6F]),
    (0x06A9, [0xFB8E, 0xFB90, 0xFB91, 0xFB8F]),
    (0x06AD, [0xFBD3, 0xFBD5, 0xFBD6, 0xFBD4]),
    (0x06AF, [0xFB92, 0xFB94, 0xFB95, 0xFB93]),
    (0x06B1, [0xFB9A, 0xFB9C, 0xFB9D, 0xFB9B]),
    (0x06B3, [0xFB96, 0xFB98, 0xFB99, 0xFB97]),
    (0x06B5, [0x06B5, 0xE008, 0xE009, 0xE007]),
    (0x06BA, [0xFB9E, 0x0000, 0x0000, 0xFB9F]),
    (0x06BB, [0xFBA0, 0xFBA2, 0xFBA3, 0xFBA1]),
    (0x06BE, [0xFBAA, 0xFBAC, 0xFBAD, 0xFBAB]),
    (0x06C0, [0xFBA4, 0x0000, 0x0000, 0xFBA5]),
    (0x06C1, [0xFBA6, 0xFBA8, 0xFBA9, 0xFBA7]),
    (0x06C5, [0xFBE0, 0x0000, 0x0000, 0xFBE1]),
    (0x06C6, [0xFBD9, 0x0000, 0x0000, 0xFBDA]),
    (0x06C7, [0xFBD7, 0x0000, 0x0000, 0xFBD8]),
    (0x06C8, [0xFBDB, 0x0000, 0x0000, 0xFBDC]),
    (0x06C9, [0xFBE2, 0x0000, 0x0000, 0xFBE3]),
    (0x06CB, [0xFBDE, 0x0000, 0x0000, 0xFBDF]),
    (0x06CC, [0xFBFC, 0xFBFE, 0xFBFF, 0xFBFD]),
    (0x06CE, [0x06CE, 0xE005, 0xE006, 0xE004]),
    (0x06D0, [0xFBE4, 0xFBE6, 0xFBE7, 0xFBE5]),
    (0x06D2, [0xFBAE, 0x0000, 0x0000, 0xFBAF]),
    (0x06D3, [0xFBB0, 0x0000, 0x0000, 0xFBB1]),
    (0x06D5, [0x06D5, 0x0000, 0x0000, 0xE000]),
    (0x200D, [0x200D, 0x200D, 0x200D, 0x200D]),
];

/// lam + alef variant -> (isolated ligature, final ligature)
const LIG: &[(u32, u32, u32)] = &[
    (0x0627, 0xFEFB, 0xFEFC),
    (0x0622, 0xFEF5, 0xFEF6),
    (0x0623, 0xFEF7, 0xFEF8),
    (0x0625, 0xFEF9, 0xFEFA),
];

fn forms(c: char) -> Option<[u32; 4]> {
    let u = c as u32;
    FORMS
        .binary_search_by_key(&u, |e| e.0)
        .ok()
        .map(|i| FORMS[i].1)
}

fn is_transparent(c: char) -> bool {
    let u = c as u32;
    u == 0x0640
        || u == 0x200D
        || (0x064B..=0x065F).contains(&u)
        || u == 0x0670
        || (0x06D6..=0x06ED).contains(&u)
        || (0x0610..=0x061A).contains(&u)
}

fn joins_from_prev(chars: &[char], i: usize) -> bool {
    let mut k = i;
    while k > 0 {
        k -= 1;
        let c = chars[k];
        if is_transparent(c) {
            continue;
        }
        if c == '\u{200C}' {
            return false;
        }
        return match forms(c) {
            Some(f) => f[1] != 0,
            None => false,
        };
    }
    false
}

fn joins_from_next(chars: &[char], i: usize) -> bool {
    let mut k = i + 1;
    while k < chars.len() {
        let c = chars[k];
        if is_transparent(c) {
            k += 1;
            continue;
        }
        if c == '\u{200C}' {
            return false;
        }
        return match forms(c) {
            Some(f) => f[3] != 0,
            None => false,
        };
    }
    false
}

/// Shape logical Persian/Arabic text into presentation forms (contextual forms,
/// lam-alef ligatures). Non-Arabic characters pass through untouched.
pub fn shape(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len() * 2);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if forms(c).is_none() {
            out.push(c);
            i += 1;
            continue;
        }
        if c == '\u{0644}' {
            if let Some(&next) = chars.get(i + 1) {
                if let Some(&(_, iso, fin)) = LIG.iter().find(|e| e.0 == next as u32) {
                    let code = if joins_from_prev(&chars, i) { fin } else { iso };
                    if let Some(ch) = char::from_u32(code) {
                        out.push(ch);
                    }
                    i += 2;
                    continue;
                }
            }
        }
        let f = forms(c).unwrap();
        let jp = joins_from_prev(&chars, i);
        let jn = joins_from_next(&chars, i);
        let code = if jp && jn && f[2] != 0 {
            f[2]
        } else if jp && f[3] != 0 {
            f[3]
        } else if jn && f[1] != 0 {
            f[1]
        } else {
            f[0]
        };
        out.push(char::from_u32(code).unwrap_or(c));
        i += 1;
    }
    out
}

/// Label text ready for egui: shaped and reordered into visual order when it
/// contains RTL characters, so the left-to-right egui layout draws it correctly.
pub fn label(s: &str) -> String {
    if !s.chars().any(crate::pdfread::is_rtl_char) {
        return s.to_string();
    }
    crate::pdfread::flip_visual_line(&shape(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<String> {
        s.chars().map(|c| format!("{:04X}", c as u32)).collect()
    }

    #[test]
    fn shapes_contextual_forms_like_reshaper() {
        // reference output from python arabic_reshaper
        assert_eq!(hex(&shape("سلام")), vec!["FEB3", "FEFC", "FEE1"]);
        assert_eq!(
            hex(&shape("کیمیا")),
            vec!["FB90", "FBFF", "FEE4", "FBFF", "FE8E"]
        );
        assert_eq!(
            hex(&shape("خوانایی")),
            vec!["FEA7", "FEEE", "FE8D", "FEE7", "FE8E", "FBFE", "FBFD"]
        );
    }

    #[test]
    fn keeps_non_arabic_untouched() {
        assert_eq!(shape("abc 123"), "abc 123");
        assert_eq!(shape("report.pdf"), "report.pdf");
    }

    #[test]
    fn zwnj_breaks_joining() {
        assert_eq!(
            hex(&shape("مدرسه\u{200C}")),
            vec!["FEE3", "FEAA", "FEAD", "FEB3", "FEEA", "200C"]
        );
    }

    #[test]
    fn reorders_label_to_visual() {
        let v = label("خوانایی.pdf");
        assert_eq!(
            hex(&v),
            vec![
                "0070", "0064", "0066", "002E", "FBFD", "FBFE", "FE8E", "FEE7", "FE8D", "FEEE",
                "FEA7"
            ]
        );
        assert_eq!(label("plain.txt"), "plain.txt");
    }
}
