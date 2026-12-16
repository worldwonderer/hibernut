//! Terminal UI: browse, search, read, archive and restore sessions.
//!
//! Keys: ↑↓/jk move · / search · Tab filter · Enter read · a archive ·
//! r restore · b back up · q quit

use crate::engine::{no_progress, Engine, RestoreOpts};
use crate::index::{Filter, SessionRow, State};
use crate::transcript::Role;
use crate::util::{ago, human_bytes};
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::{
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap},
    DefaultTerminal, Frame,
};

const FILTERS: [&str; 4] = ["全部", "在本机", "已归档", "可归档"];

struct Ui {
    engine: Engine,
    rows: Vec<SessionRow>,
    list: ListState,
    filter: usize,
    query: String,
    typing: bool,
    reading: Option<Vec<Line<'static>>>,
    scroll: u16,
    status: String,
    confirm: Option<(char, String)>,
}

pub fn run() -> Result<()> {
    let mut engine = Engine::open()?;
    engine.scan(&no_progress)?;
    let mut ui = Ui {
        engine,
        rows: vec![],
        list: ListState::default(),
        filter: 0,
        query: String::new(),
        typing: false,
        reading: None,
        scroll: 0,
        status: "↑↓ 选择 · / 搜索 · Tab 切换 · Enter 阅读 · a 归档 · r 放回 · b 备份 · q 退出".into(),
        confirm: None,
    };
    ui.reload()?;
    let mut term = ratatui::init();
    let r = ui.event_loop(&mut term);
    ratatui::restore();
    r
}

impl Ui {
    fn reload(&mut self) -> Result<()> {
        self.rows = if self.filter == 3 {
            let days = self.engine.cfg.auto_archive_days.unwrap_or(7) as i64;
            self.engine.archive_candidates(days * 86_400_000)?
        } else {
            let f = Filter {
                states: match self.filter {
                    1 => vec![State::Local],
                    2 => vec![State::Archived],
                    _ => vec![],
                },
                query: Some(self.query.clone()).filter(|q| !q.is_empty()),
                limit: Some(1000),
                ..Default::default()
            };
            self.engine.index.list_sessions(&f)?.0
        };
        if self.rows.is_empty() {
            self.list.select(None);
        } else {
            let i = self.list.selected().unwrap_or(0).min(self.rows.len() - 1);
            self.list.select(Some(i));
        }
        Ok(())
    }

    fn selected(&self) -> Option<&SessionRow> {
        self.list.selected().and_then(|i| self.rows.get(i))
    }

    fn event_loop(&mut self, term: &mut DefaultTerminal) -> Result<()> {
        loop {
            term.draw(|f| self.draw(f))?;
            let Event::Key(k) = event::read()? else { continue };
            if k.kind != KeyEventKind::Press {
                continue;
            }
            if let Some((action, key)) = self.confirm.take() {
                if matches!(k.code, KeyCode::Char('y') | KeyCode::Enter) {
                    self.status = "处理中…".into();
                    term.draw(|f| self.draw(f))?;
                    self.status = match self.act(action, &key) {
                        Ok(s) => s,
                        Err(e) => format!("✗ {e:#}"),
                    };
                    self.reload()?;
                } else {
                    self.status = "已取消".into();
                }
                continue;
            }
            if self.typing {
                match k.code {
                    KeyCode::Esc => {
                        self.typing = false;
                        self.query.clear();
                        self.reload()?;
                    }
                    KeyCode::Enter => self.typing = false,
                    KeyCode::Backspace => {
                        self.query.pop();
                        self.reload()?;
                    }
                    KeyCode::Char(c) => {
                        self.query.push(c);
                        self.reload()?;
                    }
                    _ => {}
                }
                continue;
            }
            if self.reading.is_some() {
                match k.code {
                    KeyCode::Esc | KeyCode::Char('q') | KeyCode::Left | KeyCode::Char('h') => self.reading = None,
                    KeyCode::Down | KeyCode::Char('j') => self.scroll = self.scroll.saturating_add(1),
                    KeyCode::Up | KeyCode::Char('k') => self.scroll = self.scroll.saturating_sub(1),
                    KeyCode::PageDown | KeyCode::Char(' ') => self.scroll = self.scroll.saturating_add(20),
                    KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(20),
                    _ => {}
                }
                continue;
            }
            match k.code {
                KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => return Ok(()),
                KeyCode::Down | KeyCode::Char('j') => self.list.select_next(),
                KeyCode::Up | KeyCode::Char('k') => self.list.select_previous(),
                KeyCode::Tab => {
                    self.filter = (self.filter + 1) % FILTERS.len();
                    self.list.select(Some(0));
                    self.reload()?;
                }
                KeyCode::Char('/') => self.typing = true,
                KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                    if let Some(r) = self.selected().cloned() {
                        match self.engine.transcript(&r.key, None) {
                            Ok((_, turns)) => {
                                let mut lines = vec![];
                                for t in turns.into_iter().filter(|t| t.role != Role::Tool) {
                                    let (who, color) = match t.role {
                                        Role::User => ("你", Color::Rgb(217, 119, 87)),
                                        _ => ("AI", Color::Rgb(59, 111, 224)),
                                    };
                                    lines.push(Line::from(Span::styled(who, Style::default().fg(color).add_modifier(Modifier::BOLD))));
                                    for l in crate::util::clip(&t.text, 6000).lines() {
                                        lines.push(Line::from(l.to_string()));
                                    }
                                    lines.push(Line::from(""));
                                }
                                self.reading = Some(lines);
                                self.scroll = 0;
                            }
                            Err(e) => self.status = format!("✗ {e:#}"),
                        }
                    }
                }
                KeyCode::Char('a') => {
                    if let Some(r) = self.selected().cloned() {
                        if r.state == State::Local {
                            self.confirm = Some(('a', r.key.clone()));
                            self.status = format!("归档「{}」，释放 {}？先备份校验再移走。y 确认", r.meta.title, human_bytes(r.size));
                        } else {
                            self.status = "这个会话不在本机，不用归档".into();
                        }
                    }
                }
                KeyCode::Char('r') => {
                    if let Some(r) = self.selected().cloned() {
                        if r.state != State::Local {
                            self.confirm = Some(('r', r.key.clone()));
                            self.status = format!("把「{}」放回到 {}？y 确认", r.meta.title, r.agent.name());
                        } else {
                            self.status = "这个会话已经在本机".into();
                        }
                    }
                }
                KeyCode::Char('b') => {
                    self.confirm = Some(('b', String::new()));
                    self.status = "现在备份所有有变化的会话？y 确认".into();
                }
                _ => {}
            }
        }
    }

    fn act(&mut self, action: char, key: &str) -> Result<String> {
        match action {
            'a' => {
                let rep = self.engine.archive(&[key.to_string()], crate::engine::ArchiveMode::Keep, false, &no_progress)?;
                if let Some(k) = rep.skipped_in_use.first() {
                    return Ok(format!("{k} 正在使用中，先不归档"));
                }
                if let Some((_, why)) = rep.skipped_other.first() {
                    anyhow::bail!("{why}");
                }
                Ok(format!("✓ 已归档，释放 {}", human_bytes(rep.freed)))
            }
            'r' => {
                let rep = self.engine.restore(key, &RestoreOpts::default())?;
                Ok(match rep.resume {
                    Some(c) => format!("✓ 已放回。继续对话：{c}"),
                    None => "✓ 已放回".into(),
                })
            }
            'b' => {
                let rep = self.engine.backup(None, "manual", &no_progress)?;
                Ok(format!("✓ 备份了 {} 个会话，新数据 {}", rep.snapshots, human_bytes(rep.new_bytes)))
            }
            _ => Ok(String::new()),
        }
    }

    fn draw(&mut self, f: &mut Frame) {
        let gray = Style::default().fg(Color::Rgb(142, 142, 147));
        let outer = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Min(3), Constraint::Length(1)])
            .split(f.area());
        let mut tabs = vec![Span::styled(" hibernut ", Style::default().add_modifier(Modifier::BOLD)), Span::raw(" ")];
        for (i, name) in FILTERS.iter().enumerate() {
            let st = if i == self.filter { Style::default().add_modifier(Modifier::REVERSED) } else { gray };
            tabs.push(Span::styled(format!(" {name} "), st));
            tabs.push(Span::raw(" "));
        }
        if self.typing || !self.query.is_empty() {
            tabs.push(Span::raw(format!("  搜索：{}{}", self.query, if self.typing { "▏" } else { "" })));
        }
        f.render_widget(Paragraph::new(Line::from(tabs)), outer[0]);

        if let Some(lines) = &self.reading {
            let title = self.selected().map(|r| r.meta.title.clone()).unwrap_or_default();
            let p = Paragraph::new(lines.clone())
                .block(Block::default().borders(Borders::ALL).title(format!(" {title} ")))
                .wrap(Wrap { trim: false })
                .scroll((self.scroll, 0));
            f.render_widget(p, outer[1]);
        } else {
            let items: Vec<ListItem> = self
                .rows
                .iter()
                .map(|r| {
                    let (mark, color) = match r.agent {
                        crate::agents::AgentKind::Claude => ("C", Color::Rgb(217, 119, 87)),
                        crate::agents::AgentKind::Codex => (">", Color::Rgb(110, 110, 115)),
                        crate::agents::AgentKind::Agy => ("A", Color::Rgb(59, 111, 224)),
                    };
                    let state = match r.state {
                        State::Local => String::new(),
                        State::Remote => format!(" · {}", self.engine.device_label(&r.device)),
                        s => format!(" · {}", s.label()),
                    };
                    ListItem::new(Line::from(vec![
                        Span::styled(format!(" {mark} "), Style::default().fg(color).add_modifier(Modifier::BOLD)),
                        Span::raw(crate::util::clip(&r.meta.title, 60)),
                        Span::styled(format!("  {} · {} · {}{}", r.meta.project_name(), human_bytes(r.size), ago(r.mtime), state), gray),
                    ]))
                })
                .collect();
            let list = List::new(items)
                .block(Block::default().borders(Borders::ALL).title(format!(" {} 个会话 ", self.rows.len())))
                .highlight_style(Style::default().bg(Color::Rgb(230, 230, 234)).fg(Color::Black));
            f.render_stateful_widget(list, outer[1], &mut self.list);
        }
        f.render_widget(Paragraph::new(self.status.clone()).style(gray), outer[2]);
    }
}
