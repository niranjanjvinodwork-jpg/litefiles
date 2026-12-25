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
        FileCategory::Pdf => vec!["png", "jpg", "txt", "docx", "zip"],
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

    inputs
        .iter()
        .map(|p| convert_one(p, &fmt, preset, engines))
        .collect()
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
        // 7. Optional local LibreOffice / Pandoc (Office / PDF / HWP / Text→PDF/DOCX)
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
