use eframe::egui::IconData;

/// Generate a crisp 64x64 RGBA app icon for litefiles (window title bar, taskbar & Alt+Tab).
/// Pure Rust, zero external image files or extra crates.
pub fn app_icon() -> IconData {
    const S: usize = 64;
    let mut rgba = vec![0u8; S * S * 4];

    let set_px = |buf: &mut [u8], x: usize, y: usize, r: u8, g: u8, b: u8, a: u8| {
        if x < S && y < S {
            let i = (y * S + x) * 4;
            // Alpha blend over existing pixel
            let src_a = a as f32 / 255.0;
            let dst_a = buf[i + 3] as f32 / 255.0;
            let out_a = src_a + dst_a * (1.0 - src_a);
            if out_a > 0.0 {
                buf[i] = ((r as f32 * src_a + buf[i] as f32 * dst_a * (1.0 - src_a)) / out_a) as u8;
                buf[i + 1] = ((g as f32 * src_a + buf[i + 1] as f32 * dst_a * (1.0 - src_a)) / out_a) as u8;
                buf[i + 2] = ((b as f32 * src_a + buf[i + 2] as f32 * dst_a * (1.0 - src_a)) / out_a) as u8;
                buf[i + 3] = (out_a * 255.0) as u8;
            }
        }
    };

    let fill_rounded_rect = |buf: &mut [u8], x0: f32, y0: f32, x1: f32, y1: f32, rad: f32, col: (u8, u8, u8, u8)| {
        let min_x = x0.floor().max(0.0) as usize;
        let max_x = x1.ceil().min((S - 1) as f32) as usize;
        let min_y = y0.floor().max(0.0) as usize;
        let max_y = y1.ceil().min((S - 1) as f32) as usize;
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hx = (x1 - x0) * 0.5 - rad;
        let hy = (y1 - y0) * 0.5 - rad;

        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let dx = (px - cx).abs() - hx;
                let dy = (py - cy).abs() - hy;
                let out_d = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt() + dx.max(dy).min(0.0) - rad;
                if out_d < 0.75 {
                    let cov = ((0.75 - out_d) / 1.5).clamp(0.0, 1.0);
                    let a = (col.3 as f32 * cov) as u8;
                    set_px(buf, x, y, col.0, col.1, col.2, a);
                }
            }
        }
    };

    // Background rounded dark tile with subtle blue accent border
    fill_rounded_rect(&mut rgba, 2.0, 2.0, 62.0, 62.0, 14.0, (96, 165, 250, 255));
    fill_rounded_rect(&mut rgba, 4.5, 4.5, 59.5, 59.5, 12.0, (24, 28, 38, 255));

    // Subtle bottom inner glow
    fill_rounded_rect(&mut rgba, 6.0, 32.0, 58.0, 58.0, 10.0, (32, 42, 62, 160));

    // Folder back tab (deeper warm amber)
    fill_rounded_rect(&mut rgba, 11.0, 15.0, 31.0, 26.0, 4.0, (217, 155, 42, 255));
    fill_rounded_rect(&mut rgba, 11.0, 19.0, 53.0, 49.0, 6.0, (217, 155, 42, 255));

    // Folder front sheet (bright gold)
    fill_rounded_rect(&mut rgba, 11.0, 23.0, 53.0, 49.0, 6.0, (245, 193, 86, 255));

    // Crisp highlight bar along top edge of front folder flap
    fill_rounded_rect(&mut rgba, 13.0, 24.0, 51.0, 26.5, 1.5, (254, 230, 150, 200));

    // Modern blue accent badge ("fast / Rust") in bottom-right corner
    fill_rounded_rect(&mut rgba, 34.0, 33.0, 51.0, 47.0, 4.5, (24, 28, 38, 230));
    fill_rounded_rect(&mut rgba, 36.0, 35.0, 49.0, 45.0, 3.0, (56, 189, 248, 255));

    IconData {
        rgba,
        width: S as u32,
        height: S as u32,
    }
}
