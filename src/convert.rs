//! Core offline conversion router for `liteconvert`.
//! Runs built-in pure-Rust converters first (instant, zero external deps),
//! then delegates heavy formats to locally-detected engines (`ffmpeg`, `soffice`,
//! `pandoc`, `ebook-convert`). Never uploads anything anywhere.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::Instant;

use image::imageops::FilterType;
use image::ImageFormat;

use crate::engines::{silent_command, DetectedEngines};
use crate::pdf_writer::{write_images_pdf, PdfPageImage};
use crate::zip_writer::write_zip;

#[derive(Debug, Clone)]
pub struct ConvertPreset {
    pub quality: u8,
    pub max_dim: Option<u32>,
    pub grayscale: bool,
    pub pdf_a4: bool,
    pub merge_pdf: bool,
    pub output_dir: Option<PathBuf>,
}

impl Default for ConvertPreset {
    fn default() -> Self {
        Self {
            quality: 88,
            max_dim: None,
            grayscale: false,
            pdf_a4: true,
            merge_pdf: false,
            output_dir: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ConvertResult {
    pub input: PathBuf,
    pub output: Option<PathBuf>,
    pub target_fmt: String,
    pub ok: bool,
    pub message: String,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileCategory {
    Image,
    Pdf,
    Office,
    Video,
    Audio,
    Subtitle,
    Data,
    Text,
    Ebook,
    Archive,
    Other,
}

pub fn categorize_ext(ext: &str) -> FileCategory {
    match ext.to_ascii_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "jfif" | "webp" | "gif" | "bmp" | "ico" | "tif" | "tiff"
        | "heic" | "heif" | "avif" | "svg" | "psd" => FileCategory::Image,
        "pdf" => FileCategory::Pdf,
        "docx" | "doc" | "xlsx" | "xls" | "xlsm" | "pptx" | "ppt" | "odt" | "ods" | "odp"
        | "rtf" | "hwp" | "hwpx" => FileCategory::Office,
        "mp4" | "mkv" | "mov" | "webm" | "avi" | "m4v" | "flv" | "wmv" => FileCategory::Video,
        "mp3" | "wav" | "flac" | "m4a" | "aac" | "ogg" | "opus" | "wma" => FileCategory::Audio,
        "srt" | "vtt" | "ass" | "ssa" | "lrc" => FileCategory::Subtitle,
        "csv" | "tsv" | "json" | "yaml" | "yml" | "toml" | "xml" => FileCategory::Data,
        "txt" | "md" | "markdown" | "html" | "htm" | "log" | "rst" => FileCategory::Text,
        "epub" | "mobi" | "azw3" | "azw" | "cbz" => FileCategory::Ebook,
        "zip" | "7z" | "rar" | "tar" | "gz" => FileCategory::Archive,
        _ => FileCategory::Other,
    }
}

pub fn ext_of(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default()
}

/// Return the smart radial-wheel target formats tailored to the dropped files.
pub fn targets_for_files(files: &[PathBuf]) -> Vec<&'static str> {
    if files.is_empty() {
        return vec!["png", "jpg", "webp", "pdf", "zip", "mp3", "mp4", "txt"];
    }
    let cat = categorize_ext(&ext_of(&files[0]));
    match cat {
        FileCategory::Image => vec!["png", "jpg", "webp", "pdf", "bmp", "ico", "tiff", "gif", "zip"],
        FileCategory::Pdf => vec!["png", "jpg", "docx", "pptx", "txt", "html", "zip"],
        FileCategory::Office => vec!["pdf", "docx", "xlsx", "pptx", "txt", "html", "zip"],
        FileCategory::Video => vec!["mp4", "webm", "mkv", "mov", "gif", "mp3", "wav", "zip"],
        FileCategory::Audio => vec!["mp3", "wav", "flac", "m4a", "ogg", "opus", "zip"],
        FileCategory::Subtitle => vec!["vtt", "srt", "txt", "zip"],
        FileCategory::Data => vec!["json", "csv", "tsv", "txt", "html", "zip"],
        FileCategory::Text => vec!["html", "md", "txt", "pdf", "docx", "zip"],
        FileCategory::Ebook => vec!["pdf", "epub", "mobi", "azw3", "txt", "zip"],
        FileCategory::Archive => vec!["zip"],
        FileCategory::Other => vec!["zip", "pdf", "txt", "png", "jpg"],
    }
}

/// Build output path next to the original file (or in `preset.output_dir`), avoiding overwrites.
pub fn compute_output_path(input: &Path, target_fmt: &str, out_dir: Option<&Path>) -> PathBuf {
    let dir = out_dir
        .or_else(|| input.parent())
        .unwrap_or_else(|| Path::new("."));
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("converted");
    let ext = target_fmt.trim_start_matches('.').to_ascii_lowercase();
    let candidate = dir.join(format!("{stem}.{ext}"));
    if !candidate.exists() && candidate != input {
        return candidate;
    }
    for i in 1..1000 {
        let numbered = dir.join(format!("{stem} ({i}).{ext}"));
        if !numbered.exists() {
            return numbered;
        }
    }
    dir.join(format!("{stem}_out.{ext}"))
}

/// Convert a batch of files (supports merging multiple images into one PDF or packing into one ZIP).
pub fn convert_batch(
    inputs: &[PathBuf],
    target_fmt: &str,
    preset: &ConvertPreset,
    engines: &DetectedEngines,
) -> Vec<ConvertResult> {
    if inputs.is_empty() {
        return Vec::new();
    }
    let fmt = target_fmt.trim_start_matches('.').to_ascii_lowercase();

    // Special batch pack: any files → single ZIP
    if fmt == "zip" {
        let start = Instant::now();
        let out_path = compute_output_path(&inputs[0], "zip", preset.output_dir.as_deref());
        let res = write_zip(&out_path, inputs);
        let elapsed_ms = start.elapsed().as_millis() as u64;
        return vec![match res {
            Ok(()) => ConvertResult {
                input: inputs[0].clone(),
                output: Some(out_path),
                target_fmt: fmt,
                ok: true,
                message: format!("Packed {} file(s) into ZIP", inputs.len()),
                elapsed_ms,
            },
            Err(e) => ConvertResult {
                input: inputs[0].clone(),
                output: None,
                target_fmt: fmt,
                ok: false,
                message: e.to_string(),
                elapsed_ms,
            },
        }];
    }

    // Special batch merge: multiple images → single PDF
    if fmt == "pdf"
        && preset.merge_pdf
        && inputs.len() > 1
        && inputs.iter().all(|p| categorize_ext(&ext_of(p)) == FileCategory::Image)
    {
        let start = Instant::now();
        let out_path = compute_output_path(&inputs[0], "pdf", preset.output_dir.as_deref());
        let res = merge_images_to_pdf(inputs, &out_path, preset);
        let elapsed_ms = start.elapsed().as_millis() as u64;
        return vec![match res {
            Ok(()) => ConvertResult {
                input: inputs[0].clone(),
                output: Some(out_path),
                target_fmt: fmt,
                ok: true,
                message: format!("Merged {} images into PDF", inputs.len()),
                elapsed_ms,
            },
            Err(e) => ConvertResult {
                input: inputs[0].clone(),
                output: None,
                target_fmt: fmt,
                ok: false,
                message: e,
                elapsed_ms,
            },
        }];
    }

    if inputs.len() == 1 {
        return vec![convert_one(&inputs[0], &fmt, preset, engines)];
    }

    // Bounded parallelism (max 4 workers) cuts batch conversion time sharply while keeping CPU/RAM low.
    let workers = std::thread::available_parallelism()
        .map(|n| n.get().min(4))
        .unwrap_or(2)
        .min(inputs.len());
    let chunk_size = (inputs.len() + workers - 1) / workers;
    let mut results = Vec::with_capacity(inputs.len());
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for chunk in inputs.chunks(chunk_size) {
            let fmt_ref = fmt.as_str();
            handles.push(scope.spawn(move || {
                chunk
                    .iter()
                    .map(|p| convert_one(p, fmt_ref, preset, engines))
                    .collect::<Vec<_>>()
            }));
        }
        for h in handles {
            if let Ok(mut part) = h.join() {
                results.append(&mut part);
            }
        }
    });
    results
}

pub fn convert_one(
    input: &Path,
    target_fmt: &str,
    preset: &ConvertPreset,
    engines: &DetectedEngines,
) -> ConvertResult {
    let start = Instant::now();
    let fmt = target_fmt.trim_start_matches('.').to_ascii_lowercase();
    let out_path = compute_output_path(input, &fmt, preset.output_dir.as_deref());
    if let Some(parent) = out_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let in_ext = ext_of(input);
    let in_cat = categorize_ext(&in_ext);

    let outcome: Result<String, String> = match (in_cat, fmt.as_str()) {
        // 1. Built-in Image → Image
        (FileCategory::Image, "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "tif" | "tiff") => {
            convert_image(input, &out_path, &fmt, preset)
        }
        // 2. Built-in Image → PDF
        (FileCategory::Image, "pdf") => merge_images_to_pdf(&[input.to_path_buf()], &out_path, preset)
            .map(|_| "Converted image to PDF".to_string()),
        // 2b. Built-in Windows 11 PDF → Image (via WinRT Windows.Data.Pdf, zero extra installs!)
        (FileCategory::Pdf, "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff") => {
            convert_pdf_to_image(input, &out_path, &fmt, preset)
        }
        // 2c. Built-in PDF → DOCX / PPTX / TXT / MD / HTML (zero LibreOffice required!)
        (FileCategory::Pdf, "docx") => convert_pdf_to_docx(input, &out_path, engines),
        (FileCategory::Pdf, "pptx") => convert_pdf_to_pptx(input, &out_path, engines),
        (FileCategory::Pdf, "txt" | "md") => convert_pdf_to_txt(input, &out_path, engines),
        (FileCategory::Pdf, "html") => convert_pdf_to_html(input, &out_path, engines),
        // 3. Built-in Subtitles: SRT ↔ VTT
        (FileCategory::Subtitle, "vtt") if in_ext == "srt" => convert_srt_to_vtt(input, &out_path),
        (FileCategory::Subtitle, "srt") if in_ext == "vtt" => convert_vtt_to_srt(input, &out_path),
        // 4. Built-in Text / Markup: TXT ↔ MD ↔ HTML
        (FileCategory::Text, "html") => convert_text_to_html(input, &out_path),
        (FileCategory::Text, "txt" | "md") => convert_markup_to_text(input, &out_path, &in_ext),
        // 5. Built-in Tabular Data: CSV ↔ TSV ↔ JSON
        (FileCategory::Data, "tsv") if in_ext == "csv" => convert_delim(input, &out_path, ',', '\t'),
        (FileCategory::Data, "csv") if in_ext == "tsv" => convert_delim(input, &out_path, '\t', ','),
        (FileCategory::Data, "json") if in_ext == "csv" || in_ext == "tsv" => {
            convert_delim_to_json(input, &out_path, if in_ext == "tsv" { '\t' } else { ',' })
        }
        // 6. Optional local FFmpeg (Video / Audio / HEIC / AVIF / subtitles)
        (FileCategory::Video | FileCategory::Audio | FileCategory::Subtitle, _) => {
            run_ffmpeg(input, &out_path, &fmt, preset, engines)
        }
        (FileCategory::Image, _) => run_ffmpeg(input, &out_path, &fmt, preset, engines),
        // 7. Office / PDF / Text→PDF/DOCX (LibreOffice / Pandoc / Word·PPT·Excel COM)
        (FileCategory::Office | FileCategory::Pdf, _) => {
            run_office_or_pandoc(input, &out_path, &fmt, engines)
        }
        (FileCategory::Text, "pdf" | "docx" | "epub") => {
            run_office_or_pandoc(input, &out_path, &fmt, engines)
        }
        // 8. Optional local Calibre (E-books)
        (FileCategory::Ebook, _) => run_calibre(input, &out_path, engines),
        // Fallback: try ZIP or inform clearly
        (_, "zip") => write_zip(&out_path, &[input.to_path_buf()])
            .map(|_| "Packed into ZIP".to_string())
            .map_err(|e| e.to_string()),
        _ => Err(format!("No offline route from .{in_ext} to .{fmt}")),
    };

    let elapsed_ms = start.elapsed().as_millis() as u64;
    match outcome {
        Ok(msg) => ConvertResult {
            input: input.to_path_buf(),
            output: Some(out_path),
            target_fmt: fmt,
            ok: true,
            message: msg,
            elapsed_ms,
        },
        Err(err) => ConvertResult {
            input: input.to_path_buf(),
            output: None,
            target_fmt: fmt,
            ok: false,
            message: err,
            elapsed_ms,
        },
    }
}

fn load_and_transform_image(input: &Path, preset: &ConvertPreset) -> Result<image::DynamicImage, String> {
    let mut img = image::open(input).map_err(|e| format!("Failed to decode image: {e}"))?;
    if let Some(max_d) = preset.max_dim {
        if img.width() > max_d || img.height() > max_d {
            img = img.resize(max_d, max_d, FilterType::Triangle);
        }
    }
    if preset.grayscale {
        img = img.grayscale();
    }
    Ok(img)
}

fn convert_image(input: &Path, out_path: &Path, fmt: &str, preset: &ConvertPreset) -> Result<String, String> {
    let img = load_and_transform_image(input, preset)?;
    match fmt {
        "jpg" | "jpeg" => {
            let rgb = img.to_rgb8();
            let mut file = fs::File::create(out_path).map_err(|e| e.to_string())?;
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, preset.quality);
            enc.encode_image(&rgb).map_err(|e| e.to_string())?;
        }
        "ico" => {
            let resized = if img.width() > 256 || img.height() > 256 {
                img.resize(256, 256, FilterType::Triangle)
            } else {
                img
            };
            resized.save_with_format(out_path, ImageFormat::Ico).map_err(|e| e.to_string())?;
        }
        "png" => img.save_with_format(out_path, ImageFormat::Png).map_err(|e| e.to_string())?,
        "webp" => img.save_with_format(out_path, ImageFormat::WebP).map_err(|e| e.to_string())?,
        "gif" => img.save_with_format(out_path, ImageFormat::Gif).map_err(|e| e.to_string())?,
        "bmp" => img.save_with_format(out_path, ImageFormat::Bmp).map_err(|e| e.to_string())?,
        "tif" | "tiff" => img.save_with_format(out_path, ImageFormat::Tiff).map_err(|e| e.to_string())?,
        other => return Err(format!("Unsupported image output: .{other}")),
    }
    Ok(format!("Converted to .{}", fmt.to_ascii_uppercase()))
}

fn merge_images_to_pdf(inputs: &[PathBuf], out_path: &Path, preset: &ConvertPreset) -> Result<(), String> {
    let mut pages = Vec::with_capacity(inputs.len());
    for p in inputs {
        let img = load_and_transform_image(p, preset)?;
        let rgb = img.to_rgb8();
        let (w, h) = (rgb.width(), rgb.height());
        let mut jpeg_bytes = Vec::new();
        let mut cursor = Cursor::new(&mut jpeg_bytes);
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cursor, preset.quality);
        enc.encode_image(&rgb).map_err(|e| e.to_string())?;
        pages.push(PdfPageImage {
            width: w,
            height: h,
            jpeg_bytes,
        });
    }
    write_images_pdf(out_path, &pages, preset.pdf_a4).map_err(|e| e.to_string())
}

fn convert_pdf_to_image(
    input: &Path,
    out_path: &Path,
    fmt: &str,
    preset: &ConvertPreset,
) -> Result<String, String> {
    let target_w = preset.max_dim.unwrap_or(1440);
    let (_total, w, h, rgba) = crate::win_shell::render_pdf_page(input, 0, target_w)?;
    let img_buf = image::RgbaImage::from_raw(w as u32, h as u32, rgba)
        .ok_or_else(|| "Failed to construct image buffer from PDF page".to_string())?;
    let mut img = image::DynamicImage::ImageRgba8(img_buf);
    if preset.grayscale {
        img = img.grayscale();
    }
    match fmt {
        "jpg" | "jpeg" => {
            let rgb = img.to_rgb8();
            let mut file = fs::File::create(out_path).map_err(|e| e.to_string())?;
            let mut enc =
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, preset.quality);
            enc.encode_image(&rgb).map_err(|e| e.to_string())?;
        }
        "png" => img
            .save_with_format(out_path, ImageFormat::Png)
            .map_err(|e| e.to_string())?,
        "webp" => img
            .save_with_format(out_path, ImageFormat::WebP)
            .map_err(|e| e.to_string())?,
        "bmp" => img
            .save_with_format(out_path, ImageFormat::Bmp)
            .map_err(|e| e.to_string())?,
        "tif" | "tiff" => img
            .save_with_format(out_path, ImageFormat::Tiff)
            .map_err(|e| e.to_string())?,
        other => return Err(format!("Unsupported image output: .{other}")),
    }
    Ok(format!("Converted PDF page 1 → .{}", fmt.to_ascii_uppercase()))
}

fn convert_srt_to_vtt(input: &Path, out_path: &Path) -> Result<String, String> {
    let text = fs::read_to_string(input).map_err(|e| e.to_string())?;
    let mut out = String::from("WEBVTT\n\n");
    for line in text.lines() {
        if line.contains("-->") {
            out.push_str(&line.replace(',', "."));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    fs::write(out_path, out).map_err(|e| e.to_string())?;
    Ok("Converted SRT → WebVTT".to_string())
}

fn convert_vtt_to_srt(input: &Path, out_path: &Path) -> Result<String, String> {
    let text = fs::read_to_string(input).map_err(|e| e.to_string())?;
    let mut out = String::new();
    let mut cue_idx = 1usize;
    let mut prev_blank = true;
    for line in text.lines() {
        if line.starts_with("WEBVTT") || line.starts_with("NOTE") {
            continue;
        }
        if line.contains("-->") {
            if prev_blank {
                out.push_str(&format!("{cue_idx}\n"));
                cue_idx += 1;
            }
            out.push_str(&line.replace('.', ","));
            out.push('\n');
            prev_blank = false;
        } else if line.trim().is_empty() {
            out.push('\n');
            prev_blank = true;
        } else {
            out.push_str(line);
            out.push('\n');
            prev_blank = false;
        }
    }
    fs::write(out_path, out).map_err(|e| e.to_string())?;
    Ok("Converted WebVTT → SRT".to_string())
}

fn convert_text_to_html(input: &Path, out_path: &Path) -> Result<String, String> {
    let text = fs::read_to_string(input).map_err(|e| e.to_string())?;
    let title = input.file_stem().and_then(|s| s.to_str()).unwrap_or("Document");
    let mut body = String::new();
    for line in text.lines() {
        let esc = line
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        if let Some(h) = esc.strip_prefix("### ") {
            body.push_str(&format!("<h3>{h}</h3>\n"));
        } else if let Some(h) = esc.strip_prefix("## ") {
            body.push_str(&format!("<h2>{h}</h2>\n"));
        } else if let Some(h) = esc.strip_prefix("# ") {
            body.push_str(&format!("<h1>{h}</h1>\n"));
        } else if esc.trim().is_empty() {
            body.push_str("<br>\n");
        } else {
            body.push_str(&format!("<p>{esc}</p>\n"));
        }
    }
    let html = format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>{title}</title>\
        <style>body{{font-family:system-ui,sans-serif;max-width:760px;margin:2rem auto;padding:0 1rem;line-height:1.55}}</style>\
        </head><body>\n{body}</body></html>\n"
    );
    fs::write(out_path, html).map_err(|e| e.to_string())?;
    Ok("Converted to HTML".to_string())
}

fn convert_markup_to_text(input: &Path, out_path: &Path, in_ext: &str) -> Result<String, String> {
    let text = fs::read_to_string(input).map_err(|e| e.to_string())?;
    let out = if in_ext == "html" || in_ext == "htm" {
        let mut s = String::with_capacity(text.len());
        let mut in_tag = false;
        for ch in text.chars() {
            match ch {
                '<' => in_tag = true,
                '>' => in_tag = false,
                _ if !in_tag => s.push(ch),
                _ => {}
            }
        }
        s.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">")
    } else {
        text
    };
    fs::write(out_path, out).map_err(|e| e.to_string())?;
    Ok("Converted text".to_string())
}

fn convert_delim(input: &Path, out_path: &Path, from: char, to: char) -> Result<String, String> {
    let text = fs::read_to_string(input).map_err(|e| e.to_string())?;
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let fields = split_delim_line(line, from);
        let escaped: Vec<String> = fields
            .into_iter()
            .map(|f| {
                if f.contains(to) || f.contains('"') {
                    format!("\"{}\"", f.replace('"', "\"\""))
                } else {
                    f
                }
            })
            .collect();
        out.push_str(&escaped.join(&to.to_string()));
        out.push('\n');
    }
    fs::write(out_path, out).map_err(|e| e.to_string())?;
    Ok("Converted table".to_string())
}

fn convert_delim_to_json(input: &Path, out_path: &Path, delim: char) -> Result<String, String> {
    let text = fs::read_to_string(input).map_err(|e| e.to_string())?;
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let Some(hdr_line) = lines.next() else {
        return Err("Empty table file".to_string());
    };
    let headers = split_delim_line(hdr_line, delim);
    let mut items = Vec::new();
    for line in lines {
        let vals = split_delim_line(line, delim);
        let pairs: Vec<String> = headers
            .iter()
            .enumerate()
            .map(|(i, k)| {
                let v = vals.get(i).map(|s| s.as_str()).unwrap_or("");
                format!("  \"{}\": \"{}\"", json_esc(k), json_esc(v))
            })
            .collect();
        items.push(format!("{{\n{}\n}}", pairs.join(",\n")));
    }
    let json = format!("[\n{}\n]\n", items.join(",\n"));
    fs::write(out_path, json).map_err(|e| e.to_string())?;
    Ok("Converted table → JSON".to_string())
}

fn split_delim_line(line: &str, delim: char) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            if in_q && chars.peek() == Some(&'"') {
                cur.push('"');
                chars.next();
            } else {
                in_q = !in_q;
            }
        } else if c == delim && !in_q {
            cells.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

fn json_esc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

fn run_ffmpeg(
    input: &Path,
    out_path: &Path,
    fmt: &str,
    preset: &ConvertPreset,
    engines: &DetectedEngines,
) -> Result<String, String> {
    let Some(ref ffmpeg) = engines.ffmpeg else {
        return Err("FFmpeg not found on this PC (install FFmpeg locally for video/audio conversion)".to_string());
    };
    let mut cmd = silent_command(ffmpeg);
    cmd.args(["-y", "-i"]).arg(input);
    if let Some(max_d) = preset.max_dim {
        if matches!(fmt, "mp4" | "mkv" | "mov" | "webm" | "avi" | "gif") {
            cmd.args(["-vf", &format!("scale='min({max_d},iw)':-2")]);
        }
    }
    if fmt == "mp3" {
        cmd.args(["-b:a", "192k"]);
    }
    cmd.arg(out_path);
    let out = cmd.output().map_err(|e| format!("FFmpeg launch failed: {e}"))?;
    if out.status.success() {
        Ok(format!("Converted via FFmpeg → .{}", fmt.to_ascii_uppercase()))
    } else {
        Err(String::from_utf8_lossy(&out.stderr)
            .lines()
            .last()
            .unwrap_or("FFmpeg conversion failed")
            .to_string())
    }
}

fn render_pdf_pages_as_jpegs(input: &Path, max_pages: usize, target_w: u32) -> Result<Vec<(u32, u32, Vec<u8>)>, String> {
    let (total, w0, h0, rgba0) = crate::win_shell::render_pdf_page(input, 0, target_w)?;
    let count = (total.max(1) as usize).min(max_pages);
    let mut pages = Vec::with_capacity(count);

    let encode_jpeg = |w: usize, h: usize, rgba: Vec<u8>| -> Result<(u32, u32, Vec<u8>), String> {
        let buf = image::RgbaImage::from_raw(w as u32, h as u32, rgba)
            .ok_or_else(|| "Failed to build image buffer from PDF page".to_string())?;
        let rgb = image::DynamicImage::ImageRgba8(buf).to_rgb8();
        let (iw, ih) = (rgb.width(), rgb.height());
        let mut out = Vec::new();
        let mut cursor = Cursor::new(&mut out);
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cursor, 80);
        enc.encode_image(&rgb).map_err(|e| e.to_string())?;
        Ok((iw, ih, out))
    };

    pages.push(encode_jpeg(w0, h0, rgba0)?);
    for idx in 1..count {
        if let Ok((_t, w, h, rgba)) = crate::win_shell::render_pdf_page(input, idx, target_w) {
            if let Ok(p) = encode_jpeg(w, h, rgba) {
                pages.push(p);
            }
        }
    }
    Ok(pages)
}

/// Build a valid, zero-dependency `.docx` embedding each page JPEG at full content width.
pub fn write_docx_from_jpegs(out_path: &Path, pages: &[(u32, u32, Vec<u8>)]) -> Result<(), String> {
    let mut rels = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    let mut body = String::new();
    // 6.5 inches usable width inside 1-inch margins on US Letter (1 inch = 914400 EMU)
    let max_cx: u64 = 5_943_600;
    let max_cy: u64 = 8_229_600;

    for (i, (w, h, _)) in pages.iter().enumerate() {
        let idx = i + 1;
        let rid = format!("rId{idx}");
        rels.push_str(&format!(
            "<Relationship Id=\"{rid}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/page{idx}.jpg\"/>"
        ));
        let fw = (*w).max(1) as f64;
        let fh = (*h).max(1) as f64;
        let scale = (max_cx as f64 / fw).min(max_cy as f64 / fh);
        let cx = (fw * scale).round() as u64;
        let cy = (fh * scale).round() as u64;
        let page_break = if i > 0 { "<w:r><w:br w:type=\"page\"/></w:r>" } else { "" };
        body.push_str(&format!(
            "<w:p>{page_break}<w:r><w:drawing>\
             <wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\">\
             <wp:extent cx=\"{cx}\" cy=\"{cy}\"/>\
             <wp:docPr id=\"{idx}\" name=\"Page {idx}\"/>\
             <a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">\
             <a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\
             <pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\
             <pic:nvPicPr><pic:cNvPr id=\"{idx}\" name=\"page{idx}.jpg\"/><pic:cNvPicPr/></pic:nvPicPr>\
             <pic:blipFill><a:blip r:embed=\"{rid}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>\
             <pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm>\
             <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr>\
             </pic:pic></a:graphicData></a:graphic>\
             </wp:inline></w:drawing></w:r></w:p>"
        ));
    }
    rels.push_str("</Relationships>");

    let content_types = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
        <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
        <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
        <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
        <Default Extension=\"jpg\" ContentType=\"image/jpeg\"/>\
        <Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
        </Types>";
    let root_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
        <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
        <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\
        </Relationships>";
    let document_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
         xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\">\
         <w:body>{body}<w:sectPr><w:pgSz w:w=\"12240\" w:h=\"15840\"/>\
         <w:pgMar w:top=\"720\" w:right=\"720\" w:bottom=\"720\" w:left=\"720\"/></w:sectPr></w:body></w:document>"
    );

    let mut owned_names: Vec<String> = Vec::with_capacity(pages.len());
    for i in 0..pages.len() {
        owned_names.push(format!("word/media/page{}.jpg", i + 1));
    }
    let mut entries: Vec<(&str, &[u8])> = Vec::with_capacity(4 + pages.len());
    entries.push(("[Content_Types].xml", content_types.as_bytes()));
    entries.push(("_rels/.rels", root_rels.as_bytes()));
    entries.push(("word/document.xml", document_xml.as_bytes()));
    entries.push(("word/_rels/document.xml.rels", rels.as_bytes()));
    for (i, (_, _, bytes)) in pages.iter().enumerate() {
        entries.push((owned_names[i].as_str(), bytes.as_slice()));
    }
    crate::zip_writer::write_zip_entries(out_path, &entries).map_err(|e| e.to_string())
}

/// Build a valid, zero-dependency `.pptx` placing each page JPEG cleanly on a 16:9 widescreen slide.
pub fn write_pptx_from_jpegs(out_path: &Path, pages: &[(u32, u32, Vec<u8>)]) -> Result<(), String> {
    // 16:9 slide size in EMU: 13.333 in × 7.5 in
    let slide_cx: u64 = 12_192_000;
    let slide_cy: u64 = 6_858_000;

    let mut ct_overrides = String::new();
    let mut pres_rels = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    let mut sld_id_lst = String::new();
    let mut slide_xmls: Vec<(String, String, String, String)> = Vec::with_capacity(pages.len());

    for (i, (w, h, _)) in pages.iter().enumerate() {
        let idx = i + 1;
        let rid = format!("rId{idx}");
        let sld_id = 256 + i;
        ct_overrides.push_str(&format!(
            "<Override PartName=\"/ppt/slides/slide{idx}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
        ));
        pres_rels.push_str(&format!(
            "<Relationship Id=\"{rid}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide{idx}.xml\"/>"
        ));
        sld_id_lst.push_str(&format!("<p:sldId id=\"{sld_id}\" r:id=\"{rid}\"/>"));

        let fw = (*w).max(1) as f64;
        let fh = (*h).max(1) as f64;
        let scale = (slide_cx as f64 / fw).min(slide_cy as f64 / fh);
        let cx = (fw * scale).round() as u64;
        let cy = (fh * scale).round() as u64;
        let ox = (slide_cx.saturating_sub(cx)) / 2;
        let oy = (slide_cy.saturating_sub(cy)) / 2;

        let s_xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <p:sld xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
             xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
             xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">\
             <p:cSld><p:spTree>\
             <p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\
             <p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/>\
             <a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>\
             <p:pic><p:nvPicPr><p:cNvPr id=\"2\" name=\"Slide {idx}\"/>\
             <p:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></p:cNvPicPr><p:nvPr/></p:nvPicPr>\
             <p:blipFill><a:blip r:embed=\"rId1\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>\
             <p:spPr><a:xfrm><a:off x=\"{ox}\" y=\"{oy}\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm>\
             <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic>\
             </p:spTree></p:cSld></p:sld>"
        );
        let s_rels = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
             <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"../media/page{idx}.jpg\"/>\
             </Relationships>"
        );
        slide_xmls.push((
            format!("ppt/slides/slide{idx}.xml"),
            s_xml,
            format!("ppt/slides/_rels/slide{idx}.xml.rels"),
            s_rels,
        ));
    }
    pres_rels.push_str("</Relationships>");

    let content_types = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         <Default Extension=\"jpg\" ContentType=\"image/jpeg\"/>\
         <Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>\
         {ct_overrides}</Types>"
    );
    let root_rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
        <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
        <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"ppt/presentation.xml\"/>\
        </Relationships>";
    let pres_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <p:presentation xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
         xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\">\
         <p:sldIdLst>{sld_id_lst}</p:sldIdLst>\
         <p:sldSz cx=\"{slide_cx}\" cy=\"{slide_cy}\"/>\
         <p:notesSz cx=\"{slide_cy}\" cy=\"{slide_cx}\"/></p:presentation>"
    );

    let media_names: Vec<String> = (0..pages.len())
        .map(|i| format!("ppt/media/page{}.jpg", i + 1))
        .collect();
    let mut entries: Vec<(&str, &[u8])> = Vec::with_capacity(4 + pages.len() * 3);
    entries.push(("[Content_Types].xml", content_types.as_bytes()));
    entries.push(("_rels/.rels", root_rels.as_bytes()));
    entries.push(("ppt/presentation.xml", pres_xml.as_bytes()));
    entries.push(("ppt/_rels/presentation.xml.rels", pres_rels.as_bytes()));
    for (name, xml, rname, rxml) in &slide_xmls {
        entries.push((name.as_str(), xml.as_bytes()));
        entries.push((rname.as_str(), rxml.as_bytes()));
    }
    for (i, (_, _, bytes)) in pages.iter().enumerate() {
        entries.push((media_names[i].as_str(), bytes.as_slice()));
    }
    crate::zip_writer::write_zip_entries(out_path, &entries).map_err(|e| e.to_string())
}

fn convert_pdf_to_docx(
    input: &Path,
    out_path: &Path,
    engines: &DetectedEngines,
) -> Result<String, String> {
    if engines.libreoffice.is_some() || engines.pandoc.is_some() {
        if let Ok(msg) = run_office_or_pandoc(input, out_path, "docx", engines) {
            return Ok(msg);
        }
    }
    if let Ok(msg) = try_office_com_convert(input, out_path, "docx") {
        return Ok(msg);
    }
    // Always works offline on Windows 11 with zero external installs!
    let pages = render_pdf_pages_as_jpegs(input, 50, 1120)?;
    let n = pages.len();
    write_docx_from_jpegs(out_path, &pages)?;
    Ok(format!("Converted {n} PDF page(s) → .DOCX"))
}

fn convert_pdf_to_pptx(
    input: &Path,
    out_path: &Path,
    engines: &DetectedEngines,
) -> Result<String, String> {
    if engines.libreoffice.is_some() || engines.pandoc.is_some() {
        if let Ok(msg) = run_office_or_pandoc(input, out_path, "pptx", engines) {
            return Ok(msg);
        }
    }
    let pages = render_pdf_pages_as_jpegs(input, 60, 1120)?;
    let n = pages.len();
    write_pptx_from_jpegs(out_path, &pages)?;
    Ok(format!("Converted {n} PDF page(s) → .PPTX"))
}

fn convert_pdf_to_txt(
    input: &Path,
    out_path: &Path,
    engines: &DetectedEngines,
) -> Result<String, String> {
    if engines.libreoffice.is_some() || engines.pandoc.is_some() {
        if let Ok(msg) = run_office_or_pandoc(input, out_path, "txt", engines) {
            return Ok(msg);
        }
    }
    // Lightweight built-in PDF literal text extraction (best-effort without external tools).
    let bytes = fs::read(input).map_err(|e| e.to_string())?;
    let text = extract_pdf_literal_text(&bytes);
    if text.trim().is_empty() {
        return Err("PDF uses compressed/image pages — convert to .DOCX, .PPTX, or .PNG instead (or install LibreOffice for OCR/text extraction).".to_string());
    }
    fs::write(out_path, text).map_err(|e| e.to_string())?;
    Ok("Extracted text → .TXT".to_string())
}

fn convert_pdf_to_html(
    input: &Path,
    out_path: &Path,
    engines: &DetectedEngines,
) -> Result<String, String> {
    if engines.libreoffice.is_some() || engines.pandoc.is_some() {
        if let Ok(msg) = run_office_or_pandoc(input, out_path, "html", engines) {
            return Ok(msg);
        }
    }
    let pages = render_pdf_pages_as_jpegs(input, 20, 1100)?;
    let mut html = String::from("<!doctype html><html><head><meta charset=\"utf-8\"><style>body{background:#181c24;margin:0;padding:24px;text-align:center}img{max-width:96%;margin:0 auto 18px;display:block;box-shadow:0 6px 24px rgba(0,0,0,.45);border-radius:6px}</style></head><body>\n");
    for (_, _, jpg) in &pages {
        let b64 = base64_encode(jpg);
        html.push_str(&format!("<img src=\"data:image/jpeg;base64,{b64}\"/>\n"));
    }
    html.push_str("</body></html>\n");
    fs::write(out_path, html).map_err(|e| e.to_string())?;
    Ok(format!("Converted {} PDF page(s) → .HTML", pages.len()))
}

fn extract_pdf_literal_text(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'(' {
            i += 1;
            let mut buf = Vec::new();
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                let b = bytes[i];
                if b == b'\\' && i + 1 < bytes.len() {
                    i += 1;
                    match bytes[i] {
                        b'n' => buf.push(b'\n'),
                        b'r' => buf.push(b'\r'),
                        b't' => buf.push(b'\t'),
                        other => buf.push(other),
                    }
                } else if b == b'(' {
                    depth += 1;
                    buf.push(b);
                } else if b == b')' {
                    depth -= 1;
                    if depth > 0 {
                        buf.push(b);
                    }
                } else {
                    buf.push(b);
                }
                i += 1;
            }
            if let Ok(s) = std::str::from_utf8(&buf) {
                let cleaned: String = s
                    .chars()
                    .filter(|c| c.is_ascii_graphic() || c.is_whitespace())
                    .collect();
                if cleaned.len() >= 3 {
                    out.push_str(&cleaned);
                    out.push('\n');
                }
            }
        } else {
            i += 1;
        }
    }
    out
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 63) as usize] as char } else { '=' });
    }
    out
}

#[cfg(windows)]
fn try_office_com_convert(input: &Path, out_path: &Path, fmt: &str) -> Result<String, String> {
    let in_ext = ext_of(input);
    let in_s = input.to_string_lossy().replace('\'', "''");
    let out_s = out_path.to_string_lossy().replace('\'', "''");
    let script = match (in_ext.as_str(), fmt) {
        ("pdf" | "doc" | "docx" | "rtf" | "odt", "docx") => format!(
            "$ErrorActionPreference='Stop'; $w=New-Object -ComObject Word.Application; $w.Visible=$false; $w.DisplayAlerts=0; \
             try {{ $d=$w.Documents.Open('{in_s}',$false,$true); $d.SaveAs2('{out_s}',16); $d.Close($false) }} \
             finally {{ $w.Quit() }}"
        ),
        ("doc" | "docx" | "rtf" | "odt" | "txt" | "md" | "html", "pdf") => format!(
            "$ErrorActionPreference='Stop'; $w=New-Object -ComObject Word.Application; $w.Visible=$false; $w.DisplayAlerts=0; \
             try {{ $d=$w.Documents.Open('{in_s}',$false,$true); $d.ExportAsFixedFormat('{out_s}',17); $d.Close($false) }} \
             finally {{ $w.Quit() }}"
        ),
        ("ppt" | "pptx" | "odp", "pdf") => format!(
            "$ErrorActionPreference='Stop'; $p=New-Object -ComObject PowerPoint.Application; \
             try {{ $pr=$p.Presentations.Open('{in_s}',$true,$false,$false); $pr.SaveAs('{out_s}',32); $pr.Close() }} \
             finally {{ $p.Quit() }}"
        ),
        ("xls" | "xlsx" | "xlsm" | "ods", "pdf") => format!(
            "$ErrorActionPreference='Stop'; $e=New-Object -ComObject Excel.Application; $e.Visible=$false; $e.DisplayAlerts=$false; \
             try {{ $wb=$e.Workbooks.Open('{in_s}',$false,$true); $wb.ExportAsFixedFormat(0,'{out_s}'); $wb.Close($false) }} \
             finally {{ $e.Quit() }}"
        ),
        _ => return Err("No matching Office COM conversion".to_string()),
    };
    let status = silent_command(Path::new("powershell"))
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        .status()
        .map_err(|e| format!("Office COM launch failed: {e}"))?;
    if status.success() && out_path.exists() {
        Ok(format!("Converted via Microsoft Office → .{}", fmt.to_ascii_uppercase()))
    } else {
        Err("Microsoft Office COM conversion unavailable".to_string())
    }
}

#[cfg(not(windows))]
fn try_office_com_convert(_input: &Path, _out_path: &Path, _fmt: &str) -> Result<String, String> {
    Err("Office COM is Windows-only".to_string())
}

fn run_office_or_pandoc(
    input: &Path,
    out_path: &Path,
    fmt: &str,
    engines: &DetectedEngines,
) -> Result<String, String> {
    if let Some(ref soffice) = engines.libreoffice {
        let out_dir = out_path.parent().unwrap_or_else(|| Path::new("."));
        let status = silent_command(soffice)
            .args(["--headless", "--convert-to", fmt, "--outdir"])
            .arg(out_dir)
            .arg(input)
            .status()
            .map_err(|e| format!("LibreOffice failed: {e}"))?;
        if status.success() {
            return Ok(format!("Converted via LibreOffice → .{}", fmt.to_ascii_uppercase()));
        }
    }
    if let Some(ref pandoc) = engines.pandoc {
        let status = silent_command(pandoc)
            .arg(input)
            .arg("-o")
            .arg(out_path)
            .status()
            .map_err(|e| format!("Pandoc failed: {e}"))?;
        if status.success() {
            return Ok(format!("Converted via Pandoc → .{}", fmt.to_ascii_uppercase()));
        }
    }
    if let Ok(msg) = try_office_com_convert(input, out_path, fmt) {
        return Ok(msg);
    }
    Err("LibreOffice or Pandoc not found locally for document conversion.".to_string())
}

fn run_calibre(input: &Path, out_path: &Path, engines: &DetectedEngines) -> Result<String, String> {
    let Some(ref calibre) = engines.calibre else {
        return Err("Calibre (ebook-convert) not found locally for e-book conversion.".to_string());
    };
    let status = silent_command(calibre)
        .arg(input)
        .arg(out_path)
        .status()
        .map_err(|e| format!("Calibre failed: {e}"))?;
    if status.success() {
        Ok("Converted via Calibre".to_string())
    } else {
        Err("Calibre conversion failed".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srt_to_vtt_and_back() {
        let dir = std::env::temp_dir().join("liteconvert_test_sub");
        let _ = fs::create_dir_all(&dir);
        let srt = dir.join("sample.srt");
        let vtt = dir.join("sample.vtt");
        let back = dir.join("sample_back.srt");
        fs::write(&srt, "1\n00:00:01,000 --> 00:00:03,500\nHello world\n\n").unwrap();
        convert_srt_to_vtt(&srt, &vtt).unwrap();
        let vtt_txt = fs::read_to_string(&vtt).unwrap();
        assert!(vtt_txt.starts_with("WEBVTT"));
        assert!(vtt_txt.contains("00:00:01.000 --> 00:00:03.500"));
        convert_vtt_to_srt(&vtt, &back).unwrap();
        let back_txt = fs::read_to_string(&back).unwrap();
        assert!(back_txt.contains("00:00:01,000 --> 00:00:03,500"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn csv_to_tsv_and_json() {
        let dir = std::env::temp_dir().join("liteconvert_test_csv");
        let _ = fs::create_dir_all(&dir);
        let csv = dir.join("a.csv");
        let tsv = dir.join("a.tsv");
        let json = dir.join("a.json");
        fs::write(&csv, "name,age\nAlice,30\n\"Bob, Jr\",25\n").unwrap();
        convert_delim(&csv, &tsv, ',', '\t').unwrap();
        assert!(fs::read_to_string(&tsv).unwrap().contains("Alice\t30"));
        convert_delim_to_json(&csv, &json, ',').unwrap();
        let j = fs::read_to_string(&json).unwrap();
        assert!(j.contains("\"name\": \"Alice\""));
        assert!(j.contains("\"Bob, Jr\""));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn image_to_png_jpg_and_pdf() {
        let dir = std::env::temp_dir().join("liteconvert_test_img");
        let _ = fs::create_dir_all(&dir);
        let src = dir.join("dot.png");
        let jpg = dir.join("dot.jpg");
        let pdf = dir.join("dot.pdf");
        let img = image::RgbImage::from_pixel(16, 16, image::Rgb([30, 140, 240]));
        img.save(&src).unwrap();
        let preset = ConvertPreset::default();
        convert_image(&src, &jpg, "jpg", &preset).unwrap();
        assert!(jpg.is_file() && fs::metadata(&jpg).unwrap().len() > 0);
        merge_images_to_pdf(&[src.clone()], &pdf, &preset).unwrap();
        let pdf_bytes = fs::read(&pdf).unwrap();
        assert!(pdf_bytes.starts_with(b"%PDF-1.4"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn zip_writer_creates_valid_header() {
        let dir = std::env::temp_dir().join("liteconvert_test_zip");
        let _ = fs::create_dir_all(&dir);
        let f = dir.join("hello.txt");
        let z = dir.join("out.zip");
        fs::write(&f, "hello").unwrap();
        write_zip(&z, &[f]).unwrap();
        let bytes = fs::read(&z).unwrap();
        assert!(bytes.starts_with(b"PK\x03\x04"));
        let _ = fs::remove_dir_all(&dir);
    }
}
