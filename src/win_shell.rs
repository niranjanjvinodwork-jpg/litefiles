//! Zero-dependency Windows Shell helpers:
//! 1. Read exact Windows 11 File Explorer Quick Access / pinned folders.
//! 2. Render real native visual thumbnails for PDFs, DOCX, PPTX, XLSX, videos, images, etc.
//!    via `SHCreateItemFromParsingName` + `IShellItemImageFactory::GetImage`.

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    // IID_IShellItemImageFactory = {bcc18b79-ba16-442f-80c4-8a59c30c463b}
    const IID_ISHELL_ITEM_IMAGE_FACTORY: Guid = Guid {
        data1: 0xbcc1_8b79,
        data2: 0xba16,
        data3: 0x442f,
        data4: [0x80, 0xc4, 0x8a, 0x59, 0xc3, 0x0c, 0x46, 0x3b],
    };

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Size {
        cx: i32,
        cy: i32,
    }

    #[repr(C)]
    struct BitmapInfoHeader {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }

    #[repr(C)]
    struct BitmapInfo {
        bmi_header: BitmapInfoHeader,
        bmi_colors: [u32; 1],
    }

    #[repr(C)]
    struct IShellItemImageFactoryVtbl {
        query_interface: usize,
        add_ref: usize,
        release: unsafe extern "system" fn(this: *mut c_void) -> u32,
        get_image: unsafe extern "system" fn(
            this: *mut c_void,
            size: Size,
            flags: i32,
            phbm: *mut *mut c_void,
        ) -> i32,
    }

    #[repr(C)]
    struct IShellItemImageFactory {
        lp_vtbl: *const IShellItemImageFactoryVtbl,
    }

    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const SIIGBF_THUMBNAILONLY: i32 = 0x08;
    const BI_RGB: u32 = 0;
    const DIB_RGB_COLORS: u32 = 0;

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
    }

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHCreateItemFromParsingName(
            psz_path: *const u16,
            pbc: *mut c_void,
            riid: *const Guid,
            ppv: *mut *mut c_void,
        ) -> i32;
        fn SHGetFileInfoW(
            psz_path: *const u16,
            dw_file_attributes: u32,
            psfi: *mut ShFileInfoW,
            cb_file_info: u32,
            u_flags: u32,
        ) -> usize;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetIconInfo(hicon: *mut c_void, piconinfo: *mut IconInfo) -> i32;
        fn DestroyIcon(hicon: *mut c_void) -> i32;
    }

    #[repr(C)]
    struct ShFileInfoW {
        hicon: *mut c_void,
        i_icon: i32,
        dw_attributes: u32,
        sz_display_name: [u16; 260],
        sz_type_name: [u16; 80],
    }

    #[repr(C)]
    struct IconInfo {
        f_icon: i32,
        x_hotspot: u32,
        y_hotspot: u32,
        hbm_mask: *mut c_void,
        hbm_color: *mut c_void,
    }

    const SHGFI_ICON: u32 = 0x0000_0100;
    const SHGFI_SMALLICON: u32 = 0x0000_0001;
    const SHGFI_USEFILEATTRIBUTES: u32 = 0x0000_0010;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
    const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn GetDC(hwnd: *mut c_void) -> *mut c_void;
        fn ReleaseDC(hwnd: *mut c_void, hdc: *mut c_void) -> i32;
        fn DeleteObject(ho: *mut c_void) -> i32;
        fn GetDIBits(
            hdc: *mut c_void,
            hbm: *mut c_void,
            start: u32,
            c_lines: u32,
            lpv_bits: *mut c_void,
            lpbmi: *mut BitmapInfo,
            usage: u32,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetVolumeInformationW(
            lp_root_path_name: *const u16,
            lp_volume_name_buffer: *mut u16,
            n_volume_name_size: u32,
            lp_volume_serial_number: *mut u32,
            lp_maximum_component_length: *mut u32,
            lp_file_system_flags: *mut u32,
            lp_file_system_name_buffer: *mut u16,
            n_file_system_name_size: u32,
        ) -> i32;
    }

    /// Encode a Rust path as a NUL-terminated UTF-16 slice for Win32 APIs.
    fn to_wide(s: &str) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    /// Fetch the exact volume label for a Windows drive root (e.g. "OS" for `C:\`).
    pub fn get_drive_label(root: &str) -> Option<String> {
        let wide_root = to_wide(root);
        let mut name_buf = [0u16; 260];
        let ok = unsafe {
            GetVolumeInformationW(
                wide_root.as_ptr(),
                name_buf.as_mut_ptr(),
                name_buf.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
            )
        };
        if ok == 0 {
            return None;
        }
        let len = name_buf.iter().position(|&c| c == 0).unwrap_or(0);
        let label = String::from_utf16_lossy(&name_buf[..len]).trim().to_string();
        if label.is_empty() { None } else { Some(label) }
    }

    /// Ensure COM STA is initialized once per thread (avoids costly init/teardown per preview).
    fn ensure_com_init() {
        thread_local! {
            static COM_INIT: bool = unsafe {
                CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED) >= 0
            };
        }
        COM_INIT.with(|_| {});
    }

    /// Extract a real native Windows Shell thumbnail/preview (PDF cover, DOCX/PPTX/XLSX,
    /// video frame, image, etc.) as RGBA bytes.
    pub fn get_shell_thumbnail(path: &Path, max_dim: i32) -> Option<(usize, usize, Vec<u8>)> {
        let path_str = path.to_str()?;
        let wide_path = to_wide(path_str);
        ensure_com_init();

        unsafe {
            let mut raw_factory: *mut c_void = std::ptr::null_mut();
            let hr = SHCreateItemFromParsingName(
                wide_path.as_ptr(),
                std::ptr::null_mut(),
                &IID_ISHELL_ITEM_IMAGE_FACTORY,
                &mut raw_factory,
            );
            if hr < 0 || raw_factory.is_null() {
                return None;
            }

            let factory = raw_factory as *mut IShellItemImageFactory;
            let vtbl = (*factory).lp_vtbl;
            let mut hbitmap: *mut c_void = std::ptr::null_mut();
            let hr_img = ((*vtbl).get_image)(
                raw_factory,
                Size { cx: max_dim, cy: max_dim },
                SIIGBF_THUMBNAILONLY,
                &mut hbitmap,
            );

            let mut result: Option<(usize, usize, Vec<u8>)> = None;
            if hr_img >= 0 && !hbitmap.is_null() {
                let hdc = GetDC(std::ptr::null_mut());
                if !hdc.is_null() {
                    // First call queries actual bitmap dimensions
                    let mut bmi = BitmapInfo {
                        bmi_header: BitmapInfoHeader {
                            bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                            bi_width: 0,
                            bi_height: 0,
                            bi_planes: 0,
                            bi_bit_count: 0,
                            bi_compression: 0,
                            bi_size_image: 0,
                            bi_x_pels_per_meter: 0,
                            bi_y_pels_per_meter: 0,
                            bi_clr_used: 0,
                            bi_clr_important: 0,
                        },
                        bmi_colors: [0],
                    };
                    if GetDIBits(hdc, hbitmap, 0, 0, std::ptr::null_mut(), &mut bmi, DIB_RGB_COLORS) != 0 {
                        let w = bmi.bmi_header.bi_width.unsigned_abs() as usize;
                        let h = bmi.bmi_header.bi_height.unsigned_abs() as usize;
                        if w > 0 && h > 0 && w <= 2048 && h <= 2048 {
                            bmi.bmi_header.bi_height = -(h as i32); // top-down DIB
                            bmi.bmi_header.bi_planes = 1;
                            bmi.bmi_header.bi_bit_count = 32;
                            bmi.bmi_header.bi_compression = BI_RGB;
                            let mut bgra = vec![0u8; w * h * 4];
                            let got = GetDIBits(
                                hdc,
                                hbitmap,
                                0,
                                h as u32,
                                bgra.as_mut_ptr() as *mut c_void,
                                &mut bmi,
                                DIB_RGB_COLORS,
                            );
                            if got != 0 {
                                // Convert BGRA -> RGBA and ensure opaque alpha if Windows returns 0 alpha
                                let all_zero_alpha = bgra.chunks_exact(4).all(|p| p[3] == 0);
                                for px in bgra.chunks_exact_mut(4) {
                                    px.swap(0, 2);
                                    if all_zero_alpha {
                                        px[3] = 255;
                                    }
                                }
                                result = Some((w, h, bgra));
                            }
                        }
                    }
                    ReleaseDC(std::ptr::null_mut(), hdc);
                }
                DeleteObject(hbitmap);
            }

            ((*vtbl).release)(raw_factory);
            result
        }
    }

    /// Query Windows 11 File Explorer Quick Access pinned/frequent folders
    /// using Shell.Application namespace `shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}`.
    /// Runs once on startup with CREATE_NO_WINDOW so no console flashes.
    pub fn read_explorer_quick_access() -> Vec<(String, PathBuf)> {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let script = "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
            $s = New-Object -ComObject Shell.Application; \
            $ns = $s.Namespace('shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}'); \
            if ($ns) { foreach ($i in $ns.Items()) { \
                if ($i.IsFolder -and $i.Path -and (Test-Path -LiteralPath $i.Path)) { \
                    Write-Output ($i.Name + '|' + $i.Path) \
                } \
            } }; \
            foreach ($k in @('shell:Desktop','shell:Downloads','shell:Personal','shell:My Pictures','shell:My Videos','shell:My Music')) { \
                $f = $s.Namespace($k); \
                if ($f -and $f.Self.Path -and (Test-Path -LiteralPath $f.Self.Path)) { \
                    Write-Output ($f.Self.Name + '|' + $f.Self.Path) \
                } \
            }";

        let Ok(out) = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", script])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        else {
            return Vec::new();
        };
        if !out.status.success() {
            return Vec::new();
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut results = Vec::new();
        for line in text.lines() {
            if let Some((name, path)) = line.split_once('|') {
                let n = name.trim();
                let p = path.trim();
                if !n.is_empty() && !p.is_empty() {
                    let pb = PathBuf::from(p);
                    if pb.is_dir() && !results.iter().any(|(_, existing): &(String, PathBuf)| existing == &pb) {
                        results.push((n.to_string(), pb));
                    }
                }
            }
        }
        results
    }

    /// Simple FNV-1a 64-bit hash incorporating path, file size, and modified time
    /// so overwritten/re-converted PDFs never serve stale cached previews.
    fn hash_path(path: &Path) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let feed = |h: &mut u64, bytes: &[u8]| {
            for b in bytes {
                *h ^= u64::from(*b);
                *h = h.wrapping_mul(0x0100_0000_01b3);
            }
        };
        feed(&mut h, path.to_string_lossy().as_bytes());
        if let Ok(meta) = std::fs::metadata(path) {
            feed(&mut h, &meta.len().to_le_bytes());
            if let Ok(mtime) = meta.modified()
                && let Ok(dur) = mtime.duration_since(std::time::UNIX_EPOCH)
            {
                feed(&mut h, &dur.as_nanos().to_le_bytes());
            }
        }
        h
    }

    /// Instant disk-cache lookup for page 1 of a previously rendered PDF (zero PowerShell spawn).
    pub fn get_cached_pdf_page0(path: &Path) -> Option<(usize, usize, Vec<u8>)> {
        let cache_dir = std::env::temp_dir().join("litefiles_pdf_cache");
        let page_file = cache_dir.join(format!("{}_p0.png", hash_path(path)));
        if !page_file.is_file() {
            return None;
        }
        let img = image::open(&page_file).ok()?;
        let rgba = img.to_rgba8();
        Some((rgba.width() as usize, rgba.height() as usize, rgba.into_raw()))
    }

    struct PreviewDaemon {
        child: std::process::Child,
        stdin: std::process::ChildStdin,
        stdout: std::io::BufReader<std::process::ChildStdout>,
    }

    impl PreviewDaemon {
        fn start() -> Result<Self, String> {
            use std::os::windows::process::CommandExt;
            use std::process::Stdio;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

            let cache_dir = std::env::temp_dir().join("litefiles_pdf_cache");
            let _ = std::fs::create_dir_all(&cache_dir);
            let ps1_path = cache_dir.join("preview_daemon.ps1");

            let script = r#"
$ErrorActionPreference = 'Stop'
[Console]::InputEncoding = [System.Text.Encoding]::UTF8
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

Add-Type -AssemblyName System.Runtime.WindowsRuntime
Add-Type -AssemblyName System.IO.Compression.FileSystem
[Windows.Storage.StorageFile, Windows.Storage, ContentType=WindowsRuntime] | Out-Null
[Windows.Data.Pdf.PdfDocument, Windows.Data.Pdf, ContentType=WindowsRuntime] | Out-Null
[Windows.Data.Pdf.PdfPageRenderOptions, Windows.Data.Pdf, ContentType=WindowsRuntime] | Out-Null
[Windows.Storage.Streams.InMemoryRandomAccessStream, Windows.Storage.Streams, ContentType=WindowsRuntime] | Out-Null

$asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
})[0]
Function Await($WinRtTask, $ResultType) {
    $asTask = $asTaskGeneric.MakeGenericMethod($ResultType)
    $netTask = $asTask.Invoke($null, @($WinRtTask))
    if (-not $netTask.Wait(20000)) { throw 'PDF operation timed out (20s)' }
    $netTask.Result
}
$asTaskAction = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncAction'
})[0]
Function AwaitAction($WinRtTask) {
    $netTask = $asTaskAction.Invoke($null, @($WinRtTask))
    if (-not $netTask.Wait(20000)) { throw 'PDF render timed out (20s)' }
}

$lastPdfPath = ''
$lastPdfDoc = $null

while ($true) {
    $line = [Console]::In.ReadLine()
    if ($null -eq $line) { break }
    $parts = $line -split "`t"
    $cmd = $parts[0]
    try {
        if ($cmd -eq 'PDF' -and $parts.Length -ge 6) {
            $pdfPath = $parts[1]
            $cDir = $parts[2]
            $key = $parts[3]
            $startIdx = [int]$parts[4]
            $maxW = [uint32]$parts[5]
            $inExt = [System.IO.Path]::GetExtension($pdfPath).ToLowerInvariant()
            $actualPdf = $pdfPath
            if ($inExt -in @('.pptx', '.ppt', '.xlsx', '.xlsm', '.xls', '.docx', '.doc')) {
                $convPdf = [System.IO.Path]::Combine($cDir, "${key}_office.pdf")
                if (-not (Test-Path -LiteralPath $convPdf)) {
                    $converted = $false
                    if ($inExt -in @('.pptx', '.ppt')) {
                        $app = $null; $pres = $null
                        try {
                            $app = New-Object -ComObject PowerPoint.Application
                            $pres = $app.Presentations.Open($pdfPath, -1, 0, 0)
                            $pres.SaveAs($convPdf, 32)
                            $converted = (Test-Path -LiteralPath $convPdf)
                        } catch { } finally {
                            if ($null -ne $pres) { try { $pres.Close() } catch { }; try { [System.Runtime.InteropServices.Marshal]::ReleaseComObject($pres) | Out-Null } catch { } }
                            if ($null -ne $app) { try { $app.Quit() } catch { }; try { [System.Runtime.InteropServices.Marshal]::ReleaseComObject($app) | Out-Null } catch { } }
                        }
                    } elseif ($inExt -in @('.xlsx', '.xlsm', '.xls')) {
                        $app = $null; $wb = $null
                        try {
                            $app = New-Object -ComObject Excel.Application
                            $app.Visible = $false
                            $app.DisplayAlerts = $false
                            $wb = $app.Workbooks.Open($pdfPath, 0, $true)
                            $wb.ExportAsFixedFormat(0, $convPdf)
                            $converted = (Test-Path -LiteralPath $convPdf)
                        } catch { } finally {
                            if ($null -ne $wb) { try { $wb.Close($false) } catch { }; try { [System.Runtime.InteropServices.Marshal]::ReleaseComObject($wb) | Out-Null } catch { } }
                            if ($null -ne $app) { try { $app.Quit() } catch { }; try { [System.Runtime.InteropServices.Marshal]::ReleaseComObject($app) | Out-Null } catch { } }
                        }
                    } elseif ($inExt -in @('.docx', '.doc')) {
                        $app = $null; $wdoc = $null
                        try {
                            $app = New-Object -ComObject Word.Application
                            $app.Visible = $false
                            $app.DisplayAlerts = 0
                            $wdoc = $app.Documents.Open($pdfPath, $false, $true)
                            $wdoc.SaveAs([ref]$convPdf, [ref]17)
                            $converted = (Test-Path -LiteralPath $convPdf)
                        } catch { } finally {
                            if ($null -ne $wdoc) { try { $wdoc.Close($false) } catch { }; try { [System.Runtime.InteropServices.Marshal]::ReleaseComObject($wdoc) | Out-Null } catch { } }
                            if ($null -ne $app) { try { $app.Quit() } catch { }; try { [System.Runtime.InteropServices.Marshal]::ReleaseComObject($app) | Out-Null } catch { } }
                        }
                    }
                    if (-not $converted) {
                        $sofficeCandidates = @(
                            'C:\Program Files\LibreOffice\program\soffice.exe',
                            'C:\Program Files (x86)\LibreOffice\program\soffice.exe'
                        )
                        $soffice = $sofficeCandidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
                        if ($soffice) {
                            $tmpOut = [System.IO.Path]::Combine($cDir, "${key}_lo")
                            if (-not (Test-Path -LiteralPath $tmpOut)) { New-Item -ItemType Directory -Path $tmpOut -Force | Out-Null }
                            $proc = Start-Process -FilePath $soffice -ArgumentList @('--headless', '--convert-to', 'pdf', '--outdir', $tmpOut, $pdfPath) -WindowStyle Hidden -PassThru -Wait
                            $genPdf = Get-ChildItem -LiteralPath $tmpOut -Filter '*.pdf' | Select-Object -First 1
                            if ($null -ne $genPdf) {
                                Move-Item -LiteralPath $genPdf.FullName -Destination $convPdf -Force
                                $converted = (Test-Path -LiteralPath $convPdf)
                            }
                            Remove-Item -LiteralPath $tmpOut -Recurse -Force -ErrorAction SilentlyContinue
                        }
                    }
                    if (-not $converted) {
                        throw 'Full slide/sheet preview requires Microsoft Office or LibreOffice installed.'
                    }
                }
                $actualPdf = $convPdf
            }
            if ($actualPdf -ne $lastPdfPath -or $null -eq $lastPdfDoc) {
                $file = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync($actualPdf)) ([Windows.Storage.StorageFile])
                $lastPdfDoc = Await ([Windows.Data.Pdf.PdfDocument]::LoadFromFileAsync($file)) ([Windows.Data.Pdf.PdfDocument])
                $lastPdfPath = $actualPdf
            }
            $count = [int]$lastPdfDoc.PageCount
            if ($count -le 0) { throw 'PDF has no pages' }
            if ($startIdx -ge $count) { $startIdx = $count - 1 }
            $full = [System.IO.Path]::Combine($cDir, "${key}_p${startIdx}.png")
            if (-not (Test-Path -LiteralPath $full)) {
                $page = $lastPdfDoc.GetPage([uint32]$startIdx)
                $opts = New-Object Windows.Data.Pdf.PdfPageRenderOptions
                if ($maxW -gt 0) { $opts.DestinationWidth = $maxW }
                $mem = New-Object Windows.Storage.Streams.InMemoryRandomAccessStream
                try {
                    AwaitAction ($page.RenderToStreamAsync($mem, $opts))
                    $mem.Seek(0)
                    $netStream = [System.IO.WindowsRuntimeStreamExtensions]::AsStreamForRead($mem)
                    $fs = [System.IO.File]::Create($full)
                    try { $netStream.CopyTo($fs) } finally { $fs.Dispose(); $netStream.Dispose() }
                } finally {
                    $mem.Dispose()
                    $page.Dispose()
                }
            }
            [Console]::Out.WriteLine("PAGES=$count")
        } elseif ($cmd -eq 'OFFICE' -and $parts.Length -ge 2) {
            $p = $parts[1]
            $ext = [System.IO.Path]::GetExtension($p).ToLowerInvariant()
            $zip = [System.IO.Compression.ZipFile]::OpenRead($p)
            try {
                function Read-EntryXml($name) {
                    $e = $zip.GetEntry($name)
                    if ($null -eq $e) { return $null }
                    $sr = New-Object System.IO.StreamReader($e.Open(), [System.Text.Encoding]::UTF8)
                    try { return [xml]$sr.ReadToEnd() } finally { $sr.Dispose() }
                }
                if ($ext -eq '.docx') {
                    $xml = Read-EntryXml 'word/document.xml'
                    if ($null -ne $xml) {
                        $ns = New-Object System.Xml.XmlNamespaceManager($xml.NameTable)
                        $ns.AddNamespace('w', 'http://schemas.openxmlformats.org/wordprocessingml/2006/main')
                        [Console]::Out.WriteLine('TYPE=WORD')
                        $c = 0
                        foreach ($para in $xml.SelectNodes('//w:body/w:p', $ns)) {
                            $txt = (($para.SelectNodes('.//w:t', $ns) | ForEach-Object { $_.'#text' }) -join '')
                            if ($txt.Trim().Length -gt 0) {
                                [Console]::Out.WriteLine($txt)
                                $c++
                                if ($c -ge 180) { break }
                            }
                        }
                    }
                }
                function Save-OfficeThumb($cacheDir, $key) {
                    $te = $zip.Entries | Where-Object { $_.FullName -match '^docProps/thumbnail\.(jpeg|jpg|png)$' } | Select-Object -First 1
                    if ($null -eq $te) { return '' }
                    $tExt = [System.IO.Path]::GetExtension($te.FullName).ToLowerInvariant()
                    $outPath = [System.IO.Path]::Combine($cacheDir, "${key}_officethumb${tExt}")
                    if (-not (Test-Path -LiteralPath $outPath)) {
                        $inS = $te.Open()
                        $outS = [System.IO.File]::Create($outPath)
                        try { $inS.CopyTo($outS) } finally { $outS.Dispose(); $inS.Dispose() }
                    }
                    return $outPath
                }
                function ColIndexFromRef($cellRef) {
                    $letters = $cellRef -replace '\d+', ''
                    if ($letters.Length -eq 0) { return -1 }
                    $idx = 0
                    foreach ($ch in $letters.ToUpperInvariant().ToCharArray()) {
                        $idx = $idx * 26 + ([int][char]$ch - [int][char]'A' + 1)
                    }
                    return ($idx - 1)
                }
                $cDir = [System.IO.Path]::Combine([System.IO.Path]::GetTempPath(), 'litefiles_pdf_cache')
                if (-not (Test-Path -LiteralPath $cDir)) { New-Item -ItemType Directory -Path $cDir -Force | Out-Null }
                $oKey = if ($parts.Length -ge 3) { $parts[2] } else { [Math]::Abs($p.GetHashCode()) }
                $thumbPath = Save-OfficeThumb $cDir $oKey

                if ($ext -eq '.xlsx' -or $ext -eq '.xlsm') {
                    $shared = @()
                    $ss = Read-EntryXml 'xl/sharedStrings.xml'
                    if ($null -ne $ss) {
                        $sns = New-Object System.Xml.XmlNamespaceManager($ss.NameTable)
                        $sns.AddNamespace('s', 'http://schemas.openxmlformats.org/spreadsheetml/2006/main')
                        foreach ($si in $ss.SelectNodes('//s:si', $sns)) {
                            $partsText = @($si.SelectNodes('.//s:t', $sns) | ForEach-Object { $_.InnerText })
                            $shared += ($partsText -join '')
                        }
                    }
                    $sheetNames = @()
                    $wb = Read-EntryXml 'xl/workbook.xml'
                    if ($null -ne $wb) {
                        $wns = New-Object System.Xml.XmlNamespaceManager($wb.NameTable)
                        $wns.AddNamespace('s', 'http://schemas.openxmlformats.org/spreadsheetml/2006/main')
                        foreach ($sh in $wb.SelectNodes('//s:sheets/s:sheet', $wns)) {
                            if ($sh.name) { $sheetNames += ($sh.name -replace "[\r\n\t]+", ' ') }
                        }
                    }
                    if ($sheetNames.Count -eq 0) { $sheetNames = @('Sheet1') }
                    $sheetEntries = @($zip.Entries | Where-Object { $_.FullName -match '^xl/worksheets/sheet\d+\.xml$' } | Sort-Object { [int]($_.Name -replace '\D', '') })
                    if ($sheetEntries.Count -gt 0) {
                        $sheetEntry = $sheetEntries[0]
                        $sr = New-Object System.IO.StreamReader($sheetEntry.Open(), [System.Text.Encoding]::UTF8)
                        try { $sxml = [xml]$sr.ReadToEnd() } finally { $sr.Dispose() }
                        $ns = New-Object System.Xml.XmlNamespaceManager($sxml.NameTable)
                        $ns.AddNamespace('s', 'http://schemas.openxmlformats.org/spreadsheetml/2006/main')
                        [Console]::Out.WriteLine('TYPE=EXCEL')
                        if ($thumbPath) { [Console]::Out.WriteLine("THUMB=$thumbPath") }
                        [Console]::Out.WriteLine("SHEETS=$($sheetNames -join "`t")")
                        $parsedRows = @()
                        $maxCol = 0
                        foreach ($row in $sxml.SelectNodes('//s:sheetData/s:row', $ns)) {
                            $rowMap = @{}
                            $fallbackCol = 0
                            $rowHasData = $false
                            foreach ($c in $row.SelectNodes('s:c', $ns)) {
                                $colIdx = ColIndexFromRef ($c.GetAttribute('r'))
                                if ($colIdx -lt 0) { $colIdx = $fallbackCol }
                                $fallbackCol = $colIdx + 1
                                if ($colIdx -ge 16) { continue }
                                $t = $c.GetAttribute('t')
                                $val = ''
                                if ($t -eq 's') {
                                    $v = $c.SelectSingleNode('s:v', $ns)
                                    if ($null -ne $v) {
                                        $si = 0
                                        if ([int]::TryParse($v.InnerText, [ref]$si) -and $si -ge 0 -and $si -lt $shared.Count) {
                                            $val = $shared[$si]
                                        }
                                    }
                                } elseif ($t -eq 'b') {
                                    $v = $c.SelectSingleNode('s:v', $ns)
                                    if ($null -ne $v) { $val = if ($v.InnerText -eq '1') { 'TRUE' } else { 'FALSE' } }
                                } elseif ($t -eq 'inlineStr') {
                                    $val = (@($c.SelectNodes('.//s:t', $ns) | ForEach-Object { $_.InnerText }) -join '')
                                } else {
                                    $v = $c.SelectSingleNode('s:v', $ns)
                                    if ($null -ne $v) { $val = $v.InnerText }
                                }
                                $val = ($val -replace "[\r\n\t]+", ' ').Trim()
                                if ($val.Length -gt 0) {
                                    $rowMap[$colIdx] = $val
                                    $rowHasData = $true
                                    if ($colIdx -gt $maxCol) { $maxCol = $colIdx }
                                }
                            }
                            if ($rowHasData) {
                                $parsedRows += ,$rowMap
                                if ($parsedRows.Count -ge 80) { break }
                            }
                        }
                        $colCount = [Math]::Min(16, $maxCol + 1)
                        foreach ($rm in $parsedRows) {
                            $cells = @()
                            for ($ci = 0; $ci -lt $colCount; $ci++) {
                                if ($rm.ContainsKey($ci)) { $cells += $rm[$ci] } else { $cells += '' }
                            }
                            [Console]::Out.WriteLine(($cells -join "`t"))
                        }
                    }
                } elseif ($ext -eq '.pptx') {
                    $slides = @($zip.Entries | Where-Object { $_.FullName -match '^ppt/slides/slide\d+\.xml$' } | Sort-Object { [int]($_.Name -replace '\D', '') })
                    [Console]::Out.WriteLine('TYPE=PPT')
                    if ($thumbPath) { [Console]::Out.WriteLine("THUMB=$thumbPath") }
                    [Console]::Out.WriteLine("SLIDES=$($slides.Count)")
                    $shown = 0
                    foreach ($sl in $slides) {
                        $shown++
                        if ($shown -gt 30) { break }
                        $sr = New-Object System.IO.StreamReader($sl.Open(), [System.Text.Encoding]::UTF8)
                        try { $xml = [xml]$sr.ReadToEnd() } finally { $sr.Dispose() }
                        $ns = New-Object System.Xml.XmlNamespaceManager($xml.NameTable)
                        $ns.AddNamespace('a', 'http://schemas.openxmlformats.org/drawingml/2006/main')
                        [Console]::Out.WriteLine("--- Slide $shown / $($slides.Count) ---")
                        $hasText = $false
                        foreach ($p in $xml.SelectNodes('//a:p', $ns)) {
                            $txt = (@($p.SelectNodes('.//a:t', $ns) | ForEach-Object { $_.InnerText }) -join '').Trim()
                            if ($txt.Length -gt 0) {
                                [Console]::Out.WriteLine($txt)
                                $hasText = $true
                            }
                        }
                        if (-not $hasText) {
                            [Console]::Out.WriteLine('(Visual slide — no text)')
                        }
                    }
                }
            } finally {
                $zip.Dispose()
            }
        }
    } catch {
        $msg = $_.Exception.Message
        if ($_.Exception.InnerException -and $_.Exception.InnerException.Message) {
            $msg = $_.Exception.InnerException.Message
        }
        $msg = ($msg -replace "[\r\n]+", ' ').Trim()
        [Console]::Out.WriteLine("ERR=$msg")
    }
    [Console]::Out.WriteLine('<<END>>')
    [Console]::Out.Flush()
}
"#;
            std::fs::write(&ps1_path, script)
                .map_err(|e| format!("Failed to write preview daemon: {e}"))?;

            let mut child = Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-WindowStyle",
                    "Hidden",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                ])
                .arg(&ps1_path)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
                .spawn()
                .map_err(|e| format!("Failed to start preview daemon: {e}"))?;

            let stdin = child
                .stdin
                .take()
                .ok_or_else(|| "Failed to open daemon stdin".to_string())?;
            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| "Failed to open daemon stdout".to_string())?;
            Ok(Self {
                child,
                stdin,
                stdout: std::io::BufReader::new(stdout),
            })
        }

        fn request(&mut self, cmd: &str) -> Result<Vec<String>, String> {
            use std::io::{BufRead, Write};
            writeln!(self.stdin, "{cmd}").map_err(|e| format!("Daemon write failed: {e}"))?;
            self.stdin.flush().map_err(|e| format!("Daemon flush failed: {e}"))?;
            let mut out = Vec::new();
            let mut line = String::new();
            loop {
                line.clear();
                let n = self
                    .stdout
                    .read_line(&mut line)
                    .map_err(|e| format!("Daemon read failed: {e}"))?;
                if n == 0 {
                    return Err("Preview daemon exited".to_string());
                }
                let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
                if trimmed == "<<END>>" {
                    break;
                }
                out.push(trimmed.to_string());
            }
            Ok(out)
        }
    }

    fn daemon_call(cmd: &str) -> Result<Vec<String>, String> {
        static DAEMON: std::sync::OnceLock<std::sync::Mutex<Option<PreviewDaemon>>> =
            std::sync::OnceLock::new();
        let mtx = DAEMON.get_or_init(|| std::sync::Mutex::new(None));
        let mut guard = mtx
            .lock()
            .map_err(|_| "Preview daemon lock poisoned".to_string())?;
        let daemon = match guard.as_mut() {
            Some(d) => d,
            None => guard.insert(PreviewDaemon::start()?),
        };
        let res = daemon.request(cmd);
        if res.is_err() {
            // Restart cleanly once on crash/EOF
            if let Some(mut d) = guard.take() {
                let _ = d.child.kill();
            }
            let daemon = guard.insert(PreviewDaemon::start()?);
            return daemon.request(cmd);
        }
        res
    }

    /// Render a single exact page of any PDF using Windows 11's built-in WinRT
    /// `Windows.Data.Pdf.PdfDocument` API via the warm persistent PreviewDaemon.
    /// Returns `(total_pages, width, height, rgba_bytes)`.
    pub fn render_pdf_page(
        path: &Path,
        page_index: usize,
        max_width: u32,
    ) -> Result<(usize, usize, usize, Vec<u8>), String> {
        let cache_dir = std::env::temp_dir().join("litefiles_pdf_cache");
        let _ = std::fs::create_dir_all(&cache_dir);
        let key = hash_path(path);
        let meta_file = cache_dir.join(format!("{key}.pages"));
        let page_file = cache_dir.join(format!("{key}_p{page_index}.png"));

        // Instant cache hit (< 5 ms)!
        if page_file.is_file() && meta_file.is_file() {
            if let Ok(total_str) = std::fs::read_to_string(&meta_file) {
                if let Ok(total_pages) = total_str.trim().parse::<usize>() {
                    if let Ok(img) = image::open(&page_file) {
                        let rgba = img.to_rgba8();
                        return Ok((total_pages, rgba.width() as usize, rgba.height() as usize, rgba.into_raw()));
                    }
                }
            }
        }

        let clean_path = path.to_string_lossy().replace('\t', " ");
        let clean_cache = cache_dir.to_string_lossy().replace('\t', " ");
        let cmd = format!("PDF\t{clean_path}\t{clean_cache}\t{key}\t{page_index}\t{max_width}");
        let lines = daemon_call(&cmd)?;
        if let Some(err) = lines.iter().find_map(|l| l.strip_prefix("ERR=")) {
            return Err(err.to_string());
        }
        let stdout = lines.join("\n");
        let total_pages = stdout
            .lines()
            .find_map(|l| l.strip_prefix("PAGES="))
            .and_then(|s| s.trim().parse::<usize>().ok())
            .ok_or_else(|| "PDF renderer did not return page count".to_string())?;
        let _ = std::fs::write(&meta_file, total_pages.to_string());

        let img = image::open(&page_file)
            .map_err(|e| format!("Failed to decode rendered PDF page: {e}"))?;
        let rgba = img.to_rgba8();
        Ok((total_pages, rgba.width() as usize, rgba.height() as usize, rgba.into_raw()))
    }

    /// Return the exact native Windows 11 File Explorer small icon (RGBA) for a file extension or folder.
    /// Uses `SHGFI_USEFILEATTRIBUTES` so it runs in < 0.5 ms without touching disk!
    pub fn get_system_icon(ext: &str, is_dir: bool) -> Option<(usize, usize, Vec<u8>)> {
        let dummy = if is_dir {
            "folder".to_string()
        } else if ext.is_empty() {
            "file".to_string()
        } else {
            format!("file.{ext}")
        };
        let wide = to_wide(&dummy);
        let attrs = if is_dir { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };

        unsafe {
            let mut shfi = ShFileInfoW {
                hicon: std::ptr::null_mut(),
                i_icon: 0,
                dw_attributes: 0,
                sz_display_name: [0; 260],
                sz_type_name: [0; 80],
            };
            let ret = SHGetFileInfoW(
                wide.as_ptr(),
                attrs,
                &mut shfi,
                std::mem::size_of::<ShFileInfoW>() as u32,
                SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES,
            );
            if ret == 0 || shfi.hicon.is_null() {
                return None;
            }

            let mut icon_info = IconInfo {
                f_icon: 0,
                x_hotspot: 0,
                y_hotspot: 0,
                hbm_mask: std::ptr::null_mut(),
                hbm_color: std::ptr::null_mut(),
            };
            let mut result: Option<(usize, usize, Vec<u8>)> = None;

            if GetIconInfo(shfi.hicon, &mut icon_info) != 0 && !icon_info.hbm_color.is_null() {
                let hdc = GetDC(std::ptr::null_mut());
                if !hdc.is_null() {
                    let mut bmi = BitmapInfo {
                        bmi_header: BitmapInfoHeader {
                            bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                            bi_width: 0,
                            bi_height: 0,
                            bi_planes: 0,
                            bi_bit_count: 0,
                            bi_compression: 0,
                            bi_size_image: 0,
                            bi_x_pels_per_meter: 0,
                            bi_y_pels_per_meter: 0,
                            bi_clr_used: 0,
                            bi_clr_important: 0,
                        },
                        bmi_colors: [0],
                    };
                    if GetDIBits(hdc, icon_info.hbm_color, 0, 0, std::ptr::null_mut(), &mut bmi, DIB_RGB_COLORS) != 0 {
                        let w = bmi.bmi_header.bi_width.unsigned_abs() as usize;
                        let h = bmi.bmi_header.bi_height.unsigned_abs() as usize;
                        if w > 0 && h > 0 && w <= 128 && h <= 128 {
                            bmi.bmi_header.bi_height = -(h as i32);
                            bmi.bmi_header.bi_planes = 1;
                            bmi.bmi_header.bi_bit_count = 32;
                            bmi.bmi_header.bi_compression = BI_RGB;
                            let mut bgra = vec![0u8; w * h * 4];
                            if GetDIBits(
                                hdc,
                                icon_info.hbm_color,
                                0,
                                h as u32,
                                bgra.as_mut_ptr() as *mut c_void,
                                &mut bmi,
                                DIB_RGB_COLORS,
                            ) != 0
                            {
                                let all_zero = bgra.chunks_exact(4).all(|p| p[3] == 0);
                                for px in bgra.chunks_exact_mut(4) {
                                    px.swap(0, 2);
                                    if all_zero {
                                        px[3] = 255;
                                    }
                                }
                                result = Some((w, h, bgra));
                            }
                        }
                    }
                    ReleaseDC(std::ptr::null_mut(), hdc);
                }
            }

            if !icon_info.hbm_color.is_null() {
                DeleteObject(icon_info.hbm_color);
            }
            if !icon_info.hbm_mask.is_null() {
                DeleteObject(icon_info.hbm_mask);
            }
            DestroyIcon(shfi.hicon);
            result
        }
    }

    pub fn open_in_terminal(dir: &Path) {
        let wt = Command::new("wt.exe").arg("-d").arg(dir).spawn();
        if wt.is_err() {
            let _ = Command::new("powershell.exe")
                .args(["-NoExit", "-Command", &format!("Set-Location -LiteralPath '{}'", dir.display())])
                .spawn();
        }
    }

    pub fn reveal_in_explorer(path: &Path) {
        let _ = Command::new("explorer.exe")
            .arg(format!("/select,{}", path.display()))
            .spawn();
    }

    /// Extract readable text (Word/PowerPoint) or aligned spreadsheet table rows (Excel),
    /// plus embedded `docProps/thumbnail.*` cover art via the warm persistent PreviewDaemon.
    pub fn extract_office_preview(path: &Path) -> Option<super::OfficeContent> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "docx" | "xlsx" | "xlsm" | "pptx") {
            return None;
        }
        let clean_path = path.to_string_lossy().replace('\t', " ");
        let key = hash_path(path);
        let lines = daemon_call(&format!("OFFICE\t{clean_path}\t{key}")).ok()?;
        let mut iter = lines.into_iter().peekable();
        let kind = iter.next()?;

        let embedded_thumb = if let Some(next) = iter.peek() {
            if let Some(tpath) = next.strip_prefix("THUMB=").map(|s| s.to_string()) {
                iter.next();
                image::open(&tpath).ok().map(|img| {
                    let resized = img
                        .resize(420, 420, image::imageops::FilterType::Triangle)
                        .to_rgba8();
                    (resized.width() as usize, resized.height() as usize, resized.into_raw())
                })
            } else {
                None
            }
        } else {
            None
        };

        match kind.trim() {
            "TYPE=WORD" => {
                let text_lines: Vec<String> = iter.collect();
                if text_lines.is_empty() && embedded_thumb.is_none() {
                    None
                } else {
                    Some(super::OfficeContent::Document {
                        label: "Word Document (.docx)".to_string(),
                        lines: text_lines,
                        thumb: embedded_thumb,
                    })
                }
            }
            "TYPE=EXCEL" => {
                let sheets_line = iter
                    .next()
                    .and_then(|l| l.strip_prefix("SHEETS=").map(|s| s.to_string()))
                    .unwrap_or_else(|| "Sheet1".to_string());
                let sheet_names: Vec<String> = sheets_line
                    .split('\t')
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .collect();
                let first_sheet = sheet_names.first().map(|s| s.as_str()).unwrap_or("Sheet1");
                let label = if sheet_names.len() > 1 {
                    format!(
                        "Excel • {first_sheet} (+{} more sheet{})",
                        sheet_names.len() - 1,
                        if sheet_names.len() - 1 == 1 { "" } else { "s" }
                    )
                } else {
                    format!("Excel Spreadsheet • {first_sheet}")
                };
                let rows: Vec<Vec<String>> = iter
                    .map(|l| l.split('\t').map(|c| c.to_string()).collect())
                    .collect();
                if rows.is_empty() {
                    return embedded_thumb.map(|t| super::OfficeContent::Document {
                        label,
                        lines: vec!["(Empty worksheet)".to_string()],
                        thumb: Some(t),
                    });
                }
                let col_count = rows.iter().map(|r| r.len()).max().unwrap_or(1);
                let headers = (0..col_count).map(super::excel_col_name).collect();
                Some(super::OfficeContent::Table {
                    label,
                    headers,
                    rows,
                    sheets: if sheet_names.is_empty() {
                        vec!["Sheet1".to_string()]
                    } else {
                        sheet_names
                    },
                    thumb: embedded_thumb,
                })
            }
            "TYPE=PPT" => {
                let slide_count = iter
                    .next()
                    .and_then(|l| l.strip_prefix("SLIDES=").and_then(|s| s.trim().parse::<usize>().ok()))
                    .unwrap_or(0);
                let text_lines: Vec<String> = iter.collect();
                if text_lines.is_empty() && embedded_thumb.is_none() {
                    None
                } else {
                    Some(super::OfficeContent::Document {
                        label: format!("PowerPoint Presentation ({slide_count} slides)"),
                        lines: text_lines,
                        thumb: embedded_thumb,
                    })
                }
            }
            _ => None,
        }
    }
}

pub fn excel_col_name(mut idx: usize) -> String {
    let mut name = String::new();
    loop {
        let rem = (idx % 26) as u8;
        name.insert(0, (b'A' + rem) as char);
        if idx < 26 {
            break;
        }
        idx = idx / 26 - 1;
    }
    name
}

#[allow(dead_code)]
pub enum OfficeContent {
    Document {
        label: String,
        lines: Vec<String>,
        thumb: Option<(usize, usize, Vec<u8>)>,
    },
    Table {
        label: String,
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
        sheets: Vec<String>,
        thumb: Option<(usize, usize, Vec<u8>)>,
    },
}

#[cfg(windows)]
pub use imp::{
    extract_office_preview, get_cached_pdf_page0, get_drive_label, get_shell_thumbnail,
    get_system_icon, open_in_terminal, read_explorer_quick_access, render_pdf_page,
    reveal_in_explorer,
};

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn extract_office_preview(_path: &std::path::Path) -> Option<OfficeContent> {
    None
}

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn get_cached_pdf_page0(_path: &std::path::Path) -> Option<(usize, usize, Vec<u8>)> {
    None
}

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn get_drive_label(_root: &str) -> Option<String> {
    None
}

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn get_shell_thumbnail(_path: &std::path::Path, _max_dim: i32) -> Option<(usize, usize, Vec<u8>)> {
    None
}

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn read_explorer_quick_access() -> Vec<(String, std::path::PathBuf)> {
    Vec::new()
}

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn render_pdf_page(
    _path: &std::path::Path,
    _page_index: usize,
    _max_width: u32,
) -> Result<(usize, usize, usize, Vec<u8>), String> {
    Err("PDF page rendering requires Windows 11.".to_string())
}

#[cfg(not(windows))]
#[allow(dead_code)]
pub fn get_system_icon(_ext: &str, _is_dir: bool) -> Option<(usize, usize, Vec<u8>)> {
    None
}

#[cfg(not(windows))]
pub fn open_in_terminal(dir: &std::path::Path) {
    let _ = std::process::Command::new("x-terminal-emulator")
        .current_dir(dir)
        .spawn();
}

#[cfg(not(windows))]
pub fn reveal_in_explorer(path: &std::path::Path) {
    if let Some(parent) = path.parent() {
        let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
    }
}
