//! Stateless rendering: every frame is a pure function of `&App`.

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState, Paragraph, Tabs, Wrap};
use ratatui::Frame;

use crate::app::{App, Screen};
use crate::detail::{palette, Detail};
use crate::fmt::{bar, human, truncate};

const TAGLINE: &str = "  local size x-ray for docker images & binaries";
const SELECTED_BG: Color = Color::Rgb(26, 38, 58);

pub fn render(frame: &mut Frame, app: &App) {
    let area = frame.area();
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(area);

    render_header(frame, header, app);

    let loading = app.loading.as_deref();
    match &app.screen {
        Screen::Images => render_images(frame, body, app, loading),
        Screen::Detail(detail) => render_detail(frame, body, detail),
    }

    render_footer(frame, footer, app);

    if app.show_help {
        render_help(frame, area);
    }
}

fn render_header(frame: &mut Frame, area: Rect, app: &App) {
    let (dot_text, dot_color) = if app.loading.is_some() {
        ("● busy", Color::Yellow)
    } else if app.docker_ok {
        ("● ready", Color::Green)
    } else {
        ("● docker offline", Color::Red)
    };
    let left_len = 5 + TAGLINE.chars().count();
    let pad = (area.width as usize).saturating_sub(left_len + dot_text.chars().count() + 1);

    let line = Line::from(vec![
        Span::styled(
            " xray",
            Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
        ),
        Span::styled(TAGLINE, Style::new().fg(Color::DarkGray)),
        Span::raw(" ".repeat(pad)),
        Span::styled(dot_text, Style::new().fg(dot_color)),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

fn render_footer(frame: &mut Frame, area: Rect, app: &App) {
    let width = area.width.saturating_sub(3) as usize;
    let line = if let Some(e) = app.error.as_deref() {
        Line::from(Span::styled(
            format!(" ! {}", truncate(e, width)),
            Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        ))
    } else if let Some(l) = app.loading.as_deref() {
        Line::from(Span::styled(
            format!(" {}", truncate(l, width)),
            Style::new().fg(Color::Yellow),
        ))
    } else {
        let keys = match &app.screen {
            Screen::Images => " ↑↓ move · Enter analyze · r refresh · ? help · q quit",
            Screen::Detail(_) => {
                " ↑↓ scroll · PgUp/PgDn page · Tab or 1-4 tabs · Esc back · ? help · q quit"
            }
        };
        Line::from(Span::styled(keys, Style::new().fg(Color::DarkGray)))
    };
    frame.render_widget(Paragraph::new(line), area);
}

// ---------------------------------------------------------------------------
// Images list
// ---------------------------------------------------------------------------

fn render_images(frame: &mut Frame, area: Rect, app: &App, loading: Option<&str>) {
    let block = Block::bordered()
        .border_style(Style::new().fg(Color::DarkGray))
        .title(Line::from(Span::styled(
            format!(" local docker images ({}) ", app.images.len()),
            Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
        )));
    let inner = block.inner(area);

    if app.images.is_empty() {
        frame.render_widget(block, area);
        let text = if let Some(l) = loading {
            format!(
                "{l}\n\nFirst call talks to the Docker daemon and can take a couple of seconds."
            )
        } else if !app.docker_ok {
            "Docker daemon is not reachable.\n\n\
             Start Docker Desktop (or set DOCKER_HOST), then press r to retry.\n\n\
             No Docker? Analyze a saved archive with `xray image <file.tar>`,\n\
             a binary with `xray binary <path>`, or look at sample data with `xray demo`."
                .to_string()
        } else {
            "No local images. Pull or build one, then press r to refresh.".to_string()
        };
        let lines: Vec<Line> = text
            .lines()
            .map(|l| Line::from(Span::raw(l.to_string())))
            .collect();
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .style(Style::new().fg(Color::Gray)),
            inner,
        );
        return;
    }

    let inner_w = inner.width as usize;
    let compact = inner_w < 80;
    let content_w = inner_w.saturating_sub(2); // highlight symbol column
    let max_size = app.images.iter().map(|i| i.size).max().unwrap_or(1).max(1);

    let rows: Vec<ListItem> = app
        .images
        .iter()
        .enumerate()
        .map(|(i, img)| {
            let color = palette(i);
            let mut spans: Vec<Span> = Vec::new();
            let mut used = 0usize;

            if compact {
                // marker handled by List; size + name only
                spans.push(Span::styled(
                    format!("{:>9}  ", human(img.size)),
                    Style::new().fg(Color::White),
                ));
                used += 9 + 2;
            } else {
                spans.push(Span::styled(
                    format!("{} ", bar(img.size as f64 / max_size as f64, 24)),
                    Style::new().fg(color),
                ));
                used += 24 + 1;
                spans.push(Span::styled(
                    format!("{:>10}  ", human(img.size)),
                    Style::new().fg(Color::White),
                ));
                used += 10 + 2;
                spans.push(Span::styled(
                    format!("{}  ", fmt_date(img.created)),
                    Style::new().fg(Color::DarkGray),
                ));
                used += 10 + 2;
                let containers = if img.containers > 0 {
                    format!("{}c", img.containers)
                } else {
                    "-".to_string()
                };
                spans.push(Span::styled(
                    format!("{:>5}  ", containers),
                    Style::new().fg(Color::DarkGray),
                ));
                used += 5 + 2;
            }

            let name_w = content_w.saturating_sub(used).max(8);
            spans.push(Span::styled(
                format!("{:<width$}", truncate(&img.name, name_w), width = name_w),
                Style::new()
                    .fg(color)
                    .add_modifier(Modifier::BOLD),
            ));
            ListItem::new(Line::from(spans))
        })
        .collect();

    let list = List::new(rows)
        .block(block)
        .highlight_symbol("▸ ")
        .highlight_style(Style::new().bg(SELECTED_BG).add_modifier(Modifier::BOLD));
    let mut state = ListState::default().with_selected(Some(app.selected));
    frame.render_stateful_widget(list, area, &mut state);
}

/// UTC date from unix seconds (Howard Hinnant's civil-from-days algorithm, no chrono needed).
fn fmt_date(ts: i64) -> String {
    let days = ts.div_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }) / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m0 = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + (if m0 <= 2 { 1 } else { 0 }), m0 as u32, d)
}

// ---------------------------------------------------------------------------
// Detail screen
// ---------------------------------------------------------------------------

fn render_detail(frame: &mut Frame, area: Rect, detail: &Detail) {
    let title_w = area.width.saturating_sub(3) as usize;
    let block = Block::bordered()
        .border_style(Style::new().fg(Color::DarkGray))
        .title(Line::from(Span::styled(
            format!(" {} ", truncate(&detail.title, title_w)),
            Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
        )));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 3 || inner.width < 10 {
        return;
    }

    let [sub_area, tabs_area, content_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
    ])
    .areas(inner);

    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            format!(
                " {}",
                truncate(&detail.subtitle, inner.width.saturating_sub(2) as usize)
            ),
            Style::new().fg(Color::Gray),
        ))),
        sub_area,
    );

    let titles: Vec<Line> = detail
        .tabs
        .iter()
        .map(|t| Line::from(Span::raw(format!(" {} ", t.title))))
        .collect();
    let tabs = Tabs::new(titles)
        .select(detail.tab)
        .highlight_style(
            Style::new()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )
        .divider(Span::styled("│", Style::new().fg(Color::DarkGray)));
    frame.render_widget(tabs, tabs_area);

    let lines = detail.cur_lines();
    let total = lines.len();
    let content_h = content_area.height as usize;
    let max_scroll = total.saturating_sub(1);
    let scroll = detail.scroll.min(max_scroll);

    let para = Paragraph::new(lines.to_vec()).scroll((scroll.min(u16::MAX as usize) as u16, 0));
    frame.render_widget(para, content_area);

    // Scroll position at the right edge of the tab row — never overlaps the content.
    if total > content_h {
        let label = format!(
            " {}-{} / {} ",
            scroll + 1,
            (scroll + content_h).min(total),
            total
        );
        let w = label.chars().count() as u16;
        if tabs_area.width > w + 24 {
            let r = Rect::new(tabs_area.x + tabs_area.width - w, tabs_area.y, w, 1);
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    label,
                    Style::new().fg(Color::DarkGray),
                ))),
                r,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Help overlay
// ---------------------------------------------------------------------------

const HELP: &[(&str, &str)] = &[
    ("↑/k  ↓/j", "move / scroll one line"),
    ("PgUp PgDn, Ctrl+U/D", "page up / page down"),
    ("Home End, g G", "jump to top / bottom"),
    ("Tab ←/→, Shift+Tab", "next / previous tab (detail)"),
    ("1 2 3 4", "jump straight to a tab (detail)"),
    ("Enter", "analyze the selected image"),
    ("Esc", "back to the list (quits from the list)"),
    ("r", "refresh the image list"),
    ("?", "toggle this help"),
    ("q  Ctrl+C", "quit"),
    ("", ""),
    ("CLI", "xray image <name|tar>  ·  xray binary <path>  ·  xray demo"),
];

fn render_help(frame: &mut Frame, area: Rect) {
    let width = area.width.saturating_sub(4).min(74);
    let height = (HELP.len() as u16 + 2).min(area.height);
    let popup = Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, popup);

    let lines: Vec<Line> = HELP
        .iter()
        .map(|(k, d)| {
            Line::from(vec![
                Span::styled(
                    format!(" {:<20}", k),
                    Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
                ),
                Span::raw(d.to_string()),
            ])
        })
        .collect();
    let block = Block::bordered()
        .title(Line::from(Span::styled(
            " keys ",
            Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
        )))
        .border_style(Style::new().fg(Color::Yellow))
        .style(Style::new().bg(Color::Black));
    frame.render_widget(
        Paragraph::new(lines)
            .block(block)
            .style(Style::new().bg(Color::Black)),
        popup,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(fmt_date(0), "1970-01-01");
        assert_eq!(fmt_date(86_399), "1970-01-01");
        assert_eq!(fmt_date(86_400), "1970-01-02");
        assert_eq!(fmt_date(1_700_000_000), "2023-11-14");
        assert_eq!(fmt_date(1_767_225_600), "2026-01-01");
    }
}
