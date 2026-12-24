use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap},
    Frame,
};

use crate::app::{App, InputKind};
use crate::format::{format_mode, format_size, format_time};

const ACCENT: Color = Color::Rgb(97, 175, 239);
const DIR_COLOR: Color = Color::Rgb(152, 195, 121);
const LINK_COLOR: Color = Color::Rgb(198, 120, 221);
const MUTED: Color = Color::Rgb(120, 128, 140);
const HIGHLIGHT_BG: Color = Color::Rgb(46, 52, 64);
const WARN_COLOR: Color = Color::Rgb(229, 192, 123);
const ERR_COLOR: Color = Color::Rgb(224, 108, 117);
const BAR_BG: Color = Color::Rgb(30, 34, 42);

pub fn render(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    let root_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // tab bar
            Constraint::Min(4),    // main panes + preview
            Constraint::Length(1), // status bar
        ])
        .split(area);

    render_tab_bar(frame, app, root_chunks[0]);

    let main_area = root_chunks[1];
    app.viewport_rows = main_area.height.saturating_sub(3) as usize;

    let mut constraints = Vec::new();
    if app.dual_pane {
        if app.preview.enabled {
            constraints.push(Constraint::Percentage(35));
            constraints.push(Constraint::Percentage(35));
            constraints.push(Constraint::Percentage(30));
        } else {
            constraints.push(Constraint::Percentage(50));
            constraints.push(Constraint::Percentage(50));
        }
    } else if app.preview.enabled {
        constraints.push(Constraint::Percentage(60));
        constraints.push(Constraint::Percentage(40));
    } else {
        constraints.push(Constraint::Percentage(100));
    }

    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints(constraints)
        .split(main_area);

    render_pane(frame, app, 0, columns[0]);
    if app.dual_pane {
        render_pane(frame, app, 1, columns[1]);
        if app.preview.enabled {
            render_preview(frame, app, columns[2]);
        }
    } else if app.preview.enabled {
        render_preview(frame, app, columns[1]);
    }

    render_status_bar(frame, app, root_chunks[2]);

    if app.search.active {
        render_search_overlay(frame, app, area);
    }
    if app.show_help {
        render_help_overlay(frame, area);
    }
    if let Some(modal) = &app.input {
        render_input_modal(frame, modal, area);
    }
    if let Some(confirm) = &app.confirm {
        render_confirm_modal(frame, confirm, area);
    }
}

fn render_tab_bar(frame: &mut Frame, app: &App, area: Rect) {
    let mut spans = vec![Span::styled(
        " litefiles ",
        Style::default()
            .fg(Color::Black)
            .bg(ACCENT)
            .add_modifier(Modifier::BOLD),
    )];

    let pane = &app.panes[app.active_pane];
    for (idx, tab) in pane.tabs.iter().enumerate() {
        let active = idx == pane.active_tab;
        let label = format!(" {}:{} ", idx + 1, tab.title());
        let style = if active {
            Style::default()
                .fg(Color::White)
                .bg(HIGHLIGHT_BG)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(MUTED).bg(BAR_BG)
        };
        spans.push(Span::raw(" "));
        spans.push(Span::styled(label, style));
    }

    spans.push(Span::raw("  "));
    let tab = pane.tab();
    let dir_arrow = if tab.sort_desc { "↓" } else { "↑" };
    spans.push(Span::styled(
        format!("[Sort: {}{}]", tab.sort_key.label(), dir_arrow),
        Style::default().fg(MUTED),
    ));
    if app.dual_pane {
        spans.push(Span::styled(" [DUAL]", Style::default().fg(ACCENT)));
    }
    if tab.show_hidden {
        spans.push(Span::styled(" [DOTS]", Style::default().fg(WARN_COLOR)));
    }
    if let Some(ms) = tab.last_load_ms {
        spans.push(Span::styled(
            format!(" [{ms}ms]"),
            Style::default().fg(MUTED),
        ));
    }

    let line = Line::from(spans);
    let bar = Paragraph::new(line).style(Style::default().bg(BAR_BG));
    frame.render_widget(bar, area);
}

fn render_pane(frame: &mut Frame, app: &mut App, pane_idx: usize, area: Rect) {
    let is_active = app.active_pane == pane_idx;
    let viewport = area.height.saturating_sub(3) as usize;
    app.panes[pane_idx].tab_mut().ensure_scroll(viewport);

    let tab = &app.panes[pane_idx].tabs[app.panes[pane_idx].active_tab];
    let border_color = if is_active { ACCENT } else { MUTED };
    let title_suffix = if tab.loading {
        " [loading…]"
    } else if !tab.filter.is_empty() {
        " [filtered]"
    } else {
        ""
    };
    let title = format!(" {}{} ", tab.path.display(), title_suffix);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(border_color))
        .title(Span::styled(
            title,
            Style::default()
                .fg(if is_active { Color::White } else { MUTED })
                .add_modifier(Modifier::BOLD),
        ));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.height == 0 || inner.width < 10 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(1)])
        .split(inner);

    // Header row
    let size_col = 10usize;
    let date_col = 16usize;
    let show_meta = inner.width as usize > size_col + date_col + 16;
    let name_width = if show_meta {
        inner.width as usize - size_col - date_col - 7
    } else {
        inner.width.saturating_sub(4) as usize
    };

    let header = if show_meta {
        format!(
            "   {:<name_w$} {:>size_w$}  {:<date_w$}",
            "Name",
            "Size",
            "Modified",
            name_w = name_width,
            size_w = size_col,
            date_w = date_col
        )
    } else {
        format!("   {:<name_w$}", "Name", name_w = name_width)
    };
    frame.render_widget(
        Paragraph::new(header).style(
            Style::default()
                .fg(MUTED)
                .add_modifier(Modifier::BOLD),
        ),
        chunks[0],
    );

    if let Some(err) = &tab.error {
        frame.render_widget(
            Paragraph::new(err.as_str()).style(Style::default().fg(ERR_COLOR)),
            chunks[1],
        );
        return;
    }

    if tab.visible_indices.is_empty() {
        let msg = if tab.loading {
            "Loading directory…"
        } else if !tab.filter.is_empty() {
            "No items match filter"
        } else {
            "(empty folder)"
        };
        frame.render_widget(
            Paragraph::new(msg).style(Style::default().fg(MUTED)),
            chunks[1],
        );
        return;
    }

    let mut items = Vec::with_capacity(viewport.min(tab.visible_indices.len()));
    let end = (tab.scroll + viewport).min(tab.visible_indices.len());
    for row_idx in tab.scroll..end {
        let entry = &tab.entries[tab.visible_indices[row_idx]];
        let selected = is_active && row_idx == tab.selected;

        let (icon, base_fg) = if entry.is_symlink {
            ("L", LINK_COLOR)
        } else if entry.is_dir {
            ("D", DIR_COLOR)
        } else {
            (" ", Color::White)
        };

        let mut display_name = entry.name.clone();
        if entry.is_dir {
            display_name.push('/');
        }
        let truncated_name = truncate_str(&display_name, name_width);

        let line_text = if show_meta {
            let size_str = if entry.is_dir {
                "<dir>".to_string()
            } else {
                format_size(entry.size)
            };
            let date_str = format_time(entry.modified);
            format!(
                " {icon} {:<name_w$} {:>size_w$}  {date_str}",
                truncated_name,
                size_str,
                name_w = name_width,
                size_w = size_col
            )
        } else {
            format!(" {icon} {truncated_name}")
        };

        let style = if selected {
            Style::default()
                .fg(Color::White)
                .bg(HIGHLIGHT_BG)
                .add_modifier(Modifier::BOLD)
        } else if entry.is_hidden {
            Style::default().fg(base_fg).add_modifier(Modifier::DIM)
        } else {
            Style::default().fg(base_fg)
        };
        items.push(ListItem::new(Line::from(Span::styled(line_text, style))));
    }

    frame.render_widget(List::new(items), chunks[1]);
}

fn render_preview(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(MUTED))
        .title(Span::styled(
            " DirectLook Preview ",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if app.preview.loading {
        frame.render_widget(
            Paragraph::new("Loading preview…").style(Style::default().fg(MUTED)),
            inner,
        );
        return;
    }

    let Some(data) = &app.preview.data else {
        frame.render_widget(
            Paragraph::new("Select an item to preview").style(Style::default().fg(MUTED)),
            inner,
        );
        return;
    };

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(1)])
        .split(inner);

    let name = data
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| data.path.to_string_lossy().into_owned());
    let mode_str = format_mode(data.mode, data.is_dir, data.is_symlink);
    let meta_lines = vec![
        Line::from(Span::styled(
            name,
            Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            format!("{}  |  {}  |  {}", mode_str, format_size(data.size), format_time(data.modified)),
            Style::default().fg(MUTED),
        )),
        Line::from(Span::styled(
            if data.truncated { "… preview truncated (32 KB cap)" } else { "" },
            Style::default().fg(WARN_COLOR),
        )),
    ];
    frame.render_widget(Paragraph::new(meta_lines), chunks[0]);

    if let Some(err) = &data.error {
        frame.render_widget(
            Paragraph::new(err.as_str()).style(Style::default().fg(ERR_COLOR)),
            chunks[1],
        );
        return;
    }

    let body: Vec<Line> = data
        .lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            if data.is_dir {
                let color = if l.ends_with('/') { DIR_COLOR } else { Color::White };
                Line::from(Span::styled(l.as_str(), Style::default().fg(color)))
            } else if data.is_binary {
                Line::from(Span::styled(l.as_str(), Style::default().fg(WARN_COLOR)))
            } else {
                Line::from(vec![
                    Span::styled(format!("{:>3} │ ", i + 1), Style::default().fg(MUTED)),
                    Span::raw(l.as_str()),
                ])
            }
        })
        .collect();

    frame.render_widget(Paragraph::new(body).wrap(Wrap { trim: false }), chunks[1]);
}

fn render_status_bar(frame: &mut Frame, app: &App, area: Rect) {
    let text = if let Some((msg, _, is_err)) = &app.status {
        let color = if *is_err { ERR_COLOR } else { DIR_COLOR };
        Line::from(Span::styled(format!(" {msg}"), Style::default().fg(color)))
    } else {
        let tab = app.active_tab();
        let count_info = format!(
            " {}/{} items",
            if tab.visible_indices.is_empty() { 0 } else { tab.selected + 1 },
            tab.visible_indices.len()
        );
        let sel_info = tab
            .selected_entry()
            .map(|e| format!("  |  {} {}", format_mode(e.mode, e.is_dir, e.is_symlink), format_size(e.size)))
            .unwrap_or_default();
        let clip_info = app
            .clipboard
            .as_ref()
            .map(|c| {
                let kind = match c.mode {
                    crate::app::ClipboardMode::Copy => "COPY",
                    crate::app::ClipboardMode::Cut => "CUT",
                };
                format!("  |  [{kind}: {}]", c.path.file_name().unwrap_or_default().to_string_lossy())
            })
            .unwrap_or_default();
        Line::from(vec![
            Span::styled(count_info, Style::default().fg(Color::White)),
            Span::styled(sel_info, Style::default().fg(MUTED)),
            Span::styled(clip_info, Style::default().fg(WARN_COLOR)),
            Span::styled(
                "   [Ctrl+P:Palette] [Space:Preview] [F2:Dual] [Ctrl+F:Search] [?:Help] [q:Quit]",
                Style::default().fg(MUTED),
            ),
        ])
    };

    frame.render_widget(Paragraph::new(text).style(Style::default().bg(BAR_BG)), area);
}

fn render_input_modal(frame: &mut Frame, modal: &crate::app::InputModal, area: Rect) {
    if matches!(modal.kind, InputKind::CommandPalette) {
        let popup = centered_rect(64, 55, area);
        frame.render_widget(Clear, popup);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(ACCENT))
            .title(Span::styled(
                " Command Palette (Ctrl+P) ",
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ));
        let inner = block.inner(popup);
        frame.render_widget(block, popup);

        let parts = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Length(1), Constraint::Min(1)])
            .split(inner);

        frame.render_widget(
            Paragraph::new(format!("> {}_", modal.value)).style(Style::default().fg(Color::White)),
            parts[0],
        );

        let cmds = App::filtered_palette_commands(&modal.value);
        let items: Vec<ListItem> = cmds
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let style = if i == modal.cursor_selected {
                    Style::default().bg(HIGHLIGHT_BG).fg(Color::White).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::White)
                };
                ListItem::new(Line::from(vec![
                    Span::styled(format!(" {:<36}", c.label), style),
                    Span::styled(format!(" {}", c.shortcut), style.fg(MUTED)),
                ]))
            })
            .collect();
        frame.render_widget(List::new(items), parts[2]);
        return;
    }

    let popup = centered_rect(58, 18, area);
    let height = popup.height.min(3);
    let rect = Rect::new(popup.x, popup.y + (popup.height.saturating_sub(height)) / 2, popup.width, height);
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(ACCENT))
        .title(format!(" {} ", modal.prompt));
    let p = Paragraph::new(format!("{}_", modal.value))
        .block(block)
        .style(Style::default().fg(Color::White));
    frame.render_widget(p, rect);
}

fn render_confirm_modal(frame: &mut Frame, confirm: &crate::app::ConfirmModal, area: Rect) {
    let popup = centered_rect(52, 20, area);
    let height = popup.height.min(5);
    let rect = Rect::new(popup.x, popup.y + (popup.height.saturating_sub(height)) / 2, popup.width, height);
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(ERR_COLOR))
        .title(Span::styled(
            format!(" {} ", confirm.title),
            Style::default().fg(ERR_COLOR).add_modifier(Modifier::BOLD),
        ));
    let text = vec![
        Line::from(confirm.message.as_str()),
        Line::from(""),
        Line::from(Span::styled("[y / Enter] Yes    [n / Esc] Cancel", Style::default().fg(MUTED))),
    ];
    frame.render_widget(Paragraph::new(text).block(block), rect);
}

fn render_search_overlay(frame: &mut Frame, app: &App, area: Rect) {
    let popup = centered_rect(76, 68, area);
    frame.render_widget(Clear, popup);
    let status = if app.search.loading {
        "searching…".to_string()
    } else {
        let cap = if app.search.capped { "+" } else { "" };
        let ms = app.search.elapsed_ms.unwrap_or(0);
        format!("{}{} matches in {ms}ms", app.search.results.len(), cap)
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(ACCENT))
        .title(format!(" Search '{}' — {} (Enter: jump, Esc: close) ", app.search.query, status));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let max_rows = inner.height as usize;
    let start = app.search.scroll;
    let end = (start + max_rows).min(app.search.results.len());
    let items: Vec<ListItem> = app.search.results[start..end]
        .iter()
        .enumerate()
        .map(|(offset, path)| {
            let i = start + offset;
            let rel = path.strip_prefix(&app.search.root).unwrap_or(path);
            let style = if i == app.search.selected {
                Style::default().bg(HIGHLIGHT_BG).fg(Color::White).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::White)
            };
            ListItem::new(Line::from(Span::styled(
                format!(" {}", rel.display()),
                style,
            )))
        })
        .collect();

    if items.is_empty() && !app.search.loading {
        frame.render_widget(
            Paragraph::new("No matches found").style(Style::default().fg(MUTED)),
            inner,
        );
    } else {
        frame.render_widget(List::new(items), inner);
    }
}

fn render_help_overlay(frame: &mut Frame, area: Rect) {
    let popup = centered_rect(64, 72, area);
    frame.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(ACCENT))
        .title(" litefiles Keybindings (Esc / ? to close) ");
    let lines = vec![
        Line::from(Span::styled("Navigation", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))),
        Line::from("  ↑/↓ or j/k        Move selection       PgUp/PgDn   Jump page"),
        Line::from("  Enter / → / l     Open folder/preview  ← / h / Bs  Parent folder"),
        Line::from("  g                 Go to path           Ctrl+R      Refresh"),
        Line::from(""),
        Line::from(Span::styled("Tabs & Dual Pane", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))),
        Line::from("  Ctrl+T            New tab              Ctrl+W      Close tab"),
        Line::from("  [ / ]             Previous / Next tab  F2 / Ctrl+\\ Toggle dual pane"),
        Line::from("  Tab               Switch active pane"),
        Line::from(""),
        Line::from(Span::styled("Search & View", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))),
        Line::from("  Space             DirectLook preview   .           Toggle hidden"),
        Line::from("  /                 Filter folder        Ctrl+F      Recursive search"),
        Line::from("  s / S             Cycle / reverse sort Ctrl+P / :  Command palette"),
        Line::from(""),
        Line::from(Span::styled("File Operations & Undo", Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))),
        Line::from("  n / N             New file / folder    r           Rename"),
        Line::from("  y / x / p         Copy / Cut / Paste   F5 / F6     Copy / Move to pane"),
        Line::from("  d / Delete        Delete (confirm)     Ctrl+Z      Undo last action"),
    ];
    frame.render_widget(Paragraph::new(lines).block(block), popup);
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1])[1]
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    if max_chars <= 1 {
        return "…".to_string();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}
