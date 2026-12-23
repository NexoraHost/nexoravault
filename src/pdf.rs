//! Winziger PDF-Schreiber für einfache Briefe (A4, Helvetica, Zeilenumbruch, mehrere Seiten).
//! Keine zusätzliche Bibliothek nötig – Helvetica ist in jedem PDF-Betrachter eingebaut.

/// Zeichenbreiten von Helvetica (1/1000 der Schriftgröße) für ASCII 32–126
const WIDTHS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, // ␠ – /
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, // 0 – ?
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, // @ – O
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, // P – _
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, // ` – o
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584, // p – ~
];

/// Zeichen → WinAnsi-Byte (deutsche Umlaute, €, Anführungszeichen, Gedankenstrich)
fn win_ansi(c: char) -> u8 {
    match c {
        '€' => 0x80,
        '‚' => 0x82,
        '„' => 0x84,
        '…' => 0x85,
        '‰' => 0x89,
        '‹' => 0x8B,
        '›' => 0x9B,
        '™' => 0x99,
        '‘' => 0x91,
        '’' => 0x92,
        '“' => 0x93,
        '”' => 0x94,
        '•' => 0x95,
        '–' => 0x96,
        '—' => 0x97,
        c if (c as u32) < 0x80 && !c.is_control() => c as u8,
        c if (0xA0..=0xFF).contains(&(c as u32)) => c as u32 as u8,
        _ => b'?',
    }
}

/// Kennt die eingebaute Schrift dieses Zeichen?
pub fn printable(c: char) -> bool {
    c == '\n' || c == '?' || win_ansi(c) != b'?'
}

fn width(c: char) -> u32 {
    match c {
        ' '..='~' => WIDTHS[c as usize - 32] as u32,
        'Ä' => 667,
        'Ö' => 778,
        'Ü' => 722,
        'ß' => 611,
        '\u{A0}' => 278,
        '•' => 350,
        '…' | '—' | '™' | '‰' => 1000,
        _ => 556,
    }
}

pub(crate) fn wrap(text: &str, size: f32, max_width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        let mut w = 0f32;
        for word in para.split(' ') {
            let ww: f32 = word.chars().map(|c| width(c) as f32 * size / 1000.0).sum();
            let space = if line.is_empty() { 0.0 } else { 278.0 * size / 1000.0 };
            if !line.is_empty() && w + space + ww > max_width {
                lines.push(std::mem::take(&mut line));
                w = 0.0;
            } else if !line.is_empty() {
                line.push(' ');
                w += space;
            }
            line.push_str(word);
            w += ww;
        }
        lines.push(line);
    }
    lines
}

pub(crate) fn escape(line: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(line.len());
    for c in line.chars() {
        let b = win_ansi(c);
        if matches!(b, b'(' | b')' | b'\\') {
            out.push(b'\\');
        }
        out.push(b);
    }
    out
}

/// Text als PDF (A4). Leerzeilen bleiben erhalten, lange Zeilen werden umbrochen.
pub fn text_pdf(title: &str, text: &str) -> Vec<u8> {
    const W: f32 = 595.0;
    const H: f32 = 842.0;
    const LEFT: f32 = 70.0; // ca. 25 mm wie DIN 5008
    const TOP: f32 = 60.0;
    const BOTTOM: f32 = 60.0;
    const SIZE: f32 = 11.0;
    const LEADING: f32 = 15.0;
    let lines = wrap(text, SIZE, W - LEFT - 57.0);
    let per_page = ((H - TOP - BOTTOM) / LEADING) as usize;
    let pages = lines
        .chunks(per_page.max(1))
        .map(|page| {
            let mut content = format!("BT /F1 {SIZE} Tf {LEADING} TL {LEFT} {} Td\n", H - TOP).into_bytes();
            for line in page {
                content.push(b'(');
                content.extend(escape(line));
                content.extend(b") Tj T*\n");
            }
            content.extend(b"ET");
            content
        })
        .collect();
    assemble(title, pages)
}

/// Überlange „Wörter“ (Internetadressen, Kontonummern) teilen, damit nichts über den Rand läuft
fn split_long(text: &str) -> String {
    text.split(' ').map(|w| w.chars().collect::<Vec<_>>().chunks(70).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join(" ")
}

/// Vertrag als PDF (A4): Überschrift, Absätze, Seitenzahlen. Fett werden Zeilen mit `#` davor und
/// kurze Zeilen, die mit `§` beginnen; Zeilen mit `- ` werden zur Aufzählung.
pub fn contract_pdf(title: &str, text: &str) -> Vec<u8> {
    const LEFT: f32 = 62.0;
    const WIDTH: f32 = 471.0;
    const TOP: f32 = 780.0;
    const BOTTOM: f32 = 62.0;
    const SIZE: f32 = 10.5;
    let mut pages: Vec<Vec<u8>> = vec![Vec::new()];
    let mut y = TOP;
    // keep: so viel Platz muss unter der ersten Zeile noch sein (Überschrift nicht allein am Seitenende)
    let mut put = |font: &str, size: f32, text: &str, indent: f32, keep: f32, y: &mut f32| {
        let lead = size * 1.42;
        let lines = wrap(&split_long(text), size * if font == "F2" { 1.07 } else { 1.0 }, WIDTH - indent);
        for (i, line) in lines.iter().enumerate() {
            if *y - lead - if i == 0 { keep } else { 0.0 } < BOTTOM {
                pages.push(Vec::new());
                *y = TOP;
            }
            *y -= lead;
            let page = pages.last_mut().expect("eine Seite");
            if indent > 0.0 && i == 0 {
                page.extend(format!("BT /{font} {size} Tf {LEFT} {:.1} Td (\\225) Tj ET\n", *y).as_bytes());
            }
            page.extend(format!("BT /{font} {size} Tf {:.1} {:.1} Td (", LEFT + indent, *y).as_bytes());
            page.extend(escape(line));
            page.extend(b") Tj ET\n");
        }
    };
    put("F2", 17.0, title, 0.0, 0.0, &mut y);
    y -= 10.0;
    for line in text.trim_matches('\n').split('\n') {
        let line = line.trim_end();
        let t = line.trim_start();
        if t.is_empty() {
            y -= SIZE * 0.8;
        } else if let Some(h) = t.strip_prefix('#').map(|h| h.trim_start_matches('#').trim()).filter(|h| !h.is_empty()) {
            y -= 5.0;
            put("F2", 12.0, h, 0.0, 45.0, &mut y);
        } else if t.starts_with('§') && t.chars().count() <= 90 && !t.ends_with(['.', ',', ';']) {
            y -= 5.0;
            put("F2", 12.0, t, 0.0, 45.0, &mut y);
        } else if let Some(b) = ["- ", "• ", "* "].iter().find_map(|p| t.strip_prefix(p)) {
            put("F1", SIZE, b.trim(), 13.0, 0.0, &mut y);
        } else {
            put("F1", SIZE, line, 0.0, 0.0, &mut y);
        }
    }
    let n = pages.len();
    let short: String = title.chars().take(80).collect();
    for (i, p) in pages.iter_mut().enumerate() {
        p.extend(format!("0.4 g BT /F1 8 Tf {LEFT} 34 Td (").as_bytes());
        p.extend(escape(&format!("{short} – Seite {} von {n}", i + 1)));
        p.extend(b") Tj ET 0 g");
    }
    assemble(title, pages)
}

/// PDF aus fertigen Seiteninhalten (A4, Schriften F1 Helvetica und F2 Helvetica fett)
fn assemble(title: &str, pages: Vec<Vec<u8>>) -> Vec<u8> {
    const W: f32 = 595.0;
    const H: f32 = 842.0;
    let mut objects: Vec<Vec<u8>> = Vec::new(); // Objekt n steht an Index n-1
    objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objects.push(Vec::new()); // Seitenbaum, wird unten gefüllt
    objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec());
    objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>".to_vec());
    let mut kids = Vec::new();
    for content in pages {
        let content_id = objects.len() + 2;
        let page_id = objects.len() + 1;
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {W} {H}] /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {content_id} 0 R >>").into_bytes());
        let mut stream = format!("<< /Length {} >>\nstream\n", content.len()).into_bytes();
        stream.extend(content);
        stream.extend(b"\nendstream");
        objects.push(stream);
        kids.push(format!("{page_id} 0 R"));
    }
    objects[1] = format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), kids.len()).into_bytes();
    let info_id = objects.len() + 1;
    let mut info = b"<< /Producer (NexoraVault) /Title (".to_vec();
    info.extend(escape(title));
    info.extend(b") >>");
    objects.push(info);

    let mut out = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, obj) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend(obj);
        out.extend(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R /Info {info_id} 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letter() {
        let long = "Sehr geehrte Damen und Herren, hiermit kündige ich den Vertrag (Nr. 123\\4) fristgerecht. ".repeat(80);
        let pdf = text_pdf("Kündigung", &format!("Max Müller\nStraße 1\n\n{long}"));
        let s = String::from_utf8_lossy(&pdf);
        assert!(s.starts_with("%PDF-1.4"));
        assert!(s.contains("/Count 2"), "langer Text → zwei Seiten");
        assert!(s.contains("\\(Nr. 123\\\\4\\)"), "Klammern und Backslash maskiert");
        assert!(pdf.windows(2).any(|w| w == [b'M', 0xFC]), "ü als WinAnsi");
        // xref zeigt auf echte Objekte
        let xref: usize = s.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        assert!(pdf[xref..].starts_with(b"xref"));
    }

    #[test]
    fn contract() {
        let text = format!("§ 1 Leistung\nText (a)\n- Punkt\n# Überschrift\n{}", "Ein langer Absatz über den Server. ".repeat(300));
        let pdf = contract_pdf("Serververtrag", &text);
        let (pages, clean) = crate::signpdf::normalize(&pdf).unwrap();
        assert!(pages >= 2 && clean.starts_with(b"%PDF"));
        let read = pdf_extract::extract_text_from_mem(&pdf).unwrap();
        assert!(read.contains("Leistung") && read.contains("Überschrift") && read.contains("Seite 1 von"), "{read}");
        assert!(!printable('Я') && printable('…') && printable('?'));
    }
}
