mod app;
mod format;
mod fs_worker;
mod hotkey_win;
mod sort;
mod ui;

use std::env;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers, MouseEventKind,
    },
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};

use app::{App, ClipboardMode, InputKind, InputModal};
use fs_worker::read_dir_sorted;
use sort::SortKey;

fn main() -> io::Result<()> {
    let args: Vec<String> = env::args().collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("litefiles — ultra-lightweight Rust file manager inspired by RustyFiles");
        println!("Usage: litefiles [path]");
        println!("       litefiles --bench-list <dir>   Benchmark listing + natural sort");
        println!("       litefiles --hotkey             Run Win+A global hotkey listener (Windows)");
        println!("       litefiles --install-hotkey     Auto-start Win+A listener on login (Windows)");
        println!("       litefiles --uninstall-hotkey   Remove Win+A Startup entry (Windows)");
        return Ok(());
    }

    if args.iter().any(|a| a == "--hotkey") {
        return hotkey_win::run_hotkey_daemon(false);
    }
    if args.iter().any(|a| a == "--hotkey-silent") {
        return hotkey_win::run_hotkey_daemon(true);
    }
    if args.iter().any(|a| a == "--install-hotkey") {
        let path = hotkey_win::install_startup_hotkey()?;
        println!("Installed Win+A hotkey startup script: {}", path.display());
        println!("Tip: Run `litefiles --hotkey-silent` now (or sign out/in) to activate.");
        return Ok(());
    }
    if args.iter().any(|a| a == "--uninstall-hotkey") {
        if hotkey_win::uninstall_startup_hotkey()? {
            println!("Removed Win+A hotkey startup script.");
        } else {
            println!("No Win+A hotkey startup script found.");
        }
        return Ok(());
    }

    if let Some(idx) = args.iter().position(|a| a == "--bench-list") {
        let dir = args
            .get(idx + 1)
            .map(PathBuf::from)
            .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let start = Instant::now();
        let entries = read_dir_sorted(&dir, true, SortKey::Name, false, None)
            .expect("failed to list directory");
        let elapsed = start.elapsed();
        println!(
            "listed {} entries in {:.2} ms ({})",
            entries.len(),
            elapsed.as_secs_f64() * 1000.0,
            dir.display()
        );
        return Ok(());
    }

    let start_dir = args
        .get(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::new(start_dir);
    let res = run_loop(&mut terminal, &mut app);

    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;

    res
}

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
) -> io::Result<()> {
    let mut needs_redraw = true;

    loop {
        if app.poll_worker() {
            needs_redraw = true;
        }

        if needs_redraw {
            terminal.draw(|f| ui::render(f, app))?;
            needs_redraw = false;
        }

        if app.should_quit {
            break;
        }

        // Low-load adaptive polling: fast while background IO is active, idle otherwise.
        let busy = app.active_tab().loading
            || (app.dual_pane && app.panes[1].tab().loading)
            || app.preview.loading
            || app.search.loading;
        let timeout = if busy {
            Duration::from_millis(16)
        } else if app.status.is_some() {
            Duration::from_millis(200)
        } else {
            Duration::from_millis(500)
        };

        if event::poll(timeout)? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    handle_key(app, key);
                    needs_redraw = true;
                }
                Event::Mouse(mouse) => {
                    match mouse.kind {
                        MouseEventKind::ScrollDown => {
                            app.active_tab_mut().move_selection(3);
                            app.request_preview_if_enabled();
                            needs_redraw = true;
                        }
                        MouseEventKind::ScrollUp => {
                            app.active_tab_mut().move_selection(-3);
                            app.request_preview_if_enabled();
                            needs_redraw = true;
                        }
                        _ => {}
                    }
                }
                Event::Resize(_, _) => {
                    needs_redraw = true;
                }
                _ => {}
            }
        }
    }

    Ok(())
}

fn handle_key(app: &mut App, key: KeyEvent) {
    // Confirm modal has top priority
    if let Some(confirm) = app.confirm.clone() {
        match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                app.confirm = None;
                app.delete_confirmed(&confirm.delete_target);
            }
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                app.confirm = None;
            }
            _ => {}
        }
        return;
    }

    // Input / Command Palette modal
    if app.input.is_some() {
        match key.code {
            KeyCode::Esc => {
                app.input = None;
            }
            KeyCode::Enter => {
                app.submit_input();
            }
            KeyCode::Backspace => {
                if let Some(m) = &mut app.input {
                    m.value.pop();
                    m.cursor_selected = 0;
                    if matches!(m.kind, InputKind::Filter) {
                        let q = m.value.clone();
                        app.active_tab_mut().filter = q;
                        app.active_tab_mut().recompute_filter();
                    }
                }
            }
            KeyCode::Up => {
                if let Some(m) = &mut app.input {
                    if matches!(m.kind, InputKind::CommandPalette) && m.cursor_selected > 0 {
                        m.cursor_selected -= 1;
                    }
                }
            }
            KeyCode::Down => {
                if let Some(m) = &mut app.input {
                    if matches!(m.kind, InputKind::CommandPalette) {
                        let len = App::filtered_palette_commands(&m.value).len();
                        if len > 0 && m.cursor_selected + 1 < len {
                            m.cursor_selected += 1;
                        }
                    }
                }
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(m) = &mut app.input {
                    m.value.push(c);
                    m.cursor_selected = 0;
                    if matches!(m.kind, InputKind::Filter) {
                        let q = m.value.clone();
                        app.active_tab_mut().filter = q;
                        app.active_tab_mut().recompute_filter();
                    }
                }
            }
            _ => {}
        }
        return;
    }

    // Help overlay
    if app.show_help {
        if matches!(key.code, KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q')) {
            app.show_help = false;
        }
        return;
    }

    // Recursive search overlay
    if app.search.active {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                app.search.active = false;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if !app.search.results.is_empty() && app.search.selected + 1 < app.search.results.len() {
                    app.search.selected += 1;
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if app.search.selected > 0 {
                    app.search.selected -= 1;
                }
            }
            KeyCode::Enter => {
                if let Some(target) = app.search.results.get(app.search.selected).cloned() {
                    app.search.active = false;
                    if target.is_dir() {
                        app.navigate_active(target);
                    } else if let Some(parent) = target.parent() {
                        app.navigate_active(parent.to_path_buf());
                    }
                }
            }
            _ => {}
        }
        return;
    }

    // Ctrl shortcuts
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        match key.code {
            KeyCode::Char('c') => app.should_quit = true,
            KeyCode::Char('t') => app.new_tab(),
            KeyCode::Char('w') => app.close_tab(),
            KeyCode::Char('p') => {
                app.input = Some(InputModal {
                    kind: InputKind::CommandPalette,
                    prompt: "Command".to_string(),
                    value: String::new(),
                    cursor_selected: 0,
                });
            }
            KeyCode::Char('f') => app.execute_command("search"),
            KeyCode::Char('r') => app.execute_command("refresh"),
            KeyCode::Char('z') => app.undo_last(),
            KeyCode::Char('\\') => app.toggle_dual_pane(),
            _ => {}
        }
        return;
    }

    // Standard keys
    match key.code {
        KeyCode::Char('q') => app.should_quit = true,
        KeyCode::Char('?') => app.show_help = true,
        KeyCode::Char(':') => {
            app.input = Some(InputModal {
                kind: InputKind::CommandPalette,
                prompt: "Command".to_string(),
                value: String::new(),
                cursor_selected: 0,
            });
        }
        KeyCode::Down | KeyCode::Char('j') => {
            app.active_tab_mut().move_selection(1);
            app.request_preview_if_enabled();
        }
        KeyCode::Up | KeyCode::Char('k') => {
            app.active_tab_mut().move_selection(-1);
            app.request_preview_if_enabled();
        }
        KeyCode::PageDown => {
            let step = app.viewport_rows.max(1) as isize;
            app.active_tab_mut().move_selection(step);
            app.request_preview_if_enabled();
        }
        KeyCode::PageUp => {
            let step = app.viewport_rows.max(1) as isize;
            app.active_tab_mut().move_selection(-step);
            app.request_preview_if_enabled();
        }
        KeyCode::Home => {
            app.active_tab_mut().selected = 0;
            app.request_preview_if_enabled();
        }
        KeyCode::End => {
            let len = app.active_tab().visible_indices.len();
            if len > 0 {
                app.active_tab_mut().selected = len - 1;
                app.request_preview_if_enabled();
            }
        }
        KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => app.enter_selected(),
        KeyCode::Backspace | KeyCode::Left | KeyCode::Char('h') => app.go_parent(),
        KeyCode::Tab => {
            if app.dual_pane {
                app.active_pane = 1 - app.active_pane;
                app.request_preview_if_enabled();
            } else {
                app.switch_tab(1);
            }
        }
        KeyCode::BackTab => {
            if app.dual_pane {
                app.active_pane = 1 - app.active_pane;
                app.request_preview_if_enabled();
            } else {
                app.switch_tab(-1);
            }
        }
        KeyCode::Char('[') => app.switch_tab(-1),
        KeyCode::Char(']') => app.switch_tab(1),
        KeyCode::Char(' ') => app.toggle_preview(),
        KeyCode::Char('.') => app.execute_command("toggle_hidden"),
        KeyCode::Char('s') => app.execute_command("sort_cycle"),
        KeyCode::Char('S') => app.execute_command("sort_reverse"),
        KeyCode::Char('/') => app.execute_command("filter"),
        KeyCode::Char('n') => app.execute_command("new_file"),
        KeyCode::Char('N') => app.execute_command("new_dir"),
        KeyCode::Char('r') => app.execute_command("rename"),
        KeyCode::Char('g') => app.execute_command("goto"),
        KeyCode::Char('y') => app.yank_selected(ClipboardMode::Copy),
        KeyCode::Char('x') => app.yank_selected(ClipboardMode::Cut),
        KeyCode::Char('p') => app.paste_clipboard(),
        KeyCode::Char('d') | KeyCode::Delete => app.execute_command("delete"),
        KeyCode::F(2) => app.toggle_dual_pane(),
        KeyCode::F(5) => app.transfer_to_other_pane(false),
        KeyCode::F(6) => app.transfer_to_other_pane(true),
        _ => {}
    }
}
