//! Pure-Rust zero-dependency PDF writer for instant Image(s) → PDF conversion.
//! Embeds JPEG-encoded pages directly with exact fit or A4 dimensions.

use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

pub struct PdfPageImage {
    pub width: u32,
    pub height: u32,
    pub jpeg_bytes: Vec<u8>,
}

/// Write one or more JPEG images into a single valid PDF 1.4 document.
/// When `a4` is true, each image is centered/fitted inside an A4 page (595×842 pt).
pub fn write_images_pdf(out_path: &Path, pages: &[PdfPageImage], a4: bool) -> io::Result<()> {
    let mut buf: Vec<u8> = Vec::with_capacity(64 * 1024);
    let mut offsets: Vec<usize> = vec![0]; // 1-indexed object offsets

    buf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let n = pages.len();
    // Object layout:
    // 1: Catalog
    // 2: Pages
    // For page i in 0..n:
    //   page_obj    = 3 + i*3
    //   content_obj = 4 + i*3
    //   image_obj   = 5 + i*3

    // 1: Catalog
    offsets.push(buf.len());
    buf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    // 2: Pages
    offsets.push(buf.len());
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + i * 3)).collect();
    writeln!(
        buf,
        "2 0 obj\n<< /Type /Pages /Kids [{}] /Count {} >>\nendobj",
        kids.join(" "),
        n
    )?;

    for (i, img) in pages.iter().enumerate() {
        let page_id = 3 + i * 3;
        let content_id = 4 + i * 3;
        let img_id = 5 + i * 3;

        let iw = img.width.max(1) as f32;
        let ih = img.height.max(1) as f32;

        let (pw, ph, draw_w, draw_h, ox, oy) = if a4 {
            let (aw, ah) = if iw > ih {
                (841.89_f32, 595.28_f32) // landscape A4
            } else {
                (595.28_f32, 841.89_f32) // portrait A4
            };
            let margin = 24.0_f32;
            let scale = ((aw - margin * 2.0) / iw).min((ah - margin * 2.0) / ih);
            let dw = iw * scale;
            let dh = ih * scale;
            (aw, ah, dw, dh, (aw - dw) * 0.5, (ah - dh) * 0.5)
        } else {
            // Exact image fit at 96 DPI (72pt / 96px = 0.75)
            let w = iw * 0.75;
            let h = ih * 0.75;
            (w, h, w, h, 0.0, 0.0)
        };

        let content = format!("q\n{draw_w:.2} 0 0 {draw_h:.2} {ox:.2} {oy:.2} cm\n/Im0 Do\nQ\n");

        // Page object
        offsets.push(buf.len());
        writeln!(
            buf,
            "{page_id} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Resources << /XObject << /Im0 {img_id} 0 R >> >> /Contents {content_id} 0 R >>\nendobj"
        )?;

        // Content stream
        offsets.push(buf.len());
        writeln!(
            buf,
            "{content_id} 0 obj\n<< /Length {} >>\nstream\n{content}endstream\nendobj",
            content.len()
        )?;

        // Image XObject (DCTDecode = raw JPEG)
        offsets.push(buf.len());
        writeln!(
            buf,
            "{img_id} 0 obj\n<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream",
            img.width,
            img.height,
            img.jpeg_bytes.len()
        )?;
        buf.extend_from_slice(&img.jpeg_bytes);
        buf.extend_from_slice(b"\nendstream\nendobj\n");
    }

    let xref_pos = buf.len();
    writeln!(buf, "xref\n0 {}", offsets.len())?;
    writeln!(buf, "0000000000 65535 f ")?;
    for off in offsets.iter().skip(1) {
        writeln!(buf, "{off:010} 00000 n ")?;
    }
    writeln!(
        buf,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF",
        offsets.len()
    )?;

    let mut file = File::create(out_path)?;
    file.write_all(&buf)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn writes_valid_multipage_a4_pdf() {
        let dir = std::env::temp_dir().join("litefiles_pdf_test");
        let _ = fs::create_dir_all(&dir);
        let out = dir.join("multi.pdf");
        let pages = vec![
            PdfPageImage {
                width: 800,
                height: 600,
                jpeg_bytes: vec![0xFF, 0xD8, 0xFF, 0xD9],
            },
            PdfPageImage {
                width: 600,
                height: 800,
                jpeg_bytes: vec![0xFF, 0xD8, 0xFF, 0xD9],
            },
        ];
        write_images_pdf(&out, &pages, true).unwrap();
        let bytes = fs::read(&out).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(bytes.starts_with(b"%PDF-1.4"));
        assert!(text.contains("/Count 2"));
        assert!(text.contains("841.89 595.28")); // landscape A4
        assert!(text.contains("595.28 841.89")); // portrait A4
        assert!(text.contains("%%EOF"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn writes_empty_pdf_without_panicking() {
        let dir = std::env::temp_dir().join("litefiles_pdf_empty_test");
        let _ = fs::create_dir_all(&dir);
        let out = dir.join("empty.pdf");
        write_images_pdf(&out, &[], false).unwrap();
        let bytes = fs::read(&out).unwrap();
        assert!(bytes.starts_with(b"%PDF-1.4"));
        assert!(String::from_utf8_lossy(&bytes).contains("/Count 0"));
        let _ = fs::remove_dir_all(&dir);
    }
}
