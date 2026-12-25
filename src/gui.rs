use std::path::PathBuf;
use std::time::Duration;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Frame, Key, Layout, Margin,
    Painter, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, Vec2,
};

use crate::app::{
    file_type_label, open_with_system, App, ClipboardMode, ConfirmModal, InputKind, InputModal,
    QuickIcon, QuickItem, ViewMode, PALETTE_COMMANDS,
};
use crate::format::{format_mode, format_size, format_time};
use crate::fs_worker::{DirEntryItem, PreviewKind};
use crate::sort::SortKey;

// RustyFiles / Windows 11 Dark Fluent palette
const BG_WINDOW: Color32 = Color32::from_rgb(24, 24, 28);
const BG_SURFACE: Color32 = Color32::from_rgb(31, 31, 36);
const BG_ELEVATED: Color32 = Color32::from_rgb(39, 39, 46);
const BG_HOVER: Color32 = Color32::from_rgb(46, 46, 54);
const BG_SELECTED: Color32 = Color32::from_rgb(31, 75, 122);
const BORDER: Color32 = Color32::from_rgb(50, 50, 58);
const ACCENT: Color32 = Color32::from_rgb(96, 165, 250);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(240, 242, 245);
const TEXT_MUTED: Color32 = Color32::from_rgb(148, 154, 166);
const FOLDER_GOLD: Color32 = Color32::from_rgb(245, 193, 86);
const LINK_PURPLE: Color32 = Color32::from_rgb(192, 132, 252);
const CODE_BLUE: Color32 = Color32::from_rgb(96, 165, 250);
const DOC_GREEN: Color32 = Color32::from_rgb(74, 222, 128);
const MEDIA_CORAL: Color32 = Color32::from_rgb(251, 146, 60);
const ERR_RED: Color32 = Color32::from_rgb(248, 113, 113);

pub fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_WINDOW;
    visuals.window_fill = BG_SURFACE;
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.extreme_bg_color = BG_ELEVATED;
    visuals.faint_bg_color = Color32::from_rgb(28, 28, 33);
    visuals.selection.bg_fill = BG_SELECTED;
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.noninteractive.bg_fill = BG_SURFACE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(0.0_f32, Color32::TRANSPARENT);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.bg_fill = BG_HOVER;
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.bg_fill = BG_SELECTED;
    visuals.widgets.active.corner_radius = CornerRadius::same(6);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(6.0, 4.0);
    style.spacing.button_padding = Vec2::new(8.0, 4.0);
    ctx.set_style(style);
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.worker.set_wake_ctx(ctx);
        let dirty = self.poll_worker();

        if self.standalone_quicklook {
            if ctx.input(|i| i.key_pressed(Key::Escape) || i.key_pressed(Key::Space)) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::Comma)) {
                self.settings_open = !self.settings_open;
            }
            egui::CentralPanel::default()
                .frame(Frame::new().fill(BG_WINDOW).inner_margin(Margin::same(10)))
                .show(ctx, |ui| {
                    render_preview(self, ui);
                });
            render_settings_modal(self, ctx);
            if dirty {
                ctx.request_repaint();
            }
            return;
        }

        handle_shortcuts(self, ctx);

        // External file drops from Windows Explorer / Desktop / anywhere
        let dropped_external: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !dropped_external.is_empty() {
            self.import_dropped_files(dropped_external);
        }
        let hovering_external = ctx.input(|i| !i.raw.hovered_files.is_empty());

        // Top tab bar
        egui::TopBottomPanel::top("tab_bar")
            .exact_height(38.0)
            .frame(Frame::new().fill(BG_SURFACE).inner_margin(Margin::symmetric(10, 6)).stroke(Stroke::new(1.0_f32, BORDER)))
            .show(ctx, |ui| {
                render_tab_bar(self, ui);
            });

        // Navigation toolbar
        egui::TopBottomPanel::top("toolbar")
            .exact_height(42.0)
            .frame(Frame::new().fill(BG_WINDOW).inner_margin(Margin::symmetric(10, 6)).stroke(Stroke::new(1.0_f32, BORDER)))
            .show(ctx, |ui| {
                render_toolbar(self, ui);
            });

        // Bottom status bar
        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(28.0)
            .frame(Frame::new().fill(BG_SURFACE).inner_margin(Margin::symmetric(12, 4)).stroke(Stroke::new(1.0_f32, BORDER)))
            .show(ctx, |ui| {
                render_status_bar(self, ui);
            });

        // Left sidebar (Quick Access & Drives)
        if self.show_sidebar {
            egui::SidePanel::left("sidebar")
                .resizable(true)
                .default_width(188.0)
                .width_range(140.0..=280.0)
                .frame(Frame::new().fill(BG_SURFACE).inner_margin(Margin::symmetric(8, 10)).stroke(Stroke::new(1.0_f32, BORDER)))
                .show(ctx, |ui| {
                    render_sidebar(self, ui);
                });
        }

        // Optional right-side DirectLook Preview panel
        if self.preview.enabled {
            egui::SidePanel::right("preview_panel")
                .resizable(true)
                .default_width(320.0)
                .width_range(220.0..=560.0)
                .frame(Frame::new().fill(BG_SURFACE).inner_margin(Margin::symmetric(12, 10)).stroke(Stroke::new(1.0_f32, BORDER)))
                .show(ctx, |ui| {
                    render_preview(self, ui);
                });
        }

        // Main file pane(s)
        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG_WINDOW).inner_margin(Margin::same(8)))
            .show(ctx, |ui| {
                if self.home_view_open {
                    render_home_view(self, ui);
                } else if self.dual_pane {
                    let avail = ui.available_size();
                    let gap = 8.0;
                    let each_w = ((avail.x - gap) / 2.0).max(160.0);
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(Vec2::new(each_w, avail.y), Layout::top_down(Align::Min), |ui| {
                            render_pane(self, ui, 0);
                        });
                        ui.add_space(gap);
                        ui.allocate_ui_with_layout(Vec2::new(each_w, avail.y), Layout::top_down(Align::Min), |ui| {
                            render_pane(self, ui, 1);
                        });
                    });
                } else {
                    render_pane(self, ui, 0);
                }
            });

        // Modals / Overlays
        render_quicklook_modal(self, ctx);
        render_settings_modal(self, ctx);
        render_convert_wheel(self, ctx);
        render_convert_progress(self, ctx);
        render_properties_modal(self, ctx);
        render_palette_modal(self, ctx);
        render_search_modal(self, ctx);
        render_input_modal(self, ctx);
        render_confirm_modal(self, ctx);

        // External file drop overlay & internal drag pill
        if hovering_external {
            render_external_drop_overlay(self, ctx);
        }
        render_drag_overlay(self, ctx);

        // Hand off drag to native Windows OLE DoDragDrop (CF_HDROP) when leaving the window
        // so files can be dropped onto NotchRS, Explorer, Desktop, browsers, etc.
        if let Some(src) = self.dragging.clone() {
            let (primary_down, hover_pos, screen_rect) = ctx.input(|i| {
                (
                    i.pointer.primary_down(),
                    i.pointer.hover_pos(),
                    i.screen_rect(),
                )
            });
            let left_window = primary_down
                && match hover_pos {
                    None => true,
                    Some(p) => !screen_rect.shrink(2.0).contains(p),
                };
            if left_window {
                self.dragging = None;
                let moved = crate::win_drag::start_drag_file(&src);
                if moved {
                    self.reload_active();
                }
            }
        }

        // Clear internal drag once pointer is released (after drop targets ran)
        if self.dragging.is_some() && ctx.input(|i| i.pointer.any_released()) {
            self.dragging = None;
        }

        // Pure event-driven repaint: workers wake the UI directly on completion,
        // keeping CPU at ~0% both when idle and while waiting on PDF/preview renders.
        if dirty || self.dragging.is_some() {
            ctx.request_repaint();
        } else if self.status.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
}

fn handle_shortcuts(app: &mut App, ctx: &egui::Context) {
    let modal_open = app.input.is_some() || app.confirm.is_some() || app.palette_open || app.search.active || app.settings_open || app.convert_wheel_open;
    let text_focused = ctx.wants_keyboard_input();

    // Standalone Ctrl tap (press + release without pressing any other key) toggles the Filee radial wheel!
    let (ctrl_now, any_key_event) = ctx.input(|i| {
        let key_evt = i.events.iter().any(|ev| {
            matches!(ev, egui::Event::Key { pressed: true, .. })
        });
        (i.modifiers.ctrl, key_evt)
    });
    if ctrl_now && !app.ctrl_down_prev {
        app.ctrl_used_combo = false;
    }
    if ctrl_now && any_key_event {
        app.ctrl_used_combo = true;
    }
    let ctrl_tapped = !ctrl_now && app.ctrl_down_prev && !app.ctrl_used_combo;
    app.ctrl_down_prev = ctrl_now;
    if ctrl_tapped && !text_focused && !app.input.is_some() && !app.confirm.is_some() && !app.palette_open && !app.settings_open {
        if app.convert_wheel_open {
            app.convert_wheel_open = false;
            app.convert_wheel_opened_at = None;
        } else if let Some(entry) = app.active_tab().selected_entry() {
            if !entry.is_dir {
                let p = entry.path.clone();
                let center = ctx.input(|i| i.pointer.hover_pos().unwrap_or_else(|| i.screen_rect().center()));
                app.open_convert_wheel(vec![p], center);
            }
        }
        return;
    }

    ctx.input(|i| {
        if app.convert_wheel_open && i.key_pressed(Key::Tab) {
            app.convert_wheel_back = !app.convert_wheel_back;
            return;
        }
        if i.modifiers.command && i.key_pressed(Key::Comma) {
            app.settings_open = !app.settings_open;
            return;
        }
        if i.modifiers.command && i.modifiers.shift && i.key_pressed(Key::C) {
            if let Some(e) = app.active_tab().selected_entry() {
                if !e.is_dir {
                    let center = i.pointer.hover_pos().unwrap_or_else(|| i.screen_rect().center());
                    let p = e.path.clone();
                    app.open_convert_wheel(vec![p], center);
                }
            }
            return;
        }
        if i.key_pressed(Key::Escape) {
            if app.dragging.is_some() {
                app.dragging = None;
            } else if app.convert_wheel_open {
                app.convert_wheel_open = false;
                app.convert_wheel_opened_at = None;
            } else if app.settings_open {
                app.settings_open = false;
            } else if app.properties.is_some() {
                app.properties = None;
            } else if app.quicklook_open {
                app.quicklook_open = false;
            } else if app.palette_open {
                app.palette_open = false;
            } else if app.input.is_some() {
                app.input = None;
            } else if app.confirm.is_some() {
                app.confirm = None;
            } else if app.search.active {
                app.search.active = false;
            } else {
                app.multi_selected.clear();
            }
            return;
        }
        // Inside Quick Look: Left/Right flip PDF pages, Up/Down browse files live!
        if app.quicklook_open && !text_focused {
            if app.preview.pdf_total_pages > 1 {
                if i.key_pressed(Key::ArrowRight) && app.preview.pdf_page + 1 < app.preview.pdf_total_pages {
                    let next = app.preview.pdf_page + 1;
                    app.request_pdf_page(next);
                    return;
                }
                if i.key_pressed(Key::ArrowLeft) && app.preview.pdf_page > 0 {
                    let prev = app.preview.pdf_page - 1;
                    app.request_pdf_page(prev);
                    return;
                }
            }
            if i.key_pressed(Key::ArrowDown) {
                app.active_tab_mut().move_selection(1);
                app.request_preview_if_enabled();
                return;
            }
            if i.key_pressed(Key::ArrowUp) {
                app.active_tab_mut().move_selection(-1);
                app.request_preview_if_enabled();
                return;
            }
            if i.key_pressed(Key::Space) {
                app.toggle_quicklook();
                return;
            }
        }
        if i.modifiers.command && i.key_pressed(Key::P) {
            app.palette_open = !app.palette_open;
            app.palette_query.clear();
            app.palette_focus = true;
            return;
        }
        if modal_open || text_focused {
            return;
        }
        if i.modifiers.command && i.key_pressed(Key::T) {
            app.new_tab();
        } else if i.modifiers.command && i.key_pressed(Key::W) {
            app.close_active_tab();
        } else if i.modifiers.command && i.key_pressed(Key::F) {
            app.execute_command("search");
        } else if i.modifiers.command && i.key_pressed(Key::R) {
            app.execute_command("refresh");
        } else if i.modifiers.command && i.key_pressed(Key::Z) {
            app.undo_last();
        } else if i.modifiers.command && i.modifiers.shift && i.key_pressed(Key::N) {
            app.execute_command("new_dir");
        } else if i.modifiers.command && i.key_pressed(Key::N) {
            app.execute_command("new_file");
        } else if i.modifiers.command && i.key_pressed(Key::Backslash) {
            app.toggle_dual_pane();
        } else if i.modifiers.command && i.key_pressed(Key::C) {
            if let Some(e) = app.active_tab().selected_entry() {
                app.yank_path(e.path.clone(), ClipboardMode::Copy);
            }
        } else if i.modifiers.command && i.key_pressed(Key::X) {
            if let Some(e) = app.active_tab().selected_entry() {
                app.yank_path(e.path.clone(), ClipboardMode::Cut);
            }
        } else if i.modifiers.command && i.key_pressed(Key::V) {
            app.paste_clipboard();
        } else if i.key_pressed(Key::Space) {
            app.toggle_quicklook();
        } else if i.key_pressed(Key::F2) {
            app.toggle_dual_pane();
        } else if i.key_pressed(Key::F5) {
            app.transfer_to_other_pane(false);
        } else if i.key_pressed(Key::F6) {
            app.transfer_to_other_pane(true);
        } else if i.key_pressed(Key::Delete) {
            app.execute_command("delete");
        } else if i.key_pressed(Key::Backspace) || (i.modifiers.alt && i.key_pressed(Key::ArrowLeft)) {
            app.go_back();
        } else if i.modifiers.alt && i.key_pressed(Key::ArrowUp) {
            app.go_parent();
        } else if i.key_pressed(Key::ArrowDown) {
            app.active_tab_mut().move_selection(1);
            app.request_preview_if_enabled();
        } else if i.key_pressed(Key::ArrowUp) {
            app.active_tab_mut().move_selection(-1);
            app.request_preview_if_enabled();
        } else if i.modifiers.command && i.key_pressed(Key::A) {
            app.select_all();
        } else if i.modifiers.alt && i.key_pressed(Key::Enter) {
            app.execute_command("properties");
        } else if i.key_pressed(Key::Enter) {
            if let Some(e) = app.active_tab().selected_entry().cloned() {
                app.open_entry(&e);
            }
        } else if i.key_pressed(Key::Tab) && app.dual_pane {
            app.active_pane = 1 - app.active_pane;
            app.request_preview_if_enabled();
        } else if i.key_pressed(Key::Period) && !i.modifiers.any() {
            app.execute_command("toggle_hidden");
        }
    });
}

fn render_tab_bar(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal_centered(|ui| {
        ui.label(
            RichText::new("litefiles")
                .strong()
                .size(13.5)
                .color(ACCENT),
        );
        ui.separator();

        let pane_idx = app.active_pane;
        let tab_count = app.panes[pane_idx].tabs.len();
        let active_tab = app.panes[pane_idx].active_tab;
        let mut switch_to = None;
        let mut close_idx = None;

        for idx in 0..tab_count {
            let title = app.panes[pane_idx].tabs[idx].title();
            let is_active = idx == active_tab;
            let fill = if is_active { BG_ELEVATED } else { Color32::TRANSPARENT };
            let stroke = if is_active { Stroke::new(1.0_f32, BORDER) } else { Stroke::NONE };

            Frame::new()
                .fill(fill)
                .stroke(stroke)
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(8, 3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let resp = ui.add(
                            egui::Label::new(
                                RichText::new(title)
                                    .size(12.5)
                                    .color(if is_active { TEXT_PRIMARY } else { TEXT_MUTED }),
                            )
                            .sense(Sense::click()),
                        );
                        if resp.clicked() {
                            switch_to = Some(idx);
                        }
                        if tab_count > 1 {
                            if ui
                                .add(
                                    egui::Button::new(RichText::new("×").size(12.0).color(TEXT_MUTED))
                                        .frame(false),
                                )
                                .clicked()
                            {
                                close_idx = Some(idx);
                            }
                        }
                    });
                });
        }

        if let Some(i) = switch_to {
            app.panes[pane_idx].active_tab = i;
            app.request_preview_if_enabled();
        }
        if let Some(i) = close_idx {
            app.close_tab_at(pane_idx, i);
        }

        if ui.small_button("+").on_hover_text("New tab (Ctrl+T)").clicked() {
            app.new_tab();
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .selectable_label(app.palette_open, "⌘ Palette")
                .on_hover_text("Command Palette (Ctrl+P)")
                .clicked()
            {
                app.palette_open = !app.palette_open;
                app.palette_query.clear();
                app.palette_focus = true;
            }
            if ui
                .selectable_label(app.preview.enabled, "Preview")
                .on_hover_text("DirectLook Preview (Space)")
                .clicked()
            {
                app.toggle_preview();
            }
            if ui
                .selectable_label(app.dual_pane, "Dual")
                .on_hover_text("Toggle Dual Pane (F2)")
                .clicked()
            {
                app.toggle_dual_pane();
            }
            if ui
                .selectable_label(app.show_sidebar, "Sidebar")
                .on_hover_text("Toggle Quick Access Sidebar")
                .clicked()
            {
                app.show_sidebar = !app.show_sidebar;
            }
        });
    });
}

fn icon_nav_button(ui: &mut egui::Ui, enabled: bool, tooltip: &str, kind: &str) -> bool {
    let size = Vec2::new(26.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let bg = if enabled && resp.hovered() {
        BG_HOVER
    } else if enabled {
        BG_ELEVATED
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(5), bg);
    let color = if enabled { TEXT_PRIMARY } else { TEXT_MUTED.linear_multiply(0.45) };
    let c = rect.center();
    let p = ui.painter();
    let s = Stroke::new(1.7_f32, color);
    match kind {
        "back" => {
            p.line_segment([Pos2::new(c.x + 5.0, c.y), Pos2::new(c.x - 5.0, c.y)], s);
            p.line_segment([Pos2::new(c.x - 5.0, c.y), Pos2::new(c.x - 1.0, c.y - 4.0)], s);
            p.line_segment([Pos2::new(c.x - 5.0, c.y), Pos2::new(c.x - 1.0, c.y + 4.0)], s);
        }
        "fwd" => {
            p.line_segment([Pos2::new(c.x - 5.0, c.y), Pos2::new(c.x + 5.0, c.y)], s);
            p.line_segment([Pos2::new(c.x + 5.0, c.y), Pos2::new(c.x + 1.0, c.y - 4.0)], s);
            p.line_segment([Pos2::new(c.x + 5.0, c.y), Pos2::new(c.x + 1.0, c.y + 4.0)], s);
        }
        "up" => {
            p.line_segment([Pos2::new(c.x, c.y + 5.0), Pos2::new(c.x, c.y - 5.0)], s);
            p.line_segment([Pos2::new(c.x, c.y - 5.0), Pos2::new(c.x - 4.0, c.y - 1.0)], s);
            p.line_segment([Pos2::new(c.x, c.y - 5.0), Pos2::new(c.x + 4.0, c.y - 1.0)], s);
        }
        "refresh" => {
            let r = 5.0_f32;
            let mut pts = Vec::new();
            for i in 0..=14 {
                let a = (i as f32 / 14.0) * std::f32::consts::PI * 1.65 - 0.6;
                pts.push(Pos2::new(c.x + r * a.cos(), c.y + r * a.sin()));
            }
            p.add(egui::Shape::line(pts, s));
            p.line_segment([Pos2::new(c.x + 2.0, c.y - 5.0), Pos2::new(c.x + 5.5, c.y - 3.0)], s);
            p.line_segment([Pos2::new(c.x + 5.5, c.y - 3.0), Pos2::new(c.x + 3.0, c.y - 0.5)], s);
        }
        _ => {}
    }
    resp.on_hover_text(tooltip).clicked() && enabled
}

fn render_toolbar(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal_centered(|ui| {
        let can_back = !app.active_tab().history_back.is_empty();
        let can_fwd = !app.active_tab().history_forward.is_empty();

        if icon_nav_button(ui, can_back, "Back (Backspace)", "back") {
            app.go_back();
        }
        if icon_nav_button(ui, can_fwd, "Forward", "fwd") {
            app.go_forward();
        }
        if icon_nav_button(ui, true, "Up one folder (Alt+Up)", "up") {
            app.go_parent();
        }
        if icon_nav_button(ui, true, "Refresh (Ctrl+R)", "refresh") {
            app.reload_active();
        }

        // Address / breadcrumb bar
        let bar_w = (ui.available_width() - 430.0).max(120.0);
        Frame::new()
            .fill(BG_ELEVATED)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.set_min_width(bar_w);
                ui.set_max_width(bar_w);
                ui.horizontal(|ui| {
                    if app.active_tab().editing_path {
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut app.active_tab_mut().path_input)
                                .desired_width(bar_w - 30.0)
                                .frame(false),
                        );
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            let target = PathBuf::from(app.active_tab().path_input.trim());
                            app.navigate_active(target);
                        } else if resp.lost_focus() {
                            app.active_tab_mut().editing_path = false;
                        }
                    } else {
                        let current = app.active_tab().path.clone();
                        let mut crumbs: Vec<(String, PathBuf)> = Vec::new();
                        let mut acc = PathBuf::new();
                        for comp in current.components() {
                            acc.push(comp);
                            let raw = comp.as_os_str().to_string_lossy().into_owned();
                            if raw == "\\" || raw == "/" {
                                if crumbs.is_empty() {
                                    crumbs.push((raw, acc.clone()));
                                }
                                continue;
                            }
                            let display = raw.trim_end_matches(['\\', '/']).to_string();
                            crumbs.push((display, acc.clone()));
                        }
                        let mut nav_target = None;
                        for (i, (label, path)) in crumbs.iter().enumerate() {
                            if i > 0 {
                                ui.label(RichText::new("›").color(TEXT_MUTED).size(12.0));
                            }
                            if ui
                                .add(egui::Button::new(RichText::new(label).size(12.5)).frame(false))
                                .clicked()
                            {
                                nav_target = Some(path.clone());
                            }
                        }
                        if let Some(p) = nav_target {
                            app.navigate_active(p);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Edit").on_hover_text("Edit path").clicked() {
                                let p = app.active_tab().path.to_string_lossy().into_owned();
                                let tab = app.active_tab_mut();
                                tab.path_input = p;
                                tab.editing_path = true;
                            }
                        });
                    }
                });
            });

        // Live filter box
        let mut filter_changed = false;
        Frame::new()
            .fill(BG_ELEVATED)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(6, 3))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut app.active_tab_mut().filter)
                            .hint_text("Filter folder…")
                            .desired_width(115.0)
                            .frame(false),
                    );
                    if resp.changed() {
                        filter_changed = true;
                    }
                });
            });
        if filter_changed {
            app.active_tab_mut().recompute_filter();
        }

        if ui.button("Search").on_hover_text("Recursive search (Ctrl+F)").clicked() {
            app.execute_command("search");
        }
        if ui.button("+ Folder").on_hover_text("New folder (Ctrl+Shift+N)").clicked() {
            app.execute_command("new_dir");
        }

        // View toggle
        let view_label = match app.view_mode {
            ViewMode::Details => "Grid",
            ViewMode::Grid => "List",
        };
        if ui.button(view_label).on_hover_text("Switch Details / Grid view").clicked() {
            app.execute_command("toggle_view");
        }

        // Sort menu
        egui::ComboBox::from_id_salt("sort_key")
            .selected_text(format!(
                "{}{}",
                app.active_tab().sort_key.label(),
                if app.active_tab().sort_desc { " ↓" } else { " ↑" }
            ))
            .width(92.0)
            .show_ui(ui, |ui| {
                for key in [SortKey::Name, SortKey::Size, SortKey::Modified, SortKey::Created] {
                    if ui.selectable_label(app.active_tab().sort_key == key, key.label()).clicked() {
                        app.active_tab_mut().sort_key = key;
                        app.active_tab_mut().resort();
                    }
                }
                ui.separator();
                if ui.button("Reverse order").clicked() {
                    app.active_tab_mut().sort_desc = !app.active_tab_mut().sort_desc;
                    app.active_tab_mut().resort();
                }
            });

        if ui.button("Convert").on_hover_text("Convert selected file (Tap Ctrl or Ctrl+Shift+C)").clicked() {
            if let Some(e) = app.active_tab().selected_entry() {
                if !e.is_dir {
                    let p = e.path.clone();
                    let center = ui.ctx().screen_rect().center();
                    app.open_convert_wheel(vec![p], center);
                } else {
                    app.set_status("Select a file to convert", true);
                }
            }
        }
        if ui.button("Settings").on_hover_text("Settings & Plugins (Ctrl+,)").clicked() {
            app.settings_open = !app.settings_open;
        }
    });
}

fn draw_quick_icon(painter: &Painter, rect: Rect, icon: QuickIcon) {
    let c = rect.center();
    match icon {
        QuickIcon::Home => {
            let color = Color32::from_rgb(245, 193, 86);
            painter.add(egui::Shape::convex_polygon(
                vec![Pos2::new(c.x, rect.top()), Pos2::new(rect.right(), c.y), Pos2::new(rect.left(), c.y)],
                color,
                Stroke::NONE,
            ));
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(rect.left() + 2.0, c.y - 1.0), Pos2::new(rect.right() - 2.0, rect.bottom())),
                CornerRadius::same(1),
                color,
            );
        }
        QuickIcon::Gallery => {
            let color = Color32::from_rgb(56, 189, 248);
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(rect.left(), rect.top() + 1.5), Pos2::new(rect.right(), rect.bottom() - 1.5)),
                CornerRadius::same(2),
                color,
            );
            painter.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(rect.left() + 1.5, rect.bottom() - 2.0),
                    Pos2::new(c.x - 1.0, c.y - 1.0),
                    Pos2::new(c.x + 3.0, rect.bottom() - 2.0),
                ],
                Color32::from_rgb(14, 116, 144),
                Stroke::NONE,
            ));
            painter.circle_filled(Pos2::new(rect.right() - 3.5, rect.top() + 4.5), 1.6, Color32::from_rgb(254, 240, 138));
        }
        QuickIcon::Folder => {
            let color = FOLDER_GOLD;
            let tab = Rect::from_min_max(
                rect.min,
                Pos2::new(rect.left() + rect.width() * 0.45, rect.top() + rect.height() * 0.35),
            );
            let body = Rect::from_min_max(
                Pos2::new(rect.left(), rect.top() + rect.height() * 0.2),
                rect.max,
            );
            painter.rect_filled(tab, CornerRadius::same(2), color);
            painter.rect_filled(body, CornerRadius::same(2), color);
        }
        QuickIcon::Network => {
            let color = Color32::from_rgb(56, 189, 248);
            painter.circle_stroke(c, 5.5, Stroke::new(1.4_f32, color));
            painter.line_segment([Pos2::new(c.x - 5.5, c.y), Pos2::new(c.x + 5.5, c.y)], Stroke::new(1.2_f32, color));
            painter.line_segment([Pos2::new(c.x, c.y - 5.5), Pos2::new(c.x, c.y + 5.5)], Stroke::new(1.2_f32, color));
        }
        QuickIcon::OneDrive => {
            let color = Color32::from_rgb(56, 189, 248);
            painter.circle_filled(Pos2::new(c.x - 3.0, c.y + 1.0), 4.0, color);
            painter.circle_filled(Pos2::new(c.x + 1.5, c.y - 1.5), 4.5, color);
            painter.circle_filled(Pos2::new(c.x + 4.5, c.y + 1.5), 3.3, color);
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(c.x - 5.0, c.y + 1.0), Pos2::new(c.x + 6.0, c.y + 5.0)),
                CornerRadius::same(1),
                color,
            );
        }
        QuickIcon::Desktop => {
            let color = Color32::from_rgb(96, 165, 250);
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(rect.left(), rect.top() + 1.0), Pos2::new(rect.right(), rect.bottom() - 3.0)),
                CornerRadius::same(2),
                color,
            );
            painter.line_segment(
                [Pos2::new(c.x - 4.0, rect.bottom() - 0.5), Pos2::new(c.x + 4.0, rect.bottom() - 0.5)],
                Stroke::new(2.0_f32, color),
            );
        }
        QuickIcon::Downloads => {
            let color = Color32::from_rgb(74, 222, 128);
            let s = Stroke::new(2.0_f32, color);
            painter.line_segment([Pos2::new(c.x, rect.top() + 1.0), Pos2::new(c.x, rect.bottom() - 4.0)], s);
            painter.line_segment([Pos2::new(c.x - 4.0, c.y), Pos2::new(c.x, rect.bottom() - 3.0)], s);
            painter.line_segment([Pos2::new(c.x + 4.0, c.y), Pos2::new(c.x, rect.bottom() - 3.0)], s);
            painter.line_segment([Pos2::new(rect.left() + 1.0, rect.bottom() - 0.5), Pos2::new(rect.right() - 1.0, rect.bottom() - 0.5)], s);
        }
        QuickIcon::Documents => {
            let color = Color32::from_rgb(148, 163, 184);
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(rect.left() + 2.0, rect.top()), Pos2::new(rect.right() - 2.0, rect.bottom())),
                CornerRadius::same(2),
                color,
            );
            let ls = Stroke::new(1.0_f32, BG_SURFACE);
            painter.line_segment([Pos2::new(rect.left() + 4.5, c.y - 2.0), Pos2::new(rect.right() - 4.5, c.y - 2.0)], ls);
            painter.line_segment([Pos2::new(rect.left() + 4.5, c.y + 1.5), Pos2::new(rect.right() - 4.5, c.y + 1.5)], ls);
        }
        QuickIcon::Pictures => {
            let color = Color32::from_rgb(52, 211, 153);
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(rect.left(), rect.top() + 1.5), Pos2::new(rect.right(), rect.bottom() - 1.5)),
                CornerRadius::same(2),
                color,
            );
            painter.circle_filled(Pos2::new(rect.left() + 4.5, rect.top() + 5.0), 1.8, Color32::from_rgb(254, 240, 138));
        }
        QuickIcon::Videos => {
            let color = Color32::from_rgb(192, 132, 252);
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(rect.left(), rect.top() + 2.0), Pos2::new(rect.right(), rect.bottom() - 2.0)),
                CornerRadius::same(2),
                color,
            );
            painter.add(egui::Shape::convex_polygon(
                vec![Pos2::new(c.x - 2.0, c.y - 3.0), Pos2::new(c.x + 3.5, c.y), Pos2::new(c.x - 2.0, c.y + 3.0)],
                BG_SURFACE,
                Stroke::NONE,
            ));
        }
        QuickIcon::Music => {
            let color = Color32::from_rgb(251, 146, 60);
            painter.circle_filled(Pos2::new(c.x - 3.0, rect.bottom() - 3.0), 2.8, color);
            painter.circle_filled(Pos2::new(c.x + 3.5, rect.bottom() - 4.0), 2.5, color);
            let s = Stroke::new(1.8_f32, color);
            painter.line_segment([Pos2::new(c.x - 0.5, rect.bottom() - 3.0), Pos2::new(c.x - 0.5, rect.top() + 2.0)], s);
            painter.line_segment([Pos2::new(c.x + 5.5, rect.bottom() - 4.0), Pos2::new(c.x + 5.5, rect.top() + 1.0)], s);
            painter.line_segment([Pos2::new(c.x - 0.5, rect.top() + 2.0), Pos2::new(c.x + 5.5, rect.top() + 1.0)], s);
        }
        QuickIcon::Recent => {
            let color = Color32::from_rgb(129, 140, 248);
            painter.circle_stroke(c, 6.0, Stroke::new(1.6_f32, color));
            let s = Stroke::new(1.5_f32, color);
            painter.line_segment([c, Pos2::new(c.x, c.y - 3.5)], s);
            painter.line_segment([c, Pos2::new(c.x + 3.0, c.y + 1.0)], s);
        }
        QuickIcon::Drive => {
            let color = Color32::from_rgb(156, 163, 175);
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(rect.left(), rect.top() + 3.0), Pos2::new(rect.right(), rect.bottom() - 2.0)),
                CornerRadius::same(2),
                color,
            );
            painter.circle_filled(Pos2::new(rect.right() - 3.5, c.y + 2.0), 1.3, Color32::from_rgb(74, 222, 128));
        }
    }
}

fn sidebar_row(ui: &mut egui::Ui, item: &QuickItem, selected: bool, can_drop: bool) -> (bool, bool) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
    let drop_hover = can_drop && resp.hovered();
    let bg = if drop_hover {
        BG_SELECTED
    } else if selected {
        BG_SELECTED
    } else if resp.hovered() {
        BG_HOVER
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
    }
    if drop_hover {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(1.5_f32, ACCENT),
            StrokeKind::Inside,
        );
    }
    let icon_rect = Rect::from_center_size(Pos2::new(rect.left() + 14.0, rect.center().y), Vec2::new(14.0, 14.0));
    draw_quick_icon(ui.painter(), icon_rect, item.icon);
    ui.painter().text(
        Pos2::new(rect.left() + 30.0, rect.center().y),
        Align2::LEFT_CENTER,
        &item.label,
        FontId::proportional(12.5),
        if selected || drop_hover { Color32::WHITE } else { TEXT_PRIMARY },
    );
    let dropped = drop_hover && ui.input(|i| i.pointer.any_released());
    (resp.clicked(), dropped)
}

fn render_sidebar(app: &mut App, ui: &mut egui::Ui) {
    let active_path = app.active_tab().path.clone();
    let drag_src = app.dragging.clone();
    let copy_key = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
    let mut nav_target = None;
    let mut open_home = false;
    let mut drop_target: Option<PathBuf> = None;
    let mut open_network = false;

    ScrollArea::vertical().id_salt("sidebar_scroll").show(ui, |ui| {
        // Section 1: Home, Gallery, OneDrive (<Name> - Personal)
        for item in &app.top_items {
            let can_drop = drag_src.as_ref().map_or(false, |s| s != &item.path);
            let is_active = if item.icon == QuickIcon::Home {
                app.home_view_open
            } else {
                !app.home_view_open && active_path == item.path
            };
            let (clicked, dropped) = sidebar_row(ui, item, is_active, can_drop);
            if clicked {
                if item.icon == QuickIcon::Home {
                    open_home = true;
                } else {
                    nav_target = Some(item.path.clone());
                }
            }
            if dropped {
                drop_target = Some(item.path.clone());
            }
        }

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        // Section 2: Quick Access / Pinned & Explorer folders
        for item in &app.quick_access {
            let can_drop = drag_src.as_ref().map_or(false, |s| s != &item.path);
            let (clicked, dropped) = sidebar_row(ui, item, !app.home_view_open && active_path == item.path, can_drop);
            if clicked {
                nav_target = Some(item.path.clone());
            }
            if dropped {
                drop_target = Some(item.path.clone());
            }
        }

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        // Section 3: This PC, Drives & Network
        ui.label(RichText::new("THIS PC").size(10.5).strong().color(TEXT_MUTED));
        ui.add_space(4.0);
        for item in &app.drives {
            let can_drop = drag_src.as_ref().map_or(false, |s| s != &item.path);
            let (clicked, dropped) = sidebar_row(ui, item, !app.home_view_open && active_path == item.path, can_drop);
            if clicked {
                nav_target = Some(item.path.clone());
            }
            if dropped {
                drop_target = Some(item.path.clone());
            }
        }
        let net_item = QuickItem {
            label: "Network".to_string(),
            path: PathBuf::from(r"\\"),
            icon: QuickIcon::Network,
            pinned: false,
        };
        let (net_clicked, _) = sidebar_row(ui, &net_item, false, false);
        if net_clicked {
            open_network = true;
        }

        ui.add_space(12.0);
        ui.separator();
        ui.add_space(6.0);
        let mut hidden = app.active_tab().show_hidden;
        if ui.checkbox(&mut hidden, "Show hidden files").changed() {
            app.active_tab_mut().show_hidden = hidden;
            app.reload_active();
        }
    });

    if let (Some(src), Some(dst)) = (drag_src, drop_target) {
        app.drop_item_into(src, dst, copy_key);
        app.dragging = None;
    } else if open_home {
        app.home_view_open = true;
        app.worker.request_recent_files();
        app.worker.request_explorer_quick_access();
    } else if let Some(p) = nav_target {
        app.home_view_open = false;
        app.navigate_active(p);
    } else if open_network {
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("explorer.exe")
                .arg("shell:NetworkPlacesFolder")
                .spawn();
        }
        #[cfg(not(windows))]
        {
            app.set_status("Network browsing is Windows-only", false);
        }
    }
}

fn render_home_view(app: &mut App, ui: &mut egui::Ui) {
    let mut open_folder: Option<PathBuf> = None;
    let mut preview_file: Option<PathBuf> = None;
    let mut quicklook_file: Option<PathBuf> = None;
    let mut reveal_file: Option<PathBuf> = None;
    let mut refresh_sync = false;

    ScrollArea::vertical().id_salt("home_dashboard_scroll").show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Home").size(20.0).strong().color(TEXT_PRIMARY));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Sync Explorer & Refresh").clicked() {
                    refresh_sync = true;
                }
            });
        });
        ui.add_space(10.0);

        // Synced Quick Access Folders Grid with crisp folder icons
        ui.label(RichText::new("QUICK ACCESS FOLDERS").size(10.5).strong().color(TEXT_MUTED));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            for item in &app.quick_access {
                let size = Vec2::new(136.0, 36.0);
                let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                let bg = if resp.hovered() { BG_HOVER } else { BG_ELEVATED };
                ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
                let icon_rect = Rect::from_center_size(
                    Pos2::new(rect.left() + 18.0, rect.center().y),
                    Vec2::splat(16.0),
                );
                draw_quick_icon(ui.painter(), icon_rect, item.icon);
                ui.painter().text(
                    Pos2::new(rect.left() + 34.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    truncate_label(&item.label, 14),
                    FontId::proportional(12.5),
                    TEXT_PRIMARY,
                );
                if resp.clicked() {
                    open_folder = Some(item.path.clone());
                }
            }
        });

        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("RECENT & RECENTLY INSTALLED FILES")
                    .size(10.5)
                    .strong()
                    .color(TEXT_MUTED),
            );
            ui.label(
                RichText::new("(Downloads, Desktop, Documents — sorted by install time)")
                    .size(10.5)
                    .color(TEXT_MUTED),
            );
        });
        ui.add_space(6.0);

        if app.recent_items.is_empty() {
            ui.label(
                RichText::new("Scanning recent files… Click 'Sync Explorer & Refresh' to update.")
                    .size(12.0)
                    .color(TEXT_MUTED),
            );
        } else {
            let now = std::time::SystemTime::now();
            let row_w = ui.available_width().max(320.0);
            for entry in &app.recent_items {
                let ext = entry
                    .path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                let is_installer = matches!(ext.as_str(), "exe" | "msi" | "msix" | "appx" | "appxbundle");
                let ts = entry.created.or(entry.modified);
                let is_new = ts
                    .and_then(|t| now.duration_since(t).ok())
                    .map(|d| d.as_secs() < 86_400)
                    .unwrap_or(false);

                let (row_rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, 32.0), Sense::click());
                let row_bg = if resp.hovered() { BG_HOVER } else { BG_ELEVATED };
                ui.painter().rect_filled(row_rect, CornerRadius::same(6), row_bg);

                // Left file icon (real cached Windows shell icon!)
                let icon_rect = Rect::from_center_size(
                    Pos2::new(row_rect.left() + 18.0, row_rect.center().y),
                    Vec2::splat(16.0),
                );
                draw_entry_icon_cached(ui, &mut app.sys_icons, icon_rect, entry);

                // Right-side fixed metadata + action buttons
                let mut child = ui.new_child(
                    egui::UiBuilder::new().max_rect(Rect::from_min_max(
                        Pos2::new(row_rect.left() + 34.0, row_rect.top()),
                        Pos2::new(row_rect.right() - 8.0, row_rect.bottom()),
                    )),
                );
                let max_name_chars = ((row_w - 360.0) / 7.0).clamp(16.0, 52.0) as usize;
                child.horizontal_centered(|ui| {
                    ui.label(
                        RichText::new(truncate_label(&entry.name, max_name_chars))
                            .size(12.5)
                            .color(TEXT_PRIMARY),
                    );
                    if is_new {
                        ui.label(
                            RichText::new("NEW")
                                .size(9.5)
                                .strong()
                                .color(Color32::from_rgb(72, 210, 132)),
                        );
                    }
                    if is_installer {
                        ui.label(
                            RichText::new("INSTALLER")
                                .size(9.5)
                                .strong()
                                .color(ACCENT),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Folder").clicked() {
                            reveal_file = Some(entry.path.clone());
                        }
                        if ui.small_button("Open").clicked() {
                            quicklook_file = Some(entry.path.clone());
                        }
                        ui.label(
                            RichText::new(format_size(entry.size))
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                        if let Some(t) = ts {
                            ui.label(
                                RichText::new(format_time(Some(t)))
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                            );
                        }
                    });
                });

                if resp.double_clicked() {
                    quicklook_file = Some(entry.path.clone());
                } else if resp.clicked() {
                    preview_file = Some(entry.path.clone());
                }
                ui.add_space(3.0);
            }
        }
    });

    if refresh_sync {
        app.worker.request_explorer_quick_access();
        app.worker.request_recent_files();
        app.set_status("Syncing Explorer folders & recent files…", false);
    } else if let Some(dir) = open_folder {
        app.home_view_open = false;
        app.navigate_active(dir);
    } else if let Some(f) = quicklook_file {
        app.preview_path_in_litefiles(f, true);
    } else if let Some(f) = preview_file {
        app.preview_path_in_litefiles(f, false);
    } else if let Some(f) = reveal_file {
        if let Some(parent) = f.parent() {
            app.home_view_open = false;
            app.pending_select_path = Some(f.clone());
            app.navigate_active(parent.to_path_buf());
        }
    }
}

fn render_pane(app: &mut App, ui: &mut egui::Ui, pane_idx: usize) {
    let is_active_pane = app.active_pane == pane_idx;
    let pane_dir = app.panes[pane_idx].tab().path.clone();
    let dragging = app.dragging.clone();
    let pointer_released = ui.input(|i| i.pointer.any_released());
    let copy_key = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
    let can_drop_into_pane = dragging
        .as_ref()
        .map_or(false, |s| s.parent() != Some(pane_dir.as_path()));
    let border_color = if app.dual_pane && is_active_pane { ACCENT } else { BORDER };

    let mut dropped_into: Option<PathBuf> = None;
    let mut drag_started_path: Option<PathBuf> = None;

    let frame_resp = Frame::new()
        .fill(BG_SURFACE)
        .stroke(Stroke::new(if app.dual_pane && is_active_pane { 1.5_f32 } else { 1.0_f32 }, border_color))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(6))
        .show(ui, |ui| {
            // Optional pane header when in dual-pane mode
            if app.dual_pane {
                let path_str = pane_dir.to_string_lossy().into_owned();
                let resp = ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(path_str)
                            .size(11.5)
                            .strong()
                            .color(if is_active_pane { ACCENT } else { TEXT_MUTED }),
                    );
                }).response;
                if resp.clicked() {
                    app.active_pane = pane_idx;
                }
                ui.separator();
            }

            let tab = app.panes[pane_idx].tab();
            if tab.loading {
                ui.centered_and_justified(|ui| {
                    ui.label(RichText::new("Loading folder…").color(TEXT_MUTED).size(13.0));
                });
                return;
            }
            if let Some(err) = &tab.error {
                ui.colored_label(ERR_RED, err);
                return;
            }
            if tab.visible_indices.is_empty() {
                ui.centered_and_justified(|ui| {
                    let msg = if tab.filter.is_empty() { "This folder is empty" } else { "No items match your filter" };
                    ui.label(RichText::new(msg).color(TEXT_MUTED).size(13.0));
                });
                return;
            }

            let mut clicked_idx: Option<usize> = None;
            let mut open_entry: Option<DirEntryItem> = None;
            let mut ctx_action: Option<(&str, DirEntryItem)> = None;

            match app.view_mode {
                ViewMode::Details => {
                    // Column headers (pixel-aligned with rows)
                    let avail_w = ui.available_width();
                    let date_w = 132.0;
                    let type_w = 88.0;
                    let size_w = 78.0;
                    let name_w = (avail_w - date_w - type_w - size_w - 40.0).max(120.0);

                    let (hdr_rect, _) = ui.allocate_exact_size(Vec2::new(avail_w, 22.0), Sense::hover());
                    let hp = ui.painter();
                    let hfont = FontId::proportional(11.5);
                    let mut hx = hdr_rect.left() + 30.0;
                    hp.text(Pos2::new(hx, hdr_rect.center().y), Align2::LEFT_CENTER, "Name", hfont.clone(), TEXT_MUTED);
                    hx += name_w + 6.0;
                    hp.text(Pos2::new(hx, hdr_rect.center().y), Align2::LEFT_CENTER, "Date modified", hfont.clone(), TEXT_MUTED);
                    hx += date_w + 6.0;
                    hp.text(Pos2::new(hx, hdr_rect.center().y), Align2::LEFT_CENTER, "Type", hfont.clone(), TEXT_MUTED);
                    hp.text(Pos2::new(hdr_rect.right() - 8.0, hdr_rect.center().y), Align2::RIGHT_CENTER, "Size", hfont, TEXT_MUTED);
                    ui.separator();

                    let row_h = 26.0;
                    let total_rows = tab.visible_indices.len();
                    ScrollArea::vertical()
                        .id_salt(("pane_scroll", pane_idx))
                        .auto_shrink([false, false])
                        .show_rows(ui, row_h, total_rows, |ui, range| {
                            for row in range {
                                let entry = &tab.entries[tab.visible_indices[row]];
                                let selected = is_active_pane && row == tab.selected;

                                let (rect, resp) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), row_h),
                                    Sense::click_and_drag(),
                                );
                                let drop_hover = entry.is_dir
                                    && resp.hovered()
                                    && dragging.as_ref().map_or(false, |s| s != &entry.path);
                                if ui.is_rect_visible(rect) {
                                    let bg = if drop_hover {
                                        BG_SELECTED
                                    } else if selected {
                                        BG_SELECTED
                                    } else if resp.hovered() {
                                        BG_HOVER
                                    } else {
                                        Color32::TRANSPARENT
                                    };
                                    if bg != Color32::TRANSPARENT {
                                        ui.painter().rect_filled(rect, CornerRadius::same(5), bg);
                                    }
                                    if drop_hover {
                                        ui.painter().rect_stroke(
                                            rect,
                                            CornerRadius::same(5),
                                            Stroke::new(1.5_f32, ACCENT),
                                            StrokeKind::Inside,
                                        );
                                    } else if selected {
                                        ui.painter().rect_stroke(
                                            rect,
                                            CornerRadius::same(5),
                                            Stroke::new(1.0_f32, ACCENT.linear_multiply(0.5)),
                                            StrokeKind::Inside,
                                        );
                                    }

                                    // Native Windows 11 Explorer icon (cached per extension, refined fallback)
                                    let icon_rect = Rect::from_center_size(
                                        Pos2::new(rect.left() + 14.0, rect.center().y),
                                        Vec2::new(16.0, 16.0),
                                    );
                                    draw_entry_icon_cached(ui, &mut app.sys_icons, icon_rect, entry);

                                    let name_color = if entry.is_hidden {
                                        TEXT_MUTED
                                    } else if selected || drop_hover {
                                        Color32::WHITE
                                    } else {
                                        TEXT_PRIMARY
                                    };
                                    let font = FontId::proportional(12.5);
                                    let mut x = rect.left() + 30.0;

                                    let name_clip = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(name_w, row_h));
                                    ui.painter().with_clip_rect(name_clip).text(
                                        Pos2::new(x, rect.center().y),
                                        Align2::LEFT_CENTER,
                                        &entry.name,
                                        font.clone(),
                                        name_color,
                                    );
                                    x += name_w + 6.0;

                                    ui.painter().text(
                                        Pos2::new(x, rect.center().y),
                                        Align2::LEFT_CENTER,
                                        format_time(entry.modified),
                                        FontId::monospace(11.0),
                                        TEXT_MUTED,
                                    );
                                    x += date_w + 6.0;

                                    ui.painter().text(
                                        Pos2::new(x, rect.center().y),
                                        Align2::LEFT_CENTER,
                                        file_type_label(entry),
                                        FontId::proportional(11.5),
                                        TEXT_MUTED,
                                    );

                                    if !entry.is_dir {
                                        ui.painter().text(
                                            Pos2::new(rect.right() - 8.0, rect.center().y),
                                            Align2::RIGHT_CENTER,
                                            format_size(entry.size),
                                            FontId::monospace(11.0),
                                            TEXT_MUTED,
                                        );
                                    }
                                }

                                if resp.drag_started() {
                                    clicked_idx = Some(row);
                                    drag_started_path = Some(entry.path.clone());
                                }
                                if drop_hover && pointer_released {
                                    dropped_into = Some(entry.path.clone());
                                }
                                if resp.clicked() {
                                    clicked_idx = Some(row);
                                }
                                if resp.double_clicked() {
                                    clicked_idx = Some(row);
                                    open_entry = Some(entry.clone());
                                }
                                resp.context_menu(|ui| {
                                    if ui.button("Open").clicked() {
                                        ctx_action = Some(("open", entry.clone()));
                                        ui.close_menu();
                                    }
                                    if ui.button("Quick Look (Space)").clicked() {
                                        ctx_action = Some(("preview", entry.clone()));
                                        ui.close_menu();
                                    }
                                    if !entry.is_dir && ui.button("Convert… (Format Wheel)").clicked() {
                                        ctx_action = Some(("convert", entry.clone()));
                                        ui.close_menu();
                                    }
                                    if ui.button("Open in Terminal").clicked() {
                                        ctx_action = Some(("terminal", entry.clone()));
                                        ui.close_menu();
                                    }
                                    if ui.button("Reveal in Explorer").clicked() {
                                        ctx_action = Some(("reveal", entry.clone()));
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if ui.button("Copy").clicked() {
                                        ctx_action = Some(("copy", entry.clone()));
                                        ui.close_menu();
                                    }
                                    if ui.button("Cut").clicked() {
                                        ctx_action = Some(("cut", entry.clone()));
                                        ui.close_menu();
                                    }
                                    if ui.button("Paste here").clicked() {
                                        ctx_action = Some(("paste", entry.clone()));
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if ui.button("Rename").clicked() {
                                        ctx_action = Some(("rename", entry.clone()));
                                        ui.close_menu();
                                    }
                                    if ui.button("Copy path").clicked() {
                                        ui.ctx().copy_text(entry.path.to_string_lossy().into_owned());
                                        ui.close_menu();
                                    }
                                    if ui.button("Properties (Alt+Enter)").clicked() {
                                        ctx_action = Some(("properties", entry.clone()));
                                        ui.close_menu();
                                    }
                                    if ui.button(RichText::new("Delete").color(ERR_RED)).clicked() {
                                        ctx_action = Some(("delete", entry.clone()));
                                        ui.close_menu();
                                    }
                                });
                            }
                        });
                }
                ViewMode::Grid => {
                    let card_w = 112.0;
                    let card_h = 92.0;
                    let cols = (ui.available_width() / (card_w + 8.0)).floor().max(1.0) as usize;
                    let total_items = tab.visible_indices.len();
                    let total_rows = (total_items + cols - 1) / cols;

                    ScrollArea::vertical()
                        .id_salt(("grid_scroll", pane_idx))
                        .auto_shrink([false, false])
                        .show_rows(ui, card_h + 8.0, total_rows, |ui, range| {
                            for r in range {
                                ui.horizontal(|ui| {
                                    for c in 0..cols {
                                        let idx = r * cols + c;
                                        if idx >= total_items {
                                            break;
                                        }
                                        let entry = &tab.entries[tab.visible_indices[idx]];
                                        let selected = is_active_pane && idx == tab.selected;
                                        let (rect, resp) = ui.allocate_exact_size(
                                            Vec2::new(card_w, card_h),
                                            Sense::click_and_drag(),
                                        );
                                        let drop_hover = entry.is_dir
                                            && resp.hovered()
                                            && dragging.as_ref().map_or(false, |s| s != &entry.path);
                                        if ui.is_rect_visible(rect) {
                                            let bg = if drop_hover {
                                                BG_SELECTED
                                            } else if selected {
                                                BG_SELECTED
                                            } else if resp.hovered() {
                                                BG_HOVER
                                            } else {
                                                BG_ELEVATED
                                            };
                                            ui.painter().rect_filled(rect, CornerRadius::same(8), bg);
                                            if drop_hover {
                                                ui.painter().rect_stroke(
                                                    rect,
                                                    CornerRadius::same(8),
                                                    Stroke::new(1.5_f32, ACCENT),
                                                    StrokeKind::Inside,
                                                );
                                            }
                                            let icon_rect = Rect::from_center_size(
                                                Pos2::new(rect.center().x, rect.top() + 30.0),
                                                Vec2::new(32.0, 28.0),
                                            );
                                            draw_entry_icon(ui.painter(), icon_rect, entry);
                                            let short_name = truncate_label(&entry.name, 14);
                                            ui.painter().text(
                                                Pos2::new(rect.center().x, rect.bottom() - 22.0),
                                                Align2::CENTER_CENTER,
                                                short_name,
                                                FontId::proportional(11.5),
                                                TEXT_PRIMARY,
                                            );
                                        }
                                        if resp.drag_started() {
                                            clicked_idx = Some(idx);
                                            drag_started_path = Some(entry.path.clone());
                                        }
                                        if drop_hover && pointer_released {
                                            dropped_into = Some(entry.path.clone());
                                        }
                                        if resp.clicked() {
                                            clicked_idx = Some(idx);
                                        }
                                        if resp.double_clicked() {
                                            clicked_idx = Some(idx);
                                            open_entry = Some(entry.clone());
                                        }
                                    }
                                });
                            }
                        });
                }
            }

            if let Some(row) = clicked_idx {
                app.active_pane = pane_idx;
                app.panes[pane_idx].tab_mut().selected = row;
                app.request_preview_if_enabled();
            }
            if let Some(e) = open_entry {
                app.open_entry(&e);
            }
            if let Some((action, e)) = ctx_action {
                match action {
                    "open" => app.open_entry(&e),
                    "preview" => {
                        app.quicklook_open = true;
                        app.request_preview_if_enabled();
                    }
                    "convert" => {
                        let center = ui.input(|i| i.pointer.hover_pos()).unwrap_or_else(|| ui.ctx().screen_rect().center());
                        app.open_convert_wheel(vec![e.path], center);
                    }
                    "terminal" => {
                        let target_dir = if e.is_dir { e.path } else { app.active_tab().path.clone() };
                        crate::win_shell::open_in_terminal(&target_dir);
                    }
                    "reveal" => crate::win_shell::reveal_in_explorer(&e.path),
                    "properties" => app.open_properties_for(&e),
                    "copy" => app.yank_path(e.path, ClipboardMode::Copy),
                    "cut" => app.yank_path(e.path, ClipboardMode::Cut),
                    "paste" => app.paste_clipboard(),
                    "rename" => {
                        app.input = Some(InputModal {
                            kind: InputKind::Rename { target: e.path },
                            title: "Rename".to_string(),
                            prompt: "New name:".to_string(),
                            value: e.name,
                            focus_requested: true,
                        });
                    }
                    "delete" => {
                        app.confirm = Some(ConfirmModal {
                            title: "Confirm Delete".to_string(),
                            message: format!("Permanently delete '{}'?", e.name),
                            delete_target: e.path,
                        });
                    }
                    _ => {}
                }
            }
        });

    let pane_rect = frame_resp.response.rect;
    let pane_hovered = ui.input(|i| i.pointer.hover_pos().map_or(false, |p| pane_rect.contains(p)));
    if can_drop_into_pane && pane_hovered && dropped_into.is_none() {
        ui.painter().rect_stroke(
            pane_rect,
            CornerRadius::same(8),
            Stroke::new(2.0_f32, ACCENT),
            StrokeKind::Inside,
        );
    }

    if let Some(p) = drag_started_path {
        app.dragging = Some(p);
    }
    if let Some(src) = dragging {
        if let Some(dst) = dropped_into {
            app.drop_item_into(src, dst, copy_key);
            app.dragging = None;
        } else if can_drop_into_pane && pointer_released && pane_hovered {
            app.drop_item_into(src, pane_dir, copy_key);
            app.dragging = None;
        }
    }
}

fn draw_entry_icon_cached(
    ui: &egui::Ui,
    cache: &mut std::collections::HashMap<String, Option<egui::TextureHandle>>,
    rect: Rect,
    entry: &DirEntryItem,
) {
    let key = if entry.is_dir {
        "__dir__".to_string()
    } else {
        entry
            .path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default()
    };

    if !cache.contains_key(&key) {
        let tex = crate::win_shell::get_system_icon(&key, entry.is_dir).map(|(w, h, rgba)| {
            let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
            ui.ctx()
                .load_texture(format!("sys_icon_{key}"), img, egui::TextureOptions::LINEAR)
        });
        cache.insert(key.clone(), tex);
    }

    if let Some(Some(tex)) = cache.get(&key) {
        let tint = if entry.is_hidden {
            Color32::from_white_alpha(150)
        } else {
            Color32::WHITE
        };
        ui.painter().image(
            tex.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            tint,
        );
    } else {
        draw_entry_icon(ui.painter(), rect, entry);
    }
}

fn draw_entry_icon(painter: &Painter, rect: Rect, entry: &DirEntryItem) {
    let alpha = if entry.is_hidden { 0.55 } else { 1.0 };
    if entry.is_dir {
        let back = Color32::from_rgb(217, 155, 42).linear_multiply(alpha);
        let front = FOLDER_GOLD.linear_multiply(alpha);
        let sheen = Color32::from_rgb(254, 232, 160).linear_multiply(0.55 * alpha);
        let tab = Rect::from_min_max(
            rect.min,
            Pos2::new(rect.left() + rect.width() * 0.48, rect.top() + rect.height() * 0.42),
        );
        let back_body = Rect::from_min_max(
            Pos2::new(rect.left(), rect.top() + rect.height() * 0.16),
            rect.max,
        );
        let front_body = Rect::from_min_max(
            Pos2::new(rect.left(), rect.top() + rect.height() * 0.30),
            rect.max,
        );
        painter.rect_filled(tab, CornerRadius::same(2), back);
        painter.rect_filled(back_body, CornerRadius::same(2), back);
        painter.rect_filled(front_body, CornerRadius::same(2), front);
        painter.line_segment(
            [
                Pos2::new(front_body.left() + 1.5, front_body.top() + 0.8),
                Pos2::new(front_body.right() - 1.5, front_body.top() + 0.8),
            ],
            Stroke::new(1.0_f32, sheen),
        );
        return;
    }

    let ext = entry
        .path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let (badge, color) = if entry.is_symlink {
        ("L", LINK_PURPLE)
    } else {
        match ext.as_str() {
            "pdf" => ("P", Color32::from_rgb(239, 68, 68)),
            "doc" | "docx" => ("W", Color32::from_rgb(59, 130, 246)),
            "xls" | "xlsx" | "csv" => ("X", Color32::from_rgb(34, 197, 94)),
            "ppt" | "pptx" => ("S", Color32::from_rgb(249, 115, 22)),
            "exe" | "msi" | "bat" | "cmd" | "ps1" => ("E", Color32::from_rgb(56, 189, 248)),
            "zip" | "7z" | "rar" | "tar" | "gz" | "zst" => ("Z", Color32::from_rgb(234, 179, 8)),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" => ("I", Color32::from_rgb(20, 184, 166)),
            "mp4" | "mkv" | "mov" | "avi" | "webm" => ("V", Color32::from_rgb(168, 85, 247)),
            "mp3" | "wav" | "flac" | "ogg" | "m4a" => ("A", Color32::from_rgb(236, 72, 153)),
            "rs" | "py" | "js" | "ts" | "c" | "cpp" | "go" | "java" | "json" | "toml" | "yaml" | "html" | "css" => ("C", CODE_BLUE),
            "txt" | "md" | "log" | "rtf" => ("T", Color32::from_rgb(148, 163, 184)),
            _ => ("", TEXT_MUTED),
        }
    };

    let doc = Rect::from_min_max(
        Pos2::new(rect.left() + rect.width() * 0.06, rect.top() - 0.5),
        Pos2::new(rect.right() - rect.width() * 0.06, rect.bottom() + 0.5),
    );
    let body_col = Color32::from_rgb(44, 48, 58).linear_multiply(alpha);
    painter.rect_filled(doc, CornerRadius::same(2), body_col);
    painter.rect_stroke(doc, CornerRadius::same(2), Stroke::new(1.1_f32, color.linear_multiply(alpha)), StrokeKind::Inside);

    // Top color accent strip for instant visual recognition
    let strip = Rect::from_min_max(
        Pos2::new(doc.left(), doc.top()),
        Pos2::new(doc.right(), doc.top() + 3.0),
    );
    painter.rect_filled(strip, CornerRadius::same(1), color.linear_multiply(alpha));

    if !badge.is_empty() && doc.height() >= 12.0 {
        painter.text(
            Pos2::new(doc.center().x, doc.center().y + 1.5),
            Align2::CENTER_CENTER,
            badge,
            FontId::proportional((doc.height() * 0.55).clamp(7.5, 13.0)),
            color.linear_multiply(alpha),
        );
    }
}

fn render_preview(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("DirectLook Preview").strong().size(13.0).color(ACCENT));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.small_button("×").clicked() {
                app.preview.enabled = false;
            }
        });
    });
    ui.separator();

    if app.preview.loading {
        ui.label(RichText::new("Loading preview…").color(TEXT_MUTED));
        return;
    }
    let Some(data) = &app.preview.data else {
        ui.label(RichText::new("Select any file or folder to preview").color(TEXT_MUTED));
        return;
    };

    let name = data
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| data.path.to_string_lossy().into_owned());
    ui.label(RichText::new(name).strong().size(14.0));
    ui.label(
        RichText::new(format!(
            "{}  •  {}  •  {}",
            format_mode(data.mode, data.is_dir, data.is_symlink),
            format_size(data.size),
            format_time(data.modified)
        ))
        .size(11.0)
        .color(TEXT_MUTED),
    );

    let mut open_err: Option<String> = None;
    if !data.is_dir {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button("Open in default app").clicked() {
                if let Err(e) = open_with_system(&data.path) {
                    open_err = Some(e);
                }
            }
            if ui.button("Quick Look").on_hover_text("Open larger preview (Shift+Space)").clicked() {
                app.quicklook_open = true;
            }
        });
    }
    if let Some(e) = open_err {
        app.set_status(e, true);
        return;
    }

    ui.add_space(6.0);
    ui.separator();

    // Clone path for image texture cache key
    let data_path = data.path.clone();
    let kind_ref = &data.kind;

    match kind_ref {
        PreviewKind::Image { orig_w, orig_h, thumb_w, thumb_h, rgba } => {
            ui.label(
                RichText::new(format!("Image  •  {orig_w} × {orig_h} px"))
                    .size(11.5)
                    .color(DOC_GREEN),
            );
            ui.add_space(6.0);
            draw_cached_preview_image(ui, &mut app.preview.texture, &data_path, *thumb_w, *thumb_h, rgba, &mut app.quicklook_open);
        }
        PreviewKind::ShellPreview { thumb_w, thumb_h, rgba, label, details } => {
            ui.label(RichText::new(label).size(11.5).color(ACCENT));
            for d in details {
                ui.label(RichText::new(d).size(11.0).color(TEXT_MUTED));
            }
            ui.add_space(6.0);
            draw_cached_preview_image(ui, &mut app.preview.texture, &data_path, *thumb_w, *thumb_h, rgba, &mut app.quicklook_open);
        }
        PreviewKind::Pdf { version, approx_pages, thumb } => {
            if let Some((tw, th, rgba)) = thumb {
                draw_cached_preview_image(ui, &mut app.preview.texture, &data_path, *tw, *th, rgba, &mut app.quicklook_open);
                ui.add_space(6.0);
            } else if app.preview.pdf_loading {
                ui.label(RichText::new("Rendering page 1…").size(11.5).color(ACCENT));
                ui.add_space(4.0);
            } else if let Some(err) = app.preview.pdf_error.clone() {
                ui.colored_label(ERR_RED, format!("Preview error: {err}"));
                if ui.small_button("Retry").clicked() {
                    app.request_pdf_page(0);
                    return;
                }
                ui.add_space(4.0);
            }
            Frame::new()
                .fill(BG_ELEVATED)
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.label(RichText::new("PDF Document").strong().size(13.0).color(MEDIA_CORAL));
                    ui.add_space(2.0);
                    let pages_display = if app.preview.pdf_total_pages > 0 {
                        app.preview.pdf_total_pages
                    } else {
                        *approx_pages
                    };
                    if version == "rendered" {
                        ui.label(format!("Size: {}  •  {pages_display} pages", format_size(data.size)));
                    } else {
                        ui.label(format!("Version: {version}  •  Size: {}", format_size(data.size)));
                        if pages_display > 0 {
                            ui.label(format!("Estimated pages: ~{pages_display}"));
                        }
                    }
                });
        }
        PreviewKind::ZipArchive { entries, total_count, thumb } => {
            if let Some((tw, th, rgba)) = thumb {
                draw_cached_preview_image(ui, &mut app.preview.texture, &data_path, *tw, *th, rgba, &mut app.quicklook_open);
                ui.add_space(6.0);
            }
            ui.label(
                RichText::new(format!("Archive / Package  •  {total_count} entries"))
                    .size(11.5)
                    .color(FOLDER_GOLD),
            );
            ui.add_space(4.0);
            ScrollArea::vertical().id_salt("zip_preview_scroll").show(ui, |ui| {
                for (entry_name, sz) in entries {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(entry_name)
                                .font(FontId::monospace(11.0))
                                .color(TEXT_PRIMARY),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format_size(*sz))
                                    .font(FontId::monospace(10.5))
                                    .color(TEXT_MUTED),
                            );
                        });
                    });
                }
                if *total_count > entries.len() {
                    ui.label(
                        RichText::new(format!("… and {} more entries", total_count - entries.len()))
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                }
            });
        }
        PreviewKind::Directory { entries, total_count, truncated } => {
            ui.label(
                RichText::new(format!("Folder  •  {total_count} items"))
                    .size(11.5)
                    .color(FOLDER_GOLD),
            );
            ui.add_space(4.0);
            ScrollArea::vertical().id_salt("dir_preview_scroll").show(ui, |ui| {
                for entry_name in entries {
                    let color = if entry_name.ends_with('/') { FOLDER_GOLD } else { TEXT_PRIMARY };
                    ui.label(RichText::new(entry_name).size(12.0).color(color));
                }
                if *truncated {
                    ui.label(
                        RichText::new(format!("… and {} more items", total_count - entries.len()))
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                }
            });
        }
        PreviewKind::Text { lines, truncated } => {
            if *truncated {
                ui.label(RichText::new("Showing first 64 KB").size(11.0).color(FOLDER_GOLD));
            }
            ScrollArea::both().id_salt("text_preview_scroll").show(ui, |ui| {
                let text = lines.join("\n");
                ui.add(
                    egui::Label::new(
                        RichText::new(text).font(FontId::monospace(11.5)).color(TEXT_PRIMARY),
                    )
                    .wrap_mode(egui::TextWrapMode::Extend),
                );
            });
        }
        PreviewKind::BinaryHex { magic_desc, hex_lines } => {
            ui.label(
                RichText::new(format!("{magic_desc}  •  Hex Preview (first 512 bytes)"))
                    .size(11.5)
                    .color(CODE_BLUE),
            );
            ui.add_space(4.0);
            ScrollArea::both().id_salt("hex_preview_scroll").show(ui, |ui| {
                let text = hex_lines.join("\n");
                ui.add(
                    egui::Label::new(
                        RichText::new(text).font(FontId::monospace(10.5)).color(TEXT_MUTED),
                    )
                    .wrap_mode(egui::TextWrapMode::Extend),
                );
            });
        }
        PreviewKind::Document { label, lines, thumb } => {
            ui.label(RichText::new(label).size(11.5).strong().color(CODE_BLUE));
            ui.add_space(4.0);
            if let Some((tw, th, rgba)) = thumb {
                draw_cached_preview_image(
                    ui,
                    &mut app.preview.texture,
                    &data_path,
                    *tw,
                    *th,
                    rgba,
                    &mut app.quicklook_open,
                );
                ui.add_space(6.0);
                ui.separator();
            }
            ScrollArea::vertical().id_salt("doc_preview_scroll").show(ui, |ui| {
                for line in lines {
                    let color = if line.starts_with("--- Slide ") {
                        ACCENT
                    } else {
                        TEXT_PRIMARY
                    };
                    ui.label(RichText::new(line).size(12.0).color(color));
                }
            });
        }
        PreviewKind::Table { label, headers, rows, sheets, truncated, thumb: _ } => {
            ui.label(RichText::new(label).size(11.5).strong().color(DOC_GREEN));
            ui.add_space(4.0);
            render_excel_grid(ui, "directlook_excel", headers, rows, sheets, *truncated, 6, 16, 220.0);
        }
        PreviewKind::Error(err) => {
            ui.colored_label(ERR_RED, err);
        }
    }
}

fn render_status_bar(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal_centered(|ui| {
        if let Some((msg, _, is_err)) = &app.status {
            ui.label(RichText::new(msg).size(11.5).color(if *is_err { ERR_RED } else { DOC_GREEN }));
        } else {
            let tab = app.active_tab();
            ui.label(
                RichText::new(format!("{} items", tab.visible_indices.len()))
                    .size(11.5)
                    .color(TEXT_PRIMARY),
            );
            if let Some(e) = tab.selected_entry() {
                ui.separator();
                ui.label(
                    RichText::new(format!("{}  {}", format_mode(e.mode, e.is_dir, e.is_symlink), format_size(e.size)))
                        .size(11.5)
                        .color(TEXT_MUTED),
                );
            }
            if let Some(ms) = tab.last_load_ms {
                ui.separator();
                ui.label(RichText::new(format!("{ms} ms")).size(11.5).color(TEXT_MUTED));
            }
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !app.undo_stack.is_empty() && ui.small_button("Undo (Ctrl+Z)").clicked() {
                app.undo_last();
            }
            if let Some(clip) = &app.clipboard {
                let kind = match clip.mode {
                    ClipboardMode::Copy => "COPY",
                    ClipboardMode::Cut => "CUT",
                };
                ui.label(
                    RichText::new(format!(
                        "{kind}: {}",
                        clip.path.file_name().unwrap_or_default().to_string_lossy()
                    ))
                    .size(11.0)
                    .color(FOLDER_GOLD),
                );
            }
        });
    });
}

fn render_palette_modal(app: &mut App, ctx: &egui::Context) {
    if !app.palette_open {
        return;
    }
    let mut exec_id: Option<&'static str> = None;
    egui::Window::new("Command Palette")
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 72.0))
        .fixed_size(Vec2::new(420.0, 320.0))
        .show(ctx, |ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut app.palette_query)
                    .hint_text("Type a command…")
                    .desired_width(f32::INFINITY),
            );
            if app.palette_focus {
                resp.request_focus();
                app.palette_focus = false;
            }
            ui.separator();
            let q = app.palette_query.trim().to_ascii_lowercase();
            ScrollArea::vertical().show(ui, |ui| {
                for cmd in PALETTE_COMMANDS {
                    if !q.is_empty()
                        && !cmd.label.to_ascii_lowercase().contains(&q)
                        && !cmd.id.to_ascii_lowercase().contains(&q)
                    {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        if ui.button(cmd.label).clicked() {
                            exec_id = Some(cmd.id);
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(cmd.shortcut).size(11.0).color(TEXT_MUTED));
                        });
                    });
                }
            });
        });
    if let Some(id) = exec_id {
        app.palette_open = false;
        app.execute_command(id);
    }
}

fn render_search_modal(app: &mut App, ctx: &egui::Context) {
    if !app.search.active {
        return;
    }
    let mut jump_to: Option<PathBuf> = None;
    let mut close = false;
    let title = if app.search.loading {
        format!("Searching '{}'…", app.search.query)
    } else {
        let cap = if app.search.capped { "+" } else { "" };
        format!(
            "Search '{}' — {}{} matches ({} ms)",
            app.search.query,
            app.search.results.len(),
            cap,
            app.search.elapsed_ms.unwrap_or(0)
        )
    };
    egui::Window::new(title)
        .collapsible(false)
        .resizable(true)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .default_size(Vec2::new(620.0, 420.0))
        .show(ctx, |ui| {
            ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                if app.search.results.is_empty() && !app.search.loading {
                    ui.label(RichText::new("No matches found").color(TEXT_MUTED));
                }
                for path in &app.search.results {
                    let rel = path.strip_prefix(&app.search.root).unwrap_or(path);
                    if ui.selectable_label(false, rel.to_string_lossy()).clicked() {
                        jump_to = Some(path.clone());
                    }
                }
            });
            ui.separator();
            if ui.button("Close").clicked() {
                close = true;
            }
        });
    if let Some(target) = jump_to {
        app.search.active = false;
        if target.is_dir() {
            app.navigate_active(target);
        } else if let Some(parent) = target.parent() {
            app.navigate_active(parent.to_path_buf());
        }
    } else if close {
        app.search.active = false;
    }
}

fn render_input_modal(app: &mut App, ctx: &egui::Context) {
    let Some(mut modal) = app.input.take() else {
        return;
    };
    let mut submit = false;
    let mut cancel = false;
    egui::Window::new(&modal.title)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(360.0, 120.0))
        .show(ctx, |ui| {
            ui.label(&modal.prompt);
            let resp = ui.add(egui::TextEdit::singleline(&mut modal.value).desired_width(f32::INFINITY));
            if modal.focus_requested {
                resp.request_focus();
                modal.focus_requested = false;
            }
            if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                submit = true;
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    submit = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
    if submit {
        app.input = Some(modal);
        app.submit_input();
    } else if !cancel {
        app.input = Some(modal);
    }
}

fn render_confirm_modal(app: &mut App, ctx: &egui::Context) {
    let Some(confirm) = app.confirm.clone() else {
        return;
    };
    let mut confirmed = false;
    let mut cancel = false;
    egui::Window::new(&confirm.title)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(340.0, 110.0))
        .show(ctx, |ui| {
            ui.label(&confirm.message);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Delete").color(ERR_RED)).clicked() {
                    confirmed = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
    if confirmed {
        app.confirm = None;
        app.delete_confirmed(&confirm.delete_target);
    } else if cancel {
        app.confirm = None;
    }
}

fn draw_cached_preview_image(
    ui: &mut egui::Ui,
    cache: &mut Option<(PathBuf, egui::TextureHandle)>,
    path: &PathBuf,
    thumb_w: usize,
    thumb_h: usize,
    rgba: &[u8],
    quicklook_open: &mut bool,
) {
    let needs_upload = cache.as_ref().map(|(p, _)| p != path).unwrap_or(true);
    if needs_upload {
        let color_image = egui::ColorImage::from_rgba_unmultiplied([thumb_w, thumb_h], rgba);
        let tex = ui.ctx().load_texture("preview_img", color_image, egui::TextureOptions::LINEAR);
        *cache = Some((path.clone(), tex));
    }
    if let Some((_, tex)) = cache {
        let avail_w = ui.available_width().max(80.0);
        let scale = (avail_w / (thumb_w as f32)).min(1.0);
        let draw_size = Vec2::new((thumb_w as f32) * scale, (thumb_h as f32) * scale);
        let resp = ui.add(egui::Image::new((tex.id(), draw_size)).sense(Sense::click()));
        if resp.on_hover_text("Click to open larger Quick Look").clicked() {
            *quicklook_open = true;
        }
    }
}

fn render_quicklook_modal(app: &mut App, ctx: &egui::Context) {
    if !app.quicklook_open {
        return;
    }
    let Some(data) = &app.preview.data else {
        if !app.preview.loading && !app.preview.pdf_loading {
            app.quicklook_open = false;
        }
        return;
    };
    let name = data
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| data.path.to_string_lossy().into_owned());
    let mut close = false;
    let mut open_path: Option<PathBuf> = None;
    let mut req_pdf_page: Option<usize> = None;
    let mut nav_delta: isize = 0;
    let pdf_page = app.preview.pdf_page;
    let pdf_total = app.preview.pdf_total_pages;
    let pdf_loading = app.preview.pdf_loading;

    let pdf_error = app.preview.pdf_error.clone();
    let title = if matches!(&data.kind, PreviewKind::Pdf { .. }) && pdf_total > 0 {
        format!("{} / {} : {}", pdf_page + 1, pdf_total, name)
    } else {
        format!("Quick Look — {name}")
    };

    let vp_id = egui::ViewportId::from_hash_of("litefiles_quicklook");
    let builder = egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size([900.0, 620.0])
        .with_min_inner_size([520.0, 380.0])
        .with_icon(crate::icon::app_icon());

    ctx.show_viewport_immediate(vp_id, builder, |vp_ctx, _class| {
        if vp_ctx.input(|i| i.viewport().close_requested() || i.key_pressed(Key::Escape) || i.key_pressed(Key::Space)) {
            close = true;
        }
        if !data.is_dir && vp_ctx.input(|i| i.key_pressed(Key::Enter)) {
            open_path = Some(data.path.clone());
            close = true;
        }
        if vp_ctx.input(|i| i.key_pressed(Key::ArrowDown)) {
            nav_delta = 1;
        } else if vp_ctx.input(|i| i.key_pressed(Key::ArrowUp)) {
            nav_delta = -1;
        }
        if matches!(&data.kind, PreviewKind::Pdf { .. }) && pdf_total > 1 {
            if vp_ctx.input(|i| i.key_pressed(Key::ArrowRight)) && pdf_page + 1 < pdf_total {
                req_pdf_page = Some(pdf_page + 1);
            }
            if vp_ctx.input(|i| i.key_pressed(Key::ArrowLeft)) && pdf_page > 0 {
                req_pdf_page = Some(pdf_page - 1);
            }
            if vp_ctx.input(|i| i.key_pressed(Key::Home)) && pdf_page != 0 {
                req_pdf_page = Some(0);
            }
            if vp_ctx.input(|i| i.key_pressed(Key::End)) && pdf_page + 1 != pdf_total {
                req_pdf_page = Some(pdf_total - 1);
            }
        }

        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG_WINDOW).inner_margin(Margin::same(10)))
            .show(vp_ctx, |ui| {
                let win_size = vp_ctx.screen_rect().size();
                let win_w = (win_size.x - 20.0).max(320.0);
                let win_h = (win_size.y - 20.0).max(260.0);

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "{}  •  {}",
                            format_size(data.size),
                            format_time(data.modified)
                        ))
                        .size(11.5)
                        .color(TEXT_MUTED),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Close (Esc)").clicked() {
                            close = true;
                        }
                        if !data.is_dir && ui.button("Open in default app").clicked() {
                            open_path = Some(data.path.clone());
                        }
                    });
                });

                let is_pdf_bar = matches!(&data.kind, PreviewKind::Pdf { .. }) && pdf_total > 0;
                if !is_pdf_bar && pdf_loading {
                    ui.label(
                        RichText::new("Rendering full slide / page preview…")
                            .size(11.5)
                            .color(ACCENT),
                    );
                } else if !is_pdf_bar {
                    if let Some(err) = &pdf_error {
                        ui.label(RichText::new(err).size(11.0).color(FOLDER_GOLD));
                    }
                }
                if is_pdf_bar {
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.add_enabled(pdf_page > 0, egui::Button::new("◀ Prev")).clicked() {
                            req_pdf_page = Some(pdf_page - 1);
                        }
                        ui.label(
                            RichText::new(format!("Page {} / {}", pdf_page + 1, pdf_total))
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        if ui.add_enabled(pdf_page + 1 < pdf_total, egui::Button::new("Next ▶")).clicked() {
                            req_pdf_page = Some(pdf_page + 1);
                        }
                        if pdf_total > 1 {
                            let mut p_one = pdf_page + 1;
                            let slider = egui::Slider::new(&mut p_one, 1..=pdf_total).show_value(false);
                            if ui.add(slider).changed() && p_one - 1 != pdf_page {
                                req_pdf_page = Some(p_one - 1);
                            }
                        }
                        if pdf_loading {
                            ui.label(RichText::new("Rendering…").size(11.0).color(ACCENT));
                        }
                    });
                }
                ui.separator();

                let header_used = if is_pdf_bar { 88.0 } else { 52.0 };
                let body_h = (win_h - header_used).max(200.0);
                let data_path = data.path.clone();

                if let PreviewKind::Pdf { version: _, approx_pages: _, thumb } = &data.kind {
                    let strip_w = if pdf_total > 1 { 108.0 } else { 0.0 };
                    let canvas_w = (win_w - strip_w - 18.0).max(220.0);

                    ui.horizontal(|ui| {
                        if pdf_total > 1 {
                            ui.allocate_ui_with_layout(
                                Vec2::new(strip_w, body_h),
                                Layout::top_down(Align::Center),
                                |ui| {
                                    Frame::new()
                                        .fill(BG_SURFACE)
                                        .stroke(Stroke::new(1.0_f32, BORDER))
                                        .corner_radius(CornerRadius::same(6))
                                        .inner_margin(Margin::same(5))
                                        .show(ui, |ui| {
                                            ScrollArea::vertical()
                                                .id_salt("pdf_page_strip_vp")
                                                .max_height(body_h - 12.0)
                                                .auto_shrink([true, false])
                                                .show(ui, |ui| {
                                                    for idx in 0..pdf_total {
                                                        let active = idx == pdf_page;
                                                        let card_col = if active { BG_SELECTED } else { BG_ELEVATED };
                                                        let stroke_col = if active { ACCENT } else { BORDER };
                                                        let (rect, resp) = ui.allocate_exact_size(
                                                            Vec2::new(78.0, 50.0),
                                                            Sense::click(),
                                                        );
                                                        ui.painter().rect_filled(rect, CornerRadius::same(4), card_col);
                                                        ui.painter().rect_stroke(
                                                            rect,
                                                            CornerRadius::same(4),
                                                            Stroke::new(if active { 2.0_f32 } else { 1.0_f32 }, stroke_col),
                                                            StrokeKind::Inside,
                                                        );
                                                        let sheet = Rect::from_center_size(
                                                            Pos2::new(rect.center().x, rect.center().y - 5.0),
                                                            Vec2::new(22.0, 26.0),
                                                        );
                                                        ui.painter().rect_filled(
                                                            sheet,
                                                            CornerRadius::same(2),
                                                            Color32::from_rgb(235, 238, 242),
                                                        );
                                                        ui.painter().text(
                                                            Pos2::new(rect.center().x, rect.bottom() - 8.0),
                                                            Align2::CENTER_CENTER,
                                                            format!("Page {}", idx + 1),
                                                            FontId::proportional(9.5),
                                                            if active { Color32::WHITE } else { TEXT_MUTED },
                                                        );
                                                        if resp.clicked() && idx != pdf_page {
                                                            req_pdf_page = Some(idx);
                                                        }
                                                        ui.add_space(4.0);
                                                    }
                                                });
                                        });
                                },
                            );
                            ui.add_space(8.0);
                        }

                        ui.allocate_ui_with_layout(
                            Vec2::new(canvas_w, body_h),
                            Layout::top_down(Align::Center),
                            |ui| {
                                ScrollArea::both()
                                    .id_salt("pdf_canvas_scroll_vp")
                                    .max_width(canvas_w)
                                    .max_height(body_h)
                                    .show(ui, |ui| {
                                        if let Some((tw, th, rgba)) = thumb {
                                            let needs_upload = app
                                                .preview
                                                .pdf_texture
                                                .as_ref()
                                                .map(|(p, pg, _)| p != &data_path || *pg != pdf_page)
                                                .unwrap_or(true);
                                            if needs_upload {
                                                let img = egui::ColorImage::from_rgba_unmultiplied([*tw, *th], rgba);
                                                let tex = vp_ctx.load_texture("pdf_page_tex_vp", img, egui::TextureOptions::LINEAR);
                                                app.preview.pdf_texture = Some((data_path.clone(), pdf_page, tex));
                                            }
                                            if let Some((_, _, tex)) = &app.preview.pdf_texture {
                                                let fit_w = (canvas_w - 16.0).max(160.0);
                                                let fit_h = (body_h - 12.0).max(160.0);
                                                let scale = (fit_w / *tw as f32).min(fit_h / *th as f32).min(1.8).max(0.2);
                                                let draw_sz = Vec2::new(*tw as f32 * scale, *th as f32 * scale);
                                                ui.image((tex.id(), draw_sz));
                                            }
                                        } else if pdf_loading {
                                            ui.add_space(60.0);
                                            ui.label(RichText::new("Rendering PDF page…").size(14.0).color(ACCENT));
                                        } else if let Some(err) = &pdf_error {
                                            ui.add_space(40.0);
                                            ui.colored_label(ERR_RED, format!("Could not render PDF page: {err}"));
                                            ui.add_space(8.0);
                                            if ui.button("Retry").clicked() {
                                                req_pdf_page = Some(pdf_page);
                                            }
                                        } else {
                                            req_pdf_page = Some(0);
                                            ui.add_space(60.0);
                                            ui.label(RichText::new("Rendering PDF page…").size(14.0).color(ACCENT));
                                        }
                                    });
                            },
                        );
                    });
                } else {
                    ScrollArea::both()
                        .id_salt("quicklook_scroll_vp")
                        .max_width(win_w)
                        .max_height(body_h)
                        .show(ui, |ui| {
                            match &data.kind {
                                PreviewKind::Image { thumb_w, thumb_h, rgba, .. }
                                | PreviewKind::ShellPreview { thumb_w, thumb_h, rgba, .. } => {
                                    let needs_upload = app.preview.texture.as_ref().map(|(p, _)| p != &data_path).unwrap_or(true);
                                    if needs_upload {
                                        let img = egui::ColorImage::from_rgba_unmultiplied([*thumb_w, *thumb_h], rgba);
                                        let tex = vp_ctx.load_texture("preview_img_vp", img, egui::TextureOptions::LINEAR);
                                        app.preview.texture = Some((data_path, tex));
                                    }
                                    if let Some((_, tex)) = &app.preview.texture {
                                        let fit_w = (win_w - 24.0).max(160.0);
                                        let fit_h = (body_h - 12.0).max(160.0);
                                        let scale = (fit_w / *thumb_w as f32).min(fit_h / *thumb_h as f32).min(2.0).max(0.2);
                                        ui.image((tex.id(), Vec2::new(*thumb_w as f32 * scale, *thumb_h as f32 * scale)));
                                    }
                                }
                                PreviewKind::Text { lines, .. } => {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(lines.join("\n"))
                                                .font(FontId::monospace(12.5))
                                                .color(TEXT_PRIMARY),
                                        )
                                        .wrap_mode(egui::TextWrapMode::Extend),
                                    );
                                }
                                PreviewKind::BinaryHex { magic_desc, hex_lines } => {
                                    ui.label(RichText::new(magic_desc).color(ACCENT));
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(hex_lines.join("\n"))
                                                .font(FontId::monospace(11.5))
                                                .color(TEXT_MUTED),
                                        )
                                        .wrap_mode(egui::TextWrapMode::Extend),
                                    );
                                }
                                PreviewKind::ZipArchive { entries, total_count, .. } => {
                                    ui.label(RichText::new(format!("Archive — {total_count} entries")).color(FOLDER_GOLD));
                                    for (n, sz) in entries {
                                        ui.label(format!("{n}  ({})", format_size(*sz)));
                                    }
                                }
                                PreviewKind::Directory { entries, total_count, .. } => {
                                    ui.label(RichText::new(format!("Folder — {total_count} items")).color(FOLDER_GOLD));
                                    for n in entries {
                                        ui.label(n);
                                    }
                                }
                                PreviewKind::Document { label, lines, thumb } => {
                                    ui.label(RichText::new(label).size(13.0).strong().color(CODE_BLUE));
                                    ui.add_space(6.0);
                                    if let Some((tw, th, rgba)) = thumb {
                                        let needs_upload = app.preview.texture.as_ref().map(|(p, _)| p != &data_path).unwrap_or(true);
                                        if needs_upload {
                                            let img = egui::ColorImage::from_rgba_unmultiplied([*tw, *th], rgba);
                                            let tex = vp_ctx.load_texture("preview_img_vp", img, egui::TextureOptions::LINEAR);
                                            app.preview.texture = Some((data_path.clone(), tex));
                                        }
                                        if let Some((_, tex)) = &app.preview.texture {
                                            let scale = ((win_w - 40.0) / *tw as f32).min(240.0 / *th as f32).min(1.5).max(0.2);
                                            ui.image((tex.id(), Vec2::new(*tw as f32 * scale, *th as f32 * scale)));
                                        }
                                        ui.add_space(8.0);
                                        ui.separator();
                                    }
                                    for line in lines {
                                        let color = if line.starts_with("--- Slide ") { ACCENT } else { TEXT_PRIMARY };
                                        ui.label(RichText::new(line).size(13.0).color(color));
                                    }
                                }
                                PreviewKind::Table { label, headers, rows, sheets, truncated, thumb: _ } => {
                                    ui.label(RichText::new(label).size(12.5).strong().color(DOC_GREEN));
                                    ui.add_space(6.0);
                                    render_excel_grid(ui, "quicklook_excel", headers, rows, sheets, *truncated, 11, 28, (body_h - 32.0).max(260.0));
                                }
                                PreviewKind::Error(e) => {
                                    ui.colored_label(ERR_RED, e);
                                }
                                PreviewKind::Pdf { .. } => {}
                            }
                        });
                }
            });
    });

    if nav_delta != 0 {
        app.active_tab_mut().move_selection(nav_delta);
        app.request_preview_if_enabled();
        ctx.request_repaint();
    } else if let Some(pg) = req_pdf_page {
        app.request_pdf_page(pg);
        ctx.request_repaint();
    }
    if let Some(p) = open_path {
        if let Err(e) = open_with_system(&p) {
            app.set_status(e, true);
        }
    }
    if close {
        app.quicklook_open = false;
    }
}

fn render_properties_modal(app: &mut App, ctx: &egui::Context) {
    let Some(info) = app.properties.clone() else {
        return;
    };
    let mut close = false;
    egui::Window::new(format!("Properties — {}", info.name))
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(420.0, 260.0))
        .show(ctx, |ui| {
            egui::Grid::new("props_grid")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Name:").color(TEXT_MUTED));
                    ui.label(RichText::new(&info.name).strong());
                    ui.end_row();

                    ui.label(RichText::new("Type:").color(TEXT_MUTED));
                    ui.label(&info.type_label);
                    ui.end_row();

                    ui.label(RichText::new("Location:").color(TEXT_MUTED));
                    ui.label(info.path.display().to_string());
                    ui.end_row();

                    if !info.is_dir {
                        ui.label(RichText::new("Size:").color(TEXT_MUTED));
                        ui.label(format!("{} ({} bytes)", format_size(info.size), info.size));
                        ui.end_row();
                    }

                    ui.label(RichText::new("Created:").color(TEXT_MUTED));
                    ui.label(format_time(info.created));
                    ui.end_row();

                    ui.label(RichText::new("Modified:").color(TEXT_MUTED));
                    ui.label(format_time(info.modified));
                    ui.end_row();

                    ui.label(RichText::new("Accessed:").color(TEXT_MUTED));
                    ui.label(format_time(info.accessed));
                    ui.end_row();

                    ui.label(RichText::new("Attributes:").color(TEXT_MUTED));
                    let perms = format_mode(info.mode, info.is_dir, info.is_symlink);
                    let ro = if info.readonly { " (Read-only)" } else { "" };
                    ui.label(format!("{perms}{ro}"));
                    ui.end_row();
                });

            ui.add_space(10.0);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Copy path").clicked() {
                    ui.ctx().copy_text(info.path.to_string_lossy().into_owned());
                }
                if ui.button("Reveal in Explorer").clicked() {
                    crate::win_shell::reveal_in_explorer(&info.path);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Close (Esc)").clicked() {
                        close = true;
                    }
                });
            });
        });

    if close {
        app.properties = None;
    }
}

fn render_external_drop_overlay(app: &App, ctx: &egui::Context) {
    let screen = ctx.screen_rect();
    let folder = app
        .active_tab()
        .path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| app.active_tab().path.to_string_lossy().into_owned());

    egui::Area::new(egui::Id::new("external_drop_overlay"))
        .order(egui::Order::Foreground)
        .interactable(false)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            ui.painter().rect_filled(
                screen,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(15, 32, 58, 175),
            );
            ui.painter().rect_stroke(
                screen.shrink(10.0),
                CornerRadius::same(12),
                Stroke::new(2.0_f32, ACCENT),
                StrokeKind::Inside,
            );
            let pill_rect = Rect::from_center_size(screen.center(), Vec2::new(360.0, 64.0));
            ui.painter().rect_filled(pill_rect, CornerRadius::same(10), BG_SURFACE);
            ui.painter().rect_stroke(
                pill_rect,
                CornerRadius::same(10),
                Stroke::new(1.5_f32, ACCENT),
                StrokeKind::Inside,
            );
            ui.painter().text(
                pill_rect.center(),
                Align2::CENTER_CENTER,
                format!("Drop files here to copy into {folder}"),
                FontId::proportional(14.5),
                Color32::WHITE,
            );
        });
}

fn render_drag_overlay(app: &App, ctx: &egui::Context) {
    let Some(ref src) = app.dragging else {
        return;
    };
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let copy_key = ctx.input(|i| i.modifiers.ctrl || i.modifiers.command);
    let name = src
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| truncate_label(s, 28))
        .unwrap_or_else(|| "Item".to_string());
    let label = if copy_key {
        format!("Copy: {name}")
    } else {
        format!("Move: {name}")
    };

    egui::Area::new(egui::Id::new("drag_cursor_pill"))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .fixed_pos(pos + Vec2::new(14.0, 14.0))
        .show(ctx, |ui| {
            Frame::new()
                .fill(BG_SELECTED)
                .stroke(Stroke::new(1.0_f32, ACCENT))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.label(RichText::new(label).size(12.0).color(Color32::WHITE).strong());
                });
        });
}

/// Authentic light Excel-style spreadsheet grid matching Screenshot 2:
/// white cells, crisp gray gridlines, A..Z column headers, 1..N row numbers, bottom sheet tabs.
#[allow(clippy::too_many_arguments)]
fn render_excel_grid(
    ui: &mut egui::Ui,
    id_salt: &str,
    _headers: &[String],
    rows: &[Vec<String>],
    sheets: &[String],
    truncated: bool,
    min_cols: usize,
    min_rows: usize,
    max_height: f32,
) {
    let data_cols = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let col_count = data_cols.max(min_cols).min(26);
    let row_count = rows.len().max(min_rows);

    let gutter_w = 34.0;
    let col_w = 88.0;
    let row_h = 21.0;

    let bg_cell = Color32::WHITE;
    let bg_hdr = Color32::from_rgb(240, 242, 245);
    let bg_bar = Color32::from_rgb(233, 236, 239);
    let grid_line = Color32::from_rgb(208, 215, 222);
    let text_dark = Color32::from_rgb(31, 35, 40);
    let text_hdr = Color32::from_rgb(55, 65, 81);
    let excel_green = Color32::from_rgb(16, 124, 65);

    Frame::new()
        .fill(bg_cell)
        .stroke(Stroke::new(1.0_f32, grid_line))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::ZERO)
        .show(ui, |ui| {
            let total_w = gutter_w + (col_count as f32) * col_w;
            let total_h = (row_count as f32 + 1.0) * row_h;

            ScrollArea::both()
                .id_salt((id_salt, "excel_scroll"))
                .max_height((max_height - 28.0).max(160.0))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let (rect, _resp) = ui.allocate_exact_size(
                        Vec2::new(total_w, total_h),
                        Sense::hover(),
                    );
                    let painter = ui.painter_at(rect);
                    let stroke = Stroke::new(1.0_f32, grid_line);
                    let hdr_font = FontId::proportional(11.5);
                    let cell_font = FontId::proportional(11.5);

                    // Header row background & row-number gutter background
                    let top_bar = Rect::from_min_size(rect.min, Vec2::new(total_w, row_h));
                    let left_bar = Rect::from_min_size(rect.min, Vec2::new(gutter_w, total_h));
                    painter.rect_filled(top_bar, CornerRadius::ZERO, bg_hdr);
                    painter.rect_filled(left_bar, CornerRadius::ZERO, bg_hdr);

                    // Column headers: A, B, C, ...
                    for c in 0..col_count {
                        let x = rect.left() + gutter_w + (c as f32) * col_w;
                        let col_label = crate::win_shell::excel_col_name(c);
                        painter.text(
                            Pos2::new(x + col_w * 0.5, rect.top() + row_h * 0.5),
                            Align2::CENTER_CENTER,
                            col_label,
                            hdr_font.clone(),
                            text_hdr,
                        );
                        painter.line_segment(
                            [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
                            stroke,
                        );
                    }
                    // Right border
                    painter.line_segment(
                        [Pos2::new(rect.right(), rect.top()), Pos2::new(rect.right(), rect.bottom())],
                        stroke,
                    );

                    // Horizontal gridlines, row numbers, and cell values
                    for r in 0..row_count {
                        let y = rect.top() + ((r + 1) as f32) * row_h;
                        painter.line_segment(
                            [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
                            stroke,
                        );
                        painter.text(
                            Pos2::new(rect.left() + gutter_w * 0.5, y + row_h * 0.5),
                            Align2::CENTER_CENTER,
                            (r + 1).to_string(),
                            FontId::proportional(10.5),
                            text_hdr,
                        );
                        if let Some(row_vals) = rows.get(r) {
                            for c in 0..col_count {
                                if let Some(val) = row_vals.get(c) {
                                    if val.is_empty() {
                                        continue;
                                    }
                                    let x = rect.left() + gutter_w + (c as f32) * col_w;
                                    let cell_clip = Rect::from_min_size(
                                        Pos2::new(x + 2.0, y),
                                        Vec2::new(col_w - 4.0, row_h),
                                    );
                                    let is_num = val.parse::<f64>().is_ok();
                                    let (pos, align) = if is_num {
                                        (Pos2::new(x + col_w - 5.0, y + row_h * 0.5), Align2::RIGHT_CENTER)
                                    } else {
                                        (Pos2::new(x + 5.0, y + row_h * 0.5), Align2::LEFT_CENTER)
                                    };
                                    painter.with_clip_rect(cell_clip).text(
                                        pos,
                                        align,
                                        val,
                                        cell_font.clone(),
                                        text_dark,
                                    );
                                }
                            }
                        }
                    }
                    // Bottom border of header and final row
                    painter.line_segment(
                        [Pos2::new(rect.left(), rect.top() + row_h), Pos2::new(rect.right(), rect.top() + row_h)],
                        Stroke::new(1.2_f32, Color32::from_rgb(180, 188, 196)),
                    );
                    painter.line_segment(
                        [Pos2::new(rect.left(), rect.bottom()), Pos2::new(rect.right(), rect.bottom())],
                        stroke,
                    );
                });

            // Bottom Excel-style sheet tab bar (Sheet1, Sheet2, ...)
            let (bar_rect, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), 24.0),
                Sense::hover(),
            );
            ui.painter().rect_filled(bar_rect, CornerRadius::ZERO, bg_bar);
            ui.painter().line_segment(
                [bar_rect.left_top(), bar_rect.right_top()],
                Stroke::new(1.0_f32, grid_line),
            );
            let mut tx = bar_rect.left() + 8.0;
            let tab_names: Vec<&str> = if sheets.is_empty() {
                vec!["Sheet1"]
            } else {
                sheets.iter().map(|s| s.as_str()).collect()
            };
            for (idx, name) in tab_names.iter().enumerate() {
                let tw = ((name.chars().count() as f32) * 7.2 + 18.0).max(56.0);
                let tab_rect = Rect::from_min_size(Pos2::new(tx, bar_rect.top()), Vec2::new(tw, bar_rect.height()));
                if idx == 0 {
                    ui.painter().rect_filled(tab_rect, CornerRadius::ZERO, Color32::WHITE);
                    ui.painter().line_segment(
                        [Pos2::new(tab_rect.left() + 4.0, tab_rect.bottom() - 1.5), Pos2::new(tab_rect.right() - 4.0, tab_rect.bottom() - 1.5)],
                        Stroke::new(2.5_f32, excel_green),
                    );
                }
                ui.painter().text(
                    tab_rect.center(),
                    Align2::CENTER_CENTER,
                    *name,
                    FontId::proportional(11.0),
                    if idx == 0 { excel_green } else { text_hdr },
                );
                tx += tw + 2.0;
                if tx + 40.0 > bar_rect.right() {
                    break;
                }
            }
            if truncated {
                ui.painter().text(
                    Pos2::new(bar_rect.right() - 8.0, bar_rect.center().y),
                    Align2::RIGHT_CENTER,
                    "Showing first 80 rows",
                    FontId::proportional(10.0),
                    text_hdr,
                );
            }
        });
}

fn render_settings_modal(app: &mut App, ctx: &egui::Context) {
    if !app.settings_open {
        return;
    }
    let mut close = false;
    let mut changed = false;
    let mut status_msg: Option<(String, bool)> = None;
    let ql_installed = crate::quicklook_win::is_quicklook_startup_installed();

    egui::Window::new("Settings & Plugins")
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fixed_size(Vec2::new(460.0, 480.0))
        .show(ctx, |ui| {
            ScrollArea::vertical().max_height(410.0).show(ui, |ui| {
                // Section 1: System Integration
                ui.label(RichText::new("SYSTEM INTEGRATION").size(10.5).strong().color(ACCENT));
                ui.add_space(4.0);
                Frame::new()
                    .fill(BG_ELEVATED)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(RichText::new("File Explorer Spacebar Quick Look").strong().color(TEXT_PRIMARY));
                                ui.label(
                                    RichText::new(if ql_installed {
                                        "Installed (auto-starts on login, ~0% idle CPU)"
                                    } else {
                                        "Press Space on any selected file in Explorer to preview"
                                    })
                                    .size(11.0)
                                    .color(if ql_installed { DOC_GREEN } else { TEXT_MUTED }),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ql_installed {
                                    if ui.button("Remove").clicked() {
                                        match crate::quicklook_win::uninstall_startup_quicklook() {
                                            Ok(_) => status_msg = Some(("Removed Explorer Quick Look startup entry.".to_string(), false)),
                                            Err(e) => status_msg = Some((format!("Failed: {e}"), true)),
                                        }
                                    }
                                } else if ui.button("Enable").clicked() {
                                    match crate::quicklook_win::install_startup_quicklook() {
                                        Ok(_) => status_msg = Some(("Enabled Explorer Spacebar Quick Look!".to_string(), false)),
                                        Err(e) => status_msg = Some((format!("Failed: {e}"), true)),
                                    }
                                }
                            });
                        });
                    });

                ui.add_space(10.0);
                ui.label(RichText::new("SUPPORTED PREVIEW FORMATS").size(10.5).strong().color(ACCENT));
                ui.add_space(4.0);
                Frame::new()
                    .fill(BG_ELEVATED)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        changed |= ui.checkbox(&mut app.settings.enable_images, "Images (PNG, JPEG, GIF, WebP, BMP, ICO, TIFF, HEIC, SVG, RAW)").changed();
                        changed |= ui.checkbox(&mut app.settings.enable_pdf, "PDF & Paged Slides (multi-page PDF, PPTX, PPT, DOC/DOCX)").changed();
                        changed |= ui.checkbox(&mut app.settings.enable_office, "Office Documents (Excel grid, Word, PowerPoint)").changed();
                        changed |= ui.checkbox(&mut app.settings.enable_spreadsheets, "Spreadsheets (CSV, TSV grid)").changed();
                        changed |= ui.checkbox(&mut app.settings.enable_media, "Video & Audio thumbnails (MP4, MKV, MOV, MP3, FLAC, WAV…)").changed();
                        changed |= ui.checkbox(&mut app.settings.enable_fonts, "Fonts (TTF, OTF, WOFF, WOFF2 info & sample)").changed();
                        changed |= ui.checkbox(&mut app.settings.enable_archives, "Archives (ZIP, JAR, APK, EPUB, CBZ)").changed();
                        changed |= ui.checkbox(&mut app.settings.enable_text, "Text & Code files").changed();
                        changed |= ui.checkbox(&mut app.settings.enable_hex, "Binary / Hex fallback").changed();
                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(4.0);
                        if ui
                            .checkbox(
                                &mut app.settings.start_with_windows,
                                "Start automatically when Windows turns on (minimal background mode)",
                            )
                            .changed()
                        {
                            changed = true;
                            crate::settings::sync_windows_startup(app.settings.start_with_windows);
                        }
                    });

                ui.add_space(10.0);
                ui.label(RichText::new("SYNC & UPDATES").size(10.5).strong().color(ACCENT));
                ui.add_space(4.0);
                Frame::new()
                    .fill(BG_ELEVATED)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("LiteFiles v{}", env!("CARGO_PKG_VERSION")))
                                    .size(12.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            if ui.button("Sync Explorer folders").clicked() {
                                app.worker.request_explorer_quick_access();
                                app.worker.request_recent_files();
                                app.set_status("Syncing Explorer folders & recent files…", false);
                            }
                            if ui.button("Check for updates").clicked() {
                                app.update_status = crate::updater::UpdateStatus::Checking;
                                app.update_rx = Some(crate::updater::spawn_check_updates());
                            }
                        });
                        match &app.update_status {
                            crate::updater::UpdateStatus::Idle => {}
                            crate::updater::UpdateStatus::Checking => {
                                ui.label(RichText::new("Checking GitHub for updates…").size(11.0).color(TEXT_MUTED));
                            }
                            crate::updater::UpdateStatus::UpToDate(msg) => {
                                ui.label(RichText::new(msg).size(11.0).color(Color32::from_rgb(72, 210, 132)));
                            }
                            crate::updater::UpdateStatus::Error(err) => {
                                ui.label(RichText::new(err).size(11.0).color(Color32::from_rgb(242, 118, 96)));
                            }
                            crate::updater::UpdateStatus::Available { label, url } => {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(label).size(11.0).color(ACCENT));
                                    if ui.button("Open download page").clicked() {
                                        crate::updater::open_url(url);
                                    }
                                });
                            }
                        }
                    });

                ui.add_space(10.0);
                ui.label(RichText::new("CUSTOM PLUGINS (.INI HANDLERS)").size(10.5).strong().color(ACCENT));
                ui.add_space(4.0);
                Frame::new()
                    .fill(BG_ELEVATED)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        if app.settings.plugins.is_empty() {
                            ui.label(
                                RichText::new("No custom plugins installed yet. Drop .ini handlers in the plugins folder to extend preview formats.")
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                            );
                        } else {
                            let mut to_save = Vec::new();
                            for plugin in &mut app.settings.plugins {
                                let ext_list = plugin.extensions.join(", ");
                                if ui.checkbox(&mut plugin.enabled, format!("{} ({})", plugin.name, ext_list)).changed() {
                                    to_save.push(plugin.clone());
                                    changed = true;
                                }
                            }
                            for p in to_save {
                                app.settings.save_plugin_enabled(&p);
                            }
                        }
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if ui.button("Open Plugins folder").clicked() {
                                if let Some(dir) = crate::settings::plugins_dir() {
                                    let _ = std::fs::create_dir_all(&dir);
                                    let _ = open_with_system(&dir);
                                }
                            }
                            if ui.button("Reload plugins").clicked() {
                                app.settings.reload_plugins();
                                app.preview.cache.clear();
                                status_msg = Some(("Reloaded plugins.".to_string(), false));
                            }
                        });
                    });

                ui.add_space(10.0);
                ui.label(RichText::new("ABOUT & UPDATES").size(10.5).strong().color(ACCENT));
                ui.add_space(4.0);
                Frame::new()
                    .fill(BG_ELEVATED)
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("litefiles v0.3.0  •  Windows 11").size(11.5).color(TEXT_PRIMARY));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.button("Check for updates").clicked() {
                                    let _ = open_with_system(std::path::Path::new(
                                        "https://github.com/niranjanjvinodwork-jpg/litefiles/actions",
                                    ));
                                }
                            });
                        });
                    });
            });

            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                if let Some(p) = crate::settings::settings_path() {
                    ui.label(RichText::new(p.display().to_string()).size(10.0).color(TEXT_MUTED));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Done (Esc)").clicked() {
                        close = true;
                    }
                });
            });
        });

    if changed {
        app.settings.save();
        app.preview.cache.clear();
        app.request_preview_if_enabled();
    }
    if let Some((msg, err)) = status_msg {
        app.set_status(msg, err);
    }
    if close {
        app.settings_open = false;
    }
}

fn slice_display_label(fmt: &str) -> (&'static str, &'static str) {
    match fmt {
        "png" => ("PNG", ""),
        "jpg" | "jpeg" => ("JPG", ""),
        "webp" => ("WEBP", ""),
        "gif" => ("GIF", ""),
        "bmp" => ("BMP", ""),
        "ico" => ("ICO", ""),
        "tiff" | "tif" => ("TIFF", ""),
        "pdf" => ("PDF", ""),
        "docx" => ("DOCX", ""),
        "xlsx" => ("XLSX", ""),
        "pptx" => ("PPTX", "slides"),
        "txt" => ("TXT", ""),
        "md" => ("Markdown", ""),
        "html" => ("HTML", ""),
        "csv" => ("CSV", ""),
        "tsv" => ("TSV", ""),
        "json" => ("JSON", ""),
        "srt" => ("SRT", ""),
        "vtt" => ("WebVTT", "VTT"),
        "mp4" => ("MP4", "video"),
        "webm" => ("WEBM", "video"),
        "mkv" => ("MKV", "video"),
        "mov" => ("MOV", "video"),
        "mp3" => ("MP3", "audio"),
        "wav" => ("WAV", "audio"),
        "flac" => ("FLAC", "audio"),
        "m4a" => ("M4A", "audio"),
        "ogg" => ("OGG", "audio"),
        "opus" => ("OPUS", "audio"),
        "epub" => ("EPUB", "ebook"),
        "mobi" => ("MOBI", "ebook"),
        "azw3" => ("AZW3", "ebook"),
        "zip" => ("ZIP", "archive"),
        _ => ("FILE", ""),
    }
}

fn draw_donut_wedge(
    painter: &Painter,
    center: Pos2,
    r_in: f32,
    r_out: f32,
    a0: f32,
    a1: f32,
    fill: Color32,
    border: Stroke,
) {
    let segs = 18usize;
    let mut mesh = egui::Mesh::default();
    mesh.reserve_vertices((segs + 1) * 2);
    mesh.indices.reserve(segs * 6);

    let mut outline = Vec::with_capacity((segs + 1) * 2);
    for s in 0..=segs {
        let t = (s as f32) / (segs as f32);
        let a = a0 + (a1 - a0) * t;
        let dir = Vec2::new(a.cos(), a.sin());
        let p_out = center + dir * r_out;
        let p_in = center + dir * r_in;
        mesh.colored_vertex(p_out, fill);
        mesh.colored_vertex(p_in, fill);
        outline.push(p_out);
    }
    for s in (0..=segs).rev() {
        let t = (s as f32) / (segs as f32);
        let a = a0 + (a1 - a0) * t;
        outline.push(center + Vec2::new(a.cos(), a.sin()) * r_in);
    }
    for s in 0..(segs as u32) {
        let base = s * 2;
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base + 1, base + 3, base + 2);
    }
    painter.add(egui::Shape::mesh(mesh));
    // Crisp 4-sided hairline border around every frosted petal slice
    painter.add(egui::Shape::closed_line(outline, border));
}

fn draw_arc_stroke(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    start_angle: f32,
    end_angle: f32,
    stroke: Stroke,
) {
    let segs = 28usize;
    let mut pts = Vec::with_capacity(segs + 1);
    for s in 0..=segs {
        let t = (s as f32) / (segs as f32);
        let a = start_angle + (end_angle - start_angle) * t;
        pts.push(center + Vec2::new(a.cos(), a.sin()) * radius);
    }
    painter.add(egui::Shape::line(pts, stroke));
}

fn render_convert_wheel(app: &mut App, ctx: &egui::Context) {
    if !app.convert_wheel_open || app.convert_files.is_empty() {
        return;
    }

    // Smooth ease-out-back entrance animation (180ms), zero CPU once settled
    let raw_t = app
        .convert_wheel_opened_at
        .map(|t| (t.elapsed().as_secs_f32() / 0.18).clamp(0.0, 1.0))
        .unwrap_or(1.0);
    let ease_alpha = 1.0 - (1.0 - raw_t).powi(3);
    let c1 = 1.35_f32;
    let c3 = c1 + 1.0;
    let u = raw_t - 1.0;
    let ease_scale = (1.0 + c3 * u.powi(3) + c1 * u.powi(2)).clamp(0.75, 1.04);
    if raw_t < 1.0 {
        ctx.request_repaint();
    }

    let back_face = app.convert_wheel_back;
    let items: Vec<(&'static str, &'static str, &'static str)> = if back_face {
        vec![
            ("zip", "ZIP", "archive"),
            ("__quicklook__", "Quick Look", "space"),
            ("__copy__", "Copy path", "clipboard"),
            ("__reveal__", "Reveal", "explorer"),
        ]
    } else {
        crate::convert::targets_for_files(&app.convert_files)
            .into_iter()
            .take(10)
            .map(|fmt| {
                let (title, sub) = slice_display_label(fmt);
                (fmt, title, sub)
            })
            .collect()
    };
    let n = items.len();
    if n == 0 {
        return;
    }

    let screen = ctx.screen_rect();
    let base_outer = 166.0_f32;
    let base_inner = 66.0_f32;
    let scale = 0.78 + 0.22 * ease_scale;
    let outer_r = base_outer * scale;
    let inner_r = base_inner * scale;
    let pad = base_outer + 28.0;
    let center = Pos2::new(
        if screen.width() > pad * 2.0 {
            app.convert_wheel_center
                .x
                .clamp(screen.left() + pad, screen.right() - pad)
        } else {
            screen.center().x
        },
        if screen.height() > pad * 2.0 {
            app.convert_wheel_center
                .y
                .clamp(screen.top() + pad, screen.bottom() - pad)
        } else {
            screen.center().y
        },
    );
    let tau = std::f32::consts::TAU;
    let half_pi = std::f32::consts::FRAC_PI_2;
    let step = tau / (n as f32);

    let file_ext = app.convert_files[0]
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_uppercase())
        .unwrap_or_else(|| "FILE".to_string());
    let hub_header = format!("{} × {file_ext}", app.convert_files.len());

    let alpha_u8 = |a: f32| -> u8 { (a * ease_alpha).clamp(0.0, 255.0) as u8 };

    let mut pick: Option<&'static str> = None;
    let mut flip_face = false;
    let mut dismiss = false;

    egui::Area::new(egui::Id::new("litefiles_convert_wheel"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            let painter = ui.painter_at(rect);

            // Light scrim so files behind remain faintly visible (Filee frosted glass look)
            painter.rect_filled(
                rect,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(10, 14, 22, alpha_u8(62.0)),
            );

            let ptr = ui.input(|i| i.pointer.hover_pos());
            let released = ui.input(|i| i.pointer.any_released());
            let clicked = resp.clicked();

            let dist_from_center = ptr.map(|p| (p - center).length());
            let hover_center = dist_from_center.map_or(false, |d| d < inner_r);
            let hovered_idx = ptr.and_then(|p| {
                let d = p - center;
                let dist = d.length();
                if dist >= inner_r && dist <= outer_r + 18.0 {
                    let mut angle = d.y.atan2(d.x) + half_pi;
                    if angle < 0.0 {
                        angle += tau;
                    }
                    Some(((angle / tau) * (n as f32)).floor() as usize % n)
                } else {
                    None
                }
            });

            // Soft ambient shadow halo behind the donut
            painter.circle_filled(
                center + Vec2::new(0.0, 6.0),
                outer_r + 10.0,
                Color32::from_rgba_unmultiplied(0, 0, 0, alpha_u8(52.0)),
            );

            // Individual inset frosted slate petals with 4-sided soft blue-gray hairline border
            let gap = 0.022_f32;
            for (i, (_id, title, subtitle)) in items.iter().enumerate() {
                let is_hover = hovered_idx == Some(i);
                let h = ctx.animate_bool_with_time(
                    egui::Id::new(("wheel_slice", i, back_face)),
                    is_hover,
                    0.10,
                );

                let a0 = -half_pi + step * (i as f32) + gap;
                let a1 = -half_pi + step * ((i + 1) as f32) - gap;
                let mid_a = (a0 + a1) * 0.5;
                let r_in = inner_r + 4.0;
                let r_out = outer_r + 5.0 * h;

                let petal_fill = Color32::from_rgba_unmultiplied(
                    (36.0 + 36.0 * h) as u8,
                    (42.0 + 78.0 * h) as u8,
                    (54.0 + 128.0 * h) as u8,
                    alpha_u8(158.0 + 62.0 * h),
                );
                let petal_border = Stroke::new(
                    1.0 + 0.4 * h,
                    Color32::from_rgba_unmultiplied(
                        (155.0 + 70.0 * h) as u8,
                        (195.0 + 48.0 * h) as u8,
                        255,
                        alpha_u8(62.0 + 118.0 * h),
                    ),
                );
                draw_donut_wedge(&painter, center, r_in, r_out, a0, a1, petal_fill, petal_border);

                let lbl_pos = center + Vec2::new(mid_a.cos(), mid_a.sin()) * ((r_in + r_out) * 0.5);
                let text_col = Color32::from_rgba_unmultiplied(245, 248, 255, alpha_u8(255.0));
                if subtitle.is_empty() {
                    painter.text(
                        lbl_pos,
                        Align2::CENTER_CENTER,
                        *title,
                        FontId::proportional(13.5 + 0.8 * h),
                        text_col,
                    );
                } else {
                    painter.text(
                        lbl_pos - Vec2::new(0.0, 6.5),
                        Align2::CENTER_CENTER,
                        *title,
                        FontId::proportional(13.0 + 0.7 * h),
                        text_col,
                    );
                    painter.text(
                        lbl_pos + Vec2::new(0.0, 8.5),
                        Align2::CENTER_CENTER,
                        *subtitle,
                        FontId::proportional(10.0),
                        Color32::from_rgba_unmultiplied(175, 205, 238, alpha_u8(225.0)),
                    );
                }
            }

            // Neutral dark frosted glass center hub (matches Filee screenshot)
            painter.circle_filled(
                center,
                inner_r,
                Color32::from_rgba_unmultiplied(58, 62, 70, alpha_u8(222.0)),
            );
            painter.circle_stroke(
                center,
                inner_r,
                Stroke::new(
                    1.2_f32,
                    if hover_center {
                        Color32::from_rgba_unmultiplied(245, 152, 114, alpha_u8(205.0))
                    } else {
                        Color32::from_rgba_unmultiplied(200, 212, 230, alpha_u8(64.0))
                    },
                ),
            );

            // Small coral forbidden-circle badge near top-right of hub header
            let badge_c = center + Vec2::new(10.0, -40.0);
            let badge_col = Color32::from_rgba_unmultiplied(244, 146, 102, alpha_u8(240.0));
            painter.circle_stroke(badge_c, 6.5, Stroke::new(1.5_f32, badge_col));
            painter.line_segment(
                [badge_c + Vec2::new(-4.0, -4.0), badge_c + Vec2::new(4.0, 4.0)],
                Stroke::new(1.5_f32, badge_col),
            );

            // Filee center hub text: "1 × PDF" / "Drop here to cancel" / "↻ Tab back"
            painter.text(
                center - Vec2::new(0.0, 18.0),
                Align2::CENTER_CENTER,
                hub_header,
                FontId::proportional(14.5),
                Color32::from_rgba_unmultiplied(248, 250, 255, alpha_u8(255.0)),
            );
            let cancel_col = if hover_center {
                Color32::from_rgba_unmultiplied(255, 160, 118, alpha_u8(255.0))
            } else {
                Color32::from_rgba_unmultiplied(242, 156, 118, alpha_u8(232.0))
            };
            painter.text(
                center - Vec2::new(0.0, 0.5),
                Align2::CENTER_CENTER,
                "Drop here to",
                FontId::proportional(11.0),
                cancel_col,
            );
            painter.text(
                center + Vec2::new(0.0, 13.0),
                Align2::CENTER_CENTER,
                "cancel",
                FontId::proportional(11.0),
                cancel_col,
            );
            painter.text(
                center + Vec2::new(0.0, 33.0),
                Align2::CENTER_CENTER,
                if back_face { "↻ Tab formats" } else { "↻ Tab back" },
                FontId::proportional(10.5),
                Color32::from_rgba_unmultiplied(192, 204, 222, alpha_u8(220.0)),
            );

            if clicked || released {
                if let Some(i) = hovered_idx {
                    pick = Some(items[i].0);
                } else if hover_center && clicked {
                    if let Some(p) = ptr {
                        if p.y > center.y + 22.0 {
                            flip_face = true;
                        } else {
                            dismiss = true;
                        }
                    } else {
                        dismiss = true;
                    }
                } else if clicked {
                    dismiss = true;
                }
            }
        });

    if flip_face {
        app.convert_wheel_back = !app.convert_wheel_back;
    } else if let Some(action) = pick {
        match action {
            "__quicklook__" => {
                app.convert_wheel_open = false;
                app.convert_wheel_opened_at = None;
                app.quicklook_open = true;
                app.request_preview_if_enabled();
            }
            "__copy__" => {
                if let Some(p) = app.convert_files.first() {
                    ctx.copy_text(p.to_string_lossy().into_owned());
                    app.set_status("Copied path", false);
                }
                app.convert_wheel_open = false;
                app.convert_wheel_opened_at = None;
            }
            "__reveal__" => {
                if let Some(p) = app.convert_files.first() {
                    crate::win_shell::reveal_in_explorer(p);
                }
                app.convert_wheel_open = false;
                app.convert_wheel_opened_at = None;
            }
            fmt => {
                app.start_convert_wheel(fmt, ctx);
            }
        }
    } else if dismiss {
        app.convert_wheel_open = false;
        app.convert_wheel_opened_at = None;
    }
}

fn render_convert_progress(app: &mut App, ctx: &egui::Context) {
    let active_started = app.convert_started_at;
    let done_state = app.convert_done_until.clone();

    if let Some((until, _, _)) = &done_state {
        if std::time::Instant::now() >= *until && active_started.is_none() {
            app.convert_done_until = None;
            return;
        }
    }
    if active_started.is_none() && done_state.is_none() {
        return;
    }

    let screen = ctx.screen_rect();
    let center = screen.center();
    let radius = 44.0_f32;
    let card_r = 66.0_f32;

    egui::Area::new(egui::Id::new("litefiles_convert_progress"))
        .order(egui::Order::Foreground)
        .interactable(false)
        .fixed_pos(Pos2::new(center.x - card_r - 20.0, center.y - card_r - 20.0))
        .show(ctx, |ui| {
            let size = Vec2::splat((card_r + 20.0) * 2.0);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let painter = ui.painter_at(rect);
            let c = rect.center();

            // Frosted circular glass pill backdrop
            painter.circle_filled(
                c + Vec2::new(0.0, 4.0),
                card_r + 3.0,
                Color32::from_rgba_unmultiplied(0, 0, 0, 80),
            );
            painter.circle_filled(
                c,
                card_r,
                Color32::from_rgba_unmultiplied(32, 38, 48, 224),
            );
            painter.circle_stroke(
                c,
                card_r,
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(155, 195, 255, 72)),
            );

            // Track ring
            painter.circle_stroke(
                c,
                radius,
                Stroke::new(4.5_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 34)),
            );

            if let Some(started) = active_started {
                let elapsed = started.elapsed().as_secs_f32();
                let start_a = elapsed * 4.6 - std::f32::consts::FRAC_PI_2;
                let sweep = 1.65 + 0.55 * (elapsed * 2.4).sin();
                draw_arc_stroke(
                    &painter,
                    c,
                    radius,
                    start_a,
                    start_a + sweep,
                    Stroke::new(4.5_f32, Color32::from_rgb(96, 178, 255)),
                );
                let label = if app.convert_target_label.is_empty() {
                    "Converting…".to_string()
                } else {
                    format!("→ {}", app.convert_target_label)
                };
                painter.text(
                    c - Vec2::new(0.0, 4.0),
                    Align2::CENTER_CENTER,
                    label,
                    FontId::proportional(13.5),
                    Color32::from_rgb(245, 248, 255),
                );
                painter.text(
                    c + Vec2::new(0.0, 14.0),
                    Align2::CENTER_CENTER,
                    "converting",
                    FontId::proportional(9.5),
                    Color32::from_rgb(165, 192, 225),
                );
                ctx.request_repaint_after(std::time::Duration::from_millis(24));
            } else if let Some((until, ok, _)) = &done_state {
                let rem = until
                    .saturating_duration_since(std::time::Instant::now())
                    .as_secs_f32();
                let ring_col = if *ok {
                    Color32::from_rgb(72, 210, 132)
                } else {
                    Color32::from_rgb(242, 118, 96)
                };
                painter.circle_stroke(c, radius, Stroke::new(4.5_f32, ring_col));
                painter.text(
                    c - Vec2::new(0.0, 5.0),
                    Align2::CENTER_CENTER,
                    if *ok { "✓" } else { "!" },
                    FontId::proportional(24.0),
                    ring_col,
                );
                painter.text(
                    c + Vec2::new(0.0, 16.0),
                    Align2::CENTER_CENTER,
                    if *ok { "Done" } else { "Failed" },
                    FontId::proportional(10.5),
                    Color32::from_rgb(235, 240, 248),
                );
                if rem > 0.0 {
                    ctx.request_repaint_after(std::time::Duration::from_millis(80));
                }
            }
        });
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}
