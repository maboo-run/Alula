use crate::detect_shell;
use alacritty_terminal::{
    event::{Event, EventListener},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::{Config, Term, TermMode, cell::Flags},
    vte::ansi::{Color, CursorShape, NamedColor, Processor},
};
use anyhow::{Context, Result, anyhow, ensure};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::{
    io::{Read, Write},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{SyncSender, sync_channel},
    },
    thread,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalColor {
    DefaultForeground,
    DefaultBackground,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Debug)]
pub struct TerminalCell {
    pub text: String,
    pub foreground: TerminalColor,
    pub background: TerminalColor,
    pub bold: bool,
    pub inverse: bool,
    pub wide: bool,
}

#[derive(Clone, Debug)]
pub struct TerminalSnapshot {
    pub rows: Vec<Vec<TerminalCell>>,
    pub cursor: Option<(usize, usize)>,
    pub scroll_offset: usize,
    pub exited: bool,
    pub revision: u64,
    pub bracketed_paste: bool,
    pub application_cursor: bool,
}

#[derive(Clone)]
struct TerminalEvents(SyncSender<Vec<u8>>);

impl EventListener for TerminalEvents {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(text) = event {
            let _ = self.0.try_send(text.into_bytes());
        }
    }
}

struct Screen {
    term: Term<TerminalEvents>,
    revision: u64,
    exited: bool,
}

pub struct TerminalSession {
    screen: Arc<Mutex<Screen>>,
    input: SyncSender<Vec<u8>>,
    closed: Arc<AtomicBool>,
    master: Option<Box<dyn MasterPty + Send>>,
    child: Option<Box<dyn Child + Send + Sync>>,
    #[cfg(windows)]
    job: Option<super::windows_job::Job>,
}

impl TerminalSession {
    pub fn spawn(cwd: &Path, rows: u16, cols: u16) -> Result<Self> {
        Self::spawn_with_shell(cwd, &detect_shell()?, rows, cols)
    }

    pub fn spawn_with_shell(cwd: &Path, shell: &Path, rows: u16, cols: u16) -> Result<Self> {
        let mut command = CommandBuilder::new(shell.as_os_str());
        command.cwd(cwd);
        #[cfg(unix)]
        command.arg("-i");
        // Finder starts apps with a minimal PATH. Load the user's profile
        // before interactive rc files, just like the native macOS terminal.
        #[cfg(target_os = "macos")]
        if matches!(
            shell.file_name().and_then(|n| n.to_str()),
            Some("zsh" | "bash" | "fish")
        ) {
            command.arg("-l");
        }
        Self::spawn_command(command, rows, cols)
    }

    pub(crate) fn spawn_command(mut command: CommandBuilder, rows: u16, cols: u16) -> Result<Self> {
        let size = size(rows, cols)?;
        let pair = native_pty_system()
            .openpty(size)
            .context("open terminal PTY")?;
        let mut reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        #[allow(unused_mut)]
        let mut child = pair
            .slave
            .spawn_command(command)
            .context("start terminal process")?;
        drop(pair.slave);
        #[cfg(windows)]
        let job = match super::windows_job::Job::attach(
            child.as_raw_handle().unwrap_or(std::ptr::null_mut()),
        ) {
            Ok(job) => job,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error).context("assign terminal to job");
            }
        };

        let (input, incoming) = sync_channel::<Vec<u8>>(64);
        let screen = Arc::new(Mutex::new(Screen {
            term: Term::new(
                Config {
                    scrolling_history: 5_000,
                    ..Config::default()
                },
                &Viewport(size),
                TerminalEvents(input.clone()),
            ),
            revision: 0,
            exited: false,
        }));
        let closed = Arc::new(AtomicBool::new(false));
        let read_screen = Arc::clone(&screen);
        let write_closed = Arc::clone(&closed);
        thread::spawn(move || {
            while !write_closed.load(Ordering::Relaxed) {
                match incoming.recv_timeout(std::time::Duration::from_millis(100)) {
                    Ok(bytes) => {
                        if writer
                            .write_all(&bytes)
                            .and_then(|()| writer.flush())
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        thread::spawn(move || {
            let mut parser: Processor = Processor::new();
            let mut buf = [0; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(count) => {
                        let mut screen = read_screen.lock().expect("terminal state");
                        parser.advance(&mut screen.term, &buf[..count]);
                        screen.revision += 1;
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            let mut screen = read_screen.lock().expect("terminal state");
            screen.exited = true;
            screen.revision += 1;
        });
        Ok(Self {
            screen,
            input,
            closed,
            master: Some(pair.master),
            child: Some(child),
            #[cfg(windows)]
            job: Some(job),
        })
    }

    /// Queue bytes without waiting for the shell to read them.
    pub fn write(&self, bytes: &[u8]) -> Result<()> {
        ensure!(!self.closed.load(Ordering::Relaxed), "terminal is closed");
        if !bytes.is_empty() {
            self.input
                .try_send(bytes.to_vec())
                .map_err(|error| match error {
                    std::sync::mpsc::TrySendError::Full(_) => {
                        anyhow!("terminal input queue is full")
                    }
                    std::sync::mpsc::TrySendError::Disconnected(_) => {
                        anyhow!("terminal input has closed")
                    }
                })?;
        }
        Ok(())
    }

    pub fn resize(&self, rows: u16, cols: u16) -> Result<()> {
        let size = size(rows, cols)?;
        let master = self.master.as_ref().context("terminal is closed")?;
        let mut screen = self.screen.lock().expect("terminal state");
        master.resize(size).context("resize terminal PTY")?;
        screen.term.resize(Viewport(size));
        screen.revision += 1;
        Ok(())
    }

    pub fn revision(&self) -> u64 {
        self.screen.lock().expect("terminal state").revision
    }

    pub fn snapshot(&self) -> TerminalSnapshot {
        let screen = self.screen.lock().expect("terminal state");
        let content = screen.term.renderable_content();
        let offset = content.display_offset;
        let mut rows = vec![Vec::with_capacity(screen.term.columns()); screen.term.screen_lines()];
        for cell in content.display_iter {
            let row = (cell.point.line.0 + offset as i32) as usize;
            let flags = cell.flags;
            let spacer =
                flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
            let text = if spacer {
                String::new()
            } else {
                std::iter::once(cell.c)
                    .chain(cell.zerowidth().unwrap_or_default().iter().copied())
                    .collect()
            };
            rows[row].push(TerminalCell {
                text,
                foreground: color(cell.fg, content.colors),
                background: color(cell.bg, content.colors),
                bold: flags.contains(Flags::BOLD),
                inverse: flags.contains(Flags::INVERSE),
                wide: flags.contains(Flags::WIDE_CHAR),
            });
        }
        let cursor_row = content.cursor.point.line.0 + offset as i32;
        let cursor = (content.cursor.shape != CursorShape::Hidden
            && cursor_row >= 0
            && (cursor_row as usize) < rows.len())
        .then_some((cursor_row as usize, content.cursor.point.column.0));
        TerminalSnapshot {
            rows,
            cursor,
            scroll_offset: offset,
            exited: screen.exited,
            revision: screen.revision,
            bracketed_paste: content.mode.contains(TermMode::BRACKETED_PASTE),
            application_cursor: content.mode.contains(TermMode::APP_CURSOR),
        }
    }

    /// Positive offsets move the viewport into scrollback.
    pub fn scroll(&self, lines: i32) {
        let mut screen = self.screen.lock().expect("terminal state");
        screen.term.scroll_display(Scroll::Delta(lines));
        screen.revision += 1;
    }

    /// Return an inclusive, zero-based viewport selection.
    pub fn select_text(&self, start: (usize, usize), end: (usize, usize)) -> String {
        let mut screen = self.screen.lock().expect("terminal state");
        let offset = screen.term.grid().display_offset() as i32;
        let point = |(row, col): (usize, usize)| {
            Point::new(
                Line(row.min(screen.term.screen_lines() - 1) as i32 - offset),
                Column(col.min(screen.term.columns() - 1)),
            )
        };
        let (start, end) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        let mut selection = Selection::new(SelectionType::Simple, point(start), Side::Left);
        selection.update(point(end), Side::Right);
        screen.term.selection = Some(selection);
        let text = screen.term.selection_to_string().unwrap_or_default();
        screen.term.selection = None;
        text
    }

    pub fn close(&mut self) {
        if self.closed.swap(true, Ordering::Relaxed) {
            return;
        }
        if let Some(mut child) = self.child.take() {
            #[cfg(unix)]
            if let Some(pid) = child.process_id() {
                kill_session(pid as libc::pid_t);
            }
            #[cfg(windows)]
            self.job.take();
            let _ = child.kill();
            let master = self.master.take();
            thread::spawn(move || {
                drop(master);
                let _ = child.wait();
            });
        }
        let mut screen = self.screen.lock().expect("terminal state");
        screen.exited = true;
        screen.revision += 1;
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        self.close();
    }
}

fn size(rows: u16, cols: u16) -> Result<PtySize> {
    ensure!(
        (1..=1000).contains(&rows) && (2..=1000).contains(&cols),
        "invalid terminal dimensions"
    );
    Ok(PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    })
}

struct Viewport(PtySize);

impl Dimensions for Viewport {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }
    fn screen_lines(&self) -> usize {
        self.0.rows.into()
    }
    fn columns(&self) -> usize {
        self.0.cols.into()
    }
}

fn color(color: Color, overrides: &alacritty_terminal::term::color::Colors) -> TerminalColor {
    match color {
        Color::Spec(rgb) => TerminalColor::Rgb(rgb.r, rgb.g, rgb.b),
        Color::Named(named) => {
            if let Some(rgb) = overrides[named] {
                return TerminalColor::Rgb(rgb.r, rgb.g, rgb.b);
            }
            match named {
                NamedColor::Background => TerminalColor::DefaultBackground,
                NamedColor::Foreground
                | NamedColor::BrightForeground
                | NamedColor::DimForeground
                | NamedColor::Cursor => TerminalColor::DefaultForeground,
                named
                    if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize)
                        .contains(&(named as usize)) =>
                {
                    TerminalColor::Indexed((named as usize - NamedColor::DimBlack as usize) as u8)
                }
                named => TerminalColor::Indexed(named as u8),
            }
        }
        Color::Indexed(index) => match overrides[usize::from(index)] {
            Some(rgb) => TerminalColor::Rgb(rgb.r, rgb.g, rgb.b),
            None => TerminalColor::Indexed(index),
        },
    }
}

#[cfg(unix)]
fn kill_session(session: libc::pid_t) {
    // A shell can move its jobs into separate process groups. Match the
    // controlling session before signaling each process.
    for pid in process_ids() {
        if pid > 0 && unsafe { libc::getsid(pid) } == session {
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
    unsafe { libc::kill(-session, libc::SIGKILL) };
}

#[cfg(target_os = "macos")]
fn process_ids() -> Vec<libc::pid_t> {
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let mut pids = vec![0; (count.max(0) as usize).saturating_add(256)];
    let bytes = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
    let written = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    pids.truncate(written.max(0) as usize);
    pids
}

#[cfg(all(unix, not(target_os = "macos")))]
fn process_ids() -> Vec<libc::pid_t> {
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .collect()
}
