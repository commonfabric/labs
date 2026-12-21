use crossterm::event::{self, Event, KeyCode as K, KeyEventKind};
use fabric_ui_host::Session;
use ratatui::{
    backend::TestBackend,
    prelude::*,
    widgets::{Block, Padding, Paragraph, Wrap},
};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    path::Path,
    sync::mpsc,
    thread,
    time::Duration,
};
fn string<'a>(n: &'a Value, k: &str) -> &'a str {
    n[k].as_str().unwrap_or("")
}
fn children(n: &Value) -> &[Value] {
    n["children"].as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn binding<'a>(n: &'a Value, key: &str) -> Option<&'a Value> {
    if !string(n, "action").is_empty() && string(n, "key") == key {
        return Some(n);
    }
    children(n).iter().find_map(|c| binding(c, key))
}
fn enabled(node: &Value) -> bool {
    node["kind"] == "tui-button" && !string(node, "action").is_empty()
}
fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .collect()
}
fn line(n: &Value) -> Vec<Line<'static>> {
    let style = string(n, "style");
    let color = match style {
        "gold" => Color::LightYellow,
        "active" | "accent" => Color::LightCyan,
        _ => Color::Reset,
    };
    let title = clean(string(n, "text"));
    let marker = if style == "active" {
        "› "
    } else if string(n, "kind") == "tui-button" {
        "  "
    } else {
        ""
    };
    title
        .lines()
        .enumerate()
        .map(|(i, s)| {
            if i == 0 {
                Line::from(format!("{marker}{s}")).fg(color)
            } else {
                Line::from(s.to_owned()).dark_gray()
            }
        })
        .collect()
}
// Keep focus by key when a new activity frame reorders the list.
#[derive(Default)]
struct Navigation {
    focus: Option<String>,
    digits: Option<String>,
}
fn list(n: &Value) -> Option<&[Value]> {
    if n["kind"] == "tui-pane" && n["style"] == "list" {
        return Some(children(n));
    }
    children(n).iter().find_map(list)
}
impl Navigation {
    fn index(&self, items: &[Value]) -> usize {
        self.focus
            .as_ref()
            .and_then(|key| items.iter().position(|n| n["key"] == key.as_str()))
            .or_else(|| items.iter().position(|n| n["style"] == "active"))
            .unwrap_or(0)
    }
}
type Draft = Option<(String, String)>;
fn draw(
    f: &mut Frame,
    area: Rect,
    n: &Value,
    draft: &Draft,
    scroll: u16,
    nav: &Navigation,
    visible: &mut Option<String>,
) {
    let items = children(n);
    match string(n, "kind") {
        "tui-stack" | "tui-split" => {
            let dir = if n["kind"] == "tui-stack" {
                Direction::Vertical
            } else {
                Direction::Horizontal
            };
            let rects = Layout::default()
                .direction(dir)
                .constraints(items.iter().map(|c| {
                    let size = c["size"].as_u64().unwrap_or(0);
                    if size == 0 {
                        Constraint::Fill(1)
                    } else {
                        Constraint::Length(size.min(4096) as u16)
                    }
                }))
                .split(area);
            for (child, r) in items.iter().zip(rects.iter()) {
                draw(f, *r, child, draft, scroll, nav, visible)
            }
        }
        "trusted-tui-button" => {
            let body = format!("{}     {}", string(n, "style"), string(n, "text"));
            let badge = string(n, "reviewBadge");
            if badge.is_empty() {
                return;
            }
            let panel = Block::bordered().title(format!(" {badge} ")).cyan();
            f.render_widget(
                Paragraph::new(
                    if area.width >= 78
                        && area.height >= 3
                        && Line::from(body.as_str()).width() + 2 <= usize::from(area.width)
                    {
                        *visible = Some(string(n, "action").to_owned());
                        body
                    } else {
                        "Enlarge to review".into()
                    },
                )
                .block(panel),
                area,
            );
        }
        "tui-pane" if n["style"] == "list" => {
            let visible = usize::from(area.height.saturating_sub(2) / 2).max(1);
            let pos = nav.index(items);
            let start = pos
                .saturating_sub(visible / 2)
                .min(items.len().saturating_sub(visible));
            let mut rows = Vec::new();
            for (i, c) in items.iter().enumerate().skip(start).take(visible) {
                let text = clean(string(c, "text"));
                let mut parts = text.lines();
                let marker = if pos == i { "›" } else { " " };
                let title = Line::from(format!("{} {}", marker, parts.next().unwrap_or_default()));
                rows.push(if i == pos {
                    title.black().on_light_cyan()
                } else {
                    title
                });
                rows.push(Line::from(parts.last().unwrap_or_default().to_owned()).dark_gray());
            }
            let title = nav
                .digits
                .as_ref()
                .map(|d| format!(" Open #{}▏ ", d))
                .unwrap_or_else(|| format!(" {} ", clean(string(n, "text"))));
            f.render_widget(
                Paragraph::new(rows).block(Block::bordered().title(title)),
                area,
            );
        }
        "tui-pane" => {
            let mut rows = vec![];
            for c in items {
                if c["kind"] == "tui-button" && string(c, "action").is_empty() {
                    continue;
                }
                rows.extend(line(c));
                rows.push(Line::default());
            }
            let block = Block::bordered()
                .title(format!(" {} ", clean(string(n, "text"))))
                .padding(Padding::horizontal(1));
            f.render_widget(
                Paragraph::new(rows)
                    .block(block)
                    .wrap(Wrap { trim: true })
                    .scroll((scroll, 0)),
                area,
            );
        }
        "tui-input" if draft.as_ref().is_some_and(|(k, _)| k == string(n, "key")) => {
            let s = &draft.as_ref().unwrap().1;
            f.render_widget(
                Paragraph::new(format!("> {}▏", clean(s)))
                    .yellow()
                    .wrap(Wrap { trim: false }),
                area,
            )
        }
        "tui-text" | "tui-button" | "tui-input" => {
            f.render_widget(Paragraph::new(line(n)).wrap(Wrap { trim: false }), area)
        }
        _ => f.render_widget(Paragraph::new("Unsupported control").red(), area),
    }
}
fn content(f: &mut Frame, screen: &Value) -> Rect {
    let notice = if screen["status"] == "stored" {
        Some("Stored snapshot")
    } else {
        screen["actionError"].as_str()
    };
    let Some(message) = notice else {
        return f.area();
    };
    let [header, body] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(f.area());
    f.render_widget(Paragraph::new(message).yellow(), header);
    body
}

fn main() -> io::Result<()> {
    let a: Vec<_> = std::env::args().collect();
    let app = a.get(1).expect("Pass a registered source");
    let stream = Session::open(Path::new(".."))?.surface(app, "terminal")?;
    let mut screen = stream.next()?;
    if a.len() > 2 {
        if a[2] == "--press" {
            let node =
                binding(&screen["root"], &a[3]).ok_or(io::Error::other("Missing binding"))?;
            if node["kind"] == "trusted-tui-button" {
                return Err(io::Error::other("Review requires a displayed control"));
            }
            stream.send(node, a.get(4).map(String::as_str).unwrap_or(""))?;
            screen = stream.next()?;
        }
        let watch = a[2] == "--watch";
        let (tx, rx) = mpsc::channel();
        if watch {
            thread::spawn(move || {
                for line in io::stdin().lock().lines().map_while(Result::ok) {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            });
        }
        loop {
            let mut term = Terminal::new(TestBackend::new(86, 22)).unwrap();
            let mut visible = None;
            term.draw(|f| {
                let area = content(f, &screen);
                draw(
                    f,
                    area,
                    &screen["root"],
                    &None,
                    0,
                    &Navigation::default(),
                    &mut visible,
                )
            })
            .unwrap();
            let image = term
                .backend()
                .buffer()
                .content
                .chunks(86)
                .map(|row| {
                    row.iter()
                        .map(|c| c.symbol())
                        .collect::<String>()
                        .trim_end()
                        .to_string()
                })
                .collect::<Vec<_>>()
                .join("\n");
            if !watch {
                println!("{image}");
                return Ok(());
            }
            println!("{}", json!(image));
            io::stdout().flush()?;
            loop {
                if let Ok(line) = rx.try_recv() {
                    if line == "quit" {
                        return Ok(());
                    }
                    let (key, text) = line.split_once(' ').unwrap_or((&line, ""));
                    let node =
                        binding(&screen["root"], key).ok_or(io::Error::other("Missing key"))?;
                    if node["kind"] == "trusted-tui-button" {
                        if visible.as_deref() == node["action"].as_str() {
                            stream.confirm(node, string(node, "reviewSurface"))?;
                        }
                    } else {
                        stream.send(node, text)?;
                    }
                }
                match stream.frames.recv_timeout(Duration::from_millis(20)) {
                    Ok(next) => {
                        screen = next;
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return Err(io::Error::other("Subscription closed"));
                    }
                    _ => (),
                }
            }
        }
    }
    ratatui::run(|t| {
        let mut draft: Draft = None;
        let mut scroll = 0;
        let mut nav = Navigation::default();
        loop {
            match stream.frames.try_recv() {
                Ok(next) => {
                    if draft.as_ref().is_some_and(|(key, _)| {
                        let previous = binding(&screen["root"], key);
                        let current = binding(&next["root"], key);
                        previous.map(|n| (&n["value"], &n["action"]))
                            != current.map(|n| (&n["value"], &n["action"]))
                    }) {
                        draft = None;
                    }
                    screen = next;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err(io::Error::other("Subscription closed"));
                }
                _ => (),
            }
            let root = &screen["root"];
            let mut visible = None;
            let drawn = t
                .draw(|f| {
                    let area = content(f, &screen);
                    draw(f, area, root, &draft, scroll, &nav, &mut visible)
                })?
                .area;
            if !event::poll(Duration::from_millis(50))? {
                continue;
            }
            let Event::Key(k) = event::read()? else {
                continue;
            };
            if k.kind == KeyEventKind::Release {
                continue;
            }
            if let Some((key, text)) = &mut draft {
                match k.code {
                    K::Esc => draft = None,
                    K::Char(c) if text.chars().count() < 500 => text.push(c),
                    K::Backspace => {
                        text.pop();
                    }
                    K::Enter if k.kind == KeyEventKind::Press && !text.trim().is_empty() => {
                        stream.send(binding(root, key).unwrap(), text)?;
                        draft = None;
                        scroll = 0;
                    }
                    _ => (),
                }
                continue;
            }
            if let Some(items) = list(root).filter(|a| !a.is_empty()) {
                if let Some(digits) = &mut nav.digits {
                    match k.code {
                        K::Esc => nav.digits = None,
                        K::Backspace => {
                            digits.pop();
                        }
                        K::Char(c) if c.is_ascii_digit() && digits.len() < 16 => digits.push(c),
                        K::Enter if k.kind == KeyEventKind::Press => {
                            if let Some(item) = items
                                .iter()
                                .find(|n| n["key"] == digits.as_str() && enabled(n))
                            {
                                stream.send(item, "")?;
                                nav = Navigation::default();
                                scroll = 0;
                            }
                        }
                        _ => (),
                    }
                    continue;
                }
                let i = nav.index(items);
                match k.code {
                    K::Up | K::Down | K::Home | K::End => {
                        let j = match k.code {
                            K::Up => i.saturating_sub(1),
                            K::Down => (i + 1).min(items.len() - 1),
                            K::Home => 0,
                            _ => items.len() - 1,
                        };
                        nav.focus = Some(string(&items[j], "key").to_owned());
                        continue;
                    }
                    K::Enter if k.kind == KeyEventKind::Press && enabled(&items[i]) => {
                        stream.send(&items[i], "")?;
                        nav.focus = None;
                        scroll = 0;
                        continue;
                    }
                    K::Char('#') => {
                        nav.digits = Some(String::new());
                        continue;
                    }
                    K::Char(c)
                        if c.is_ascii_digit()
                            && items.iter().any(|n| string(n, "key").len() > 1) =>
                    {
                        nav.digits = Some(c.to_string());
                        continue;
                    }
                    _ => (),
                }
            }
            match k.code {
                K::Char('q') => return Ok(()),
                K::PageDown => scroll = scroll.saturating_add(5),
                K::PageUp => scroll = scroll.saturating_sub(5),
                K::Char(ch) if k.kind == KeyEventKind::Press => {
                    if let Some(n) = binding(root, &ch.to_string()) {
                        if n["kind"] == "trusted-tui-button"
                            && (visible.as_deref() != n["action"].as_str()
                                || t.size()? != drawn.as_size())
                        {
                            continue;
                        }
                        if n["kind"] == "tui-input" {
                            draft = Some((ch.to_string(), String::new()));
                        } else {
                            if n["kind"] == "trusted-tui-button" {
                                stream.confirm(n, string(n, "reviewSurface"))?;
                            } else {
                                stream.send(n, "")?;
                            }
                            scroll = 0;
                        }
                    }
                }
                _ => (),
            }
        }
    })
}

#[test]
fn review_requires_space_in_the_rendered_pane() -> Result<(), Box<dyn std::error::Error>> {
    let mut terminal = Terminal::new(TestBackend::new(120, 24))?;
    for (width, badge, expected) in [
        (35, "Checked", None),
        (82, "", None),
        (82, "Checked", Some("review")),
    ] {
        let root = json!({
            "kind":"tui-split",
            "children":[
                {"kind":"trusted-tui-button", "size":width, "reviewBadge":badge, "text":"Lock", "style":"Keep 20%", "action":"review"},
                {"kind":"tui-text", "text":"Details"}
            ]
        });
        let mut visible = None;
        terminal.draw(|f| {
            draw(
                f,
                f.area(),
                &root,
                &None,
                0,
                &Navigation::default(),
                &mut visible,
            );
        })?;
        assert_eq!(visible.as_deref(), expected);
    }
    Ok(())
}
