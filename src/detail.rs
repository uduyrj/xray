//! Pre-built, styled, wrapped text for the detail screens.
//!
//! Everything is wrapped at construction time and rendered without Paragraph wrapping,
//! so scroll offsets always match visible lines.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use crate::fmt::{bar, human, percent, truncate};
use crate::model::{BinaryReport, Finding, ImageReport, Severity};

/// Text width budget for wrapped lines.
pub const WRAP: usize = 76;

pub struct Tab {
    pub title: String,
    pub lines: Vec<Line<'static>>,
}

pub struct Detail {
    pub title: String,
    pub subtitle: String,
    pub tabs: Vec<Tab>,
    pub tab: usize,
    pub scroll: usize,
}

impl Detail {
    pub fn cur_lines(&self) -> &[Line<'static>] {
        self.tabs
            .get(self.tab)
            .map(|t| t.lines.as_slice())
            .unwrap_or(&[])
    }

    pub fn next_tab(&mut self, dir: isize) {
        if self.tabs.is_empty() {
            return;
        }
        let n = self.tabs.len() as isize;
        self.tab = (((self.tab as isize + dir) % n + n) % n) as usize;
        self.scroll = 0;
    }

    pub fn scroll_by(&mut self, delta: isize) {
        let max = self.cur_lines().len().saturating_sub(1) as isize;
        let next = self.scroll as isize + delta;
        self.scroll = next.clamp(0, max.max(0)) as usize;
    }

    pub fn home(&mut self) {
        self.scroll = 0;
    }

    pub fn end(&mut self) {
        self.scroll = self.cur_lines().len().saturating_sub(1);
    }

    pub fn pgdn(&mut self, page: usize) {
        self.scroll_by(page.max(1) as isize);
    }

    pub fn pgup(&mut self, page: usize) {
        self.scroll_by(-(page.max(1) as isize));
    }
}

pub fn sev_color(s: Severity) -> Color {
    match s {
        Severity::High => Color::Red,
        Severity::Medium => Color::Yellow,
        Severity::Low => Color::Cyan,
        Severity::Info => Color::Gray,
    }
}

fn sev_label(s: Severity) -> &'static str {
    match s {
        Severity::High => "HIGH",
        Severity::Medium => "MED",
        Severity::Low => "LOW",
        Severity::Info => "INFO",
    }
}

pub fn palette(i: usize) -> Color {
    const P: [Color; 8] = [
        Color::Cyan,
        Color::Magenta,
        Color::Yellow,
        Color::Green,
        Color::LightBlue,
        Color::LightRed,
        Color::LightCyan,
        Color::LightMagenta,
    ];
    P[i % P.len()]
}

fn section(title: &str) -> Line<'static> {
    Line::from(Span::styled(
        title.to_string(),
        Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
    ))
}

/// Greedy word wrap on chars; words longer than `width` are hard-split.
pub fn wrap_str(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();

    for word in text.split_whitespace() {
        let mut w: String = word.to_string();
        loop {
            let cur_len = cur.chars().count();
            let avail = width.saturating_sub(if cur_len == 0 { 0 } else { cur_len + 1 });
            let wlen = w.chars().count();
            if wlen <= avail {
                if cur_len > 0 {
                    cur.push(' ');
                }
                cur.push_str(&w);
                break;
            }
            if cur_len > 0 {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            let piece: String = w.chars().take(width).collect();
            out.push(piece);
            w = w.chars().skip(width).collect();
            if w.is_empty() {
                break;
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn kv(label: &str, value: &str) -> Vec<Line<'static>> {
    let width = WRAP.saturating_sub(16);
    wrap_str(value, width)
        .into_iter()
        .enumerate()
        .map(|(i, part)| {
            if i == 0 {
                Line::from(vec![
                    Span::styled(
                        format!("{:<16}", label),
                        Style::new().fg(Color::DarkGray),
                    ),
                    Span::raw(part),
                ])
            } else {
                Line::from(vec![Span::raw(" ".repeat(16)), Span::raw(part)])
            }
        })
        .collect()
}

fn badge(s: Severity) -> Span<'static> {
    Span::styled(
        format!("[{}]", sev_label(s)),
        Style::new()
            .fg(Color::Black)
            .bg(sev_color(s))
            .add_modifier(Modifier::BOLD),
    )
}

fn approx_prefix(estimated: bool) -> &'static str {
    if estimated {
        "≈"
    } else {
        ""
    }
}

fn finding_block(f: &Finding, total: u64, out: &mut Vec<Line<'static>>) {
    let color = sev_color(f.severity);
    let mut head = vec![
        badge(f.severity),
        Span::raw(" "),
        Span::styled(
            f.title.clone(),
            Style::new().fg(color).add_modifier(Modifier::BOLD),
        ),
    ];
    if f.savings > 0 {
        head.push(Span::styled(
            format!(
                "  {}{} ({:.1}%)",
                approx_prefix(f.estimated),
                human(f.savings),
                percent(f.savings, total)
            ),
            Style::new().fg(Color::White),
        ));
    }
    out.push(Line::from(head));
    for l in wrap_str(&f.detail, WRAP.saturating_sub(4)) {
        out.push(Line::from(Span::raw(format!("    {l}"))));
    }
    let fix = format!("fix: {}", f.fix);
    for (i, l) in wrap_str(&fix, WRAP.saturating_sub(9)).into_iter().enumerate() {
        let prefix = if i == 0 { "    " } else { "         " };
        out.push(Line::from(Span::styled(
            format!("{prefix}{l}"),
            Style::new().fg(Color::Green),
        )));
    }
    out.push(Line::from(""));
}

/// Hints tab body shared by image and binary reports.
pub fn hints_lines(findings: &[Finding], total: u64, notes: &[String]) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();
    let potential: u64 = findings.iter().map(|f| f.savings).sum();
    let any_est = findings.iter().any(|f| f.estimated && f.savings > 0);

    if findings.is_empty() {
        out.push(Line::from(Span::styled(
            "No obvious waste found — nothing to cut by static rules.",
            Style::new().fg(Color::Green),
        )));
        out.push(Line::from(""));
    } else {
        out.push(Line::from(vec![
            Span::styled("potential: ", Style::new().fg(Color::DarkGray)),
            Span::styled(
                format!("{}{}", if any_est { "≈ " } else { "" }, human(potential)),
                Style::new().fg(Color::Green).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" ({:.1}% of {})", percent(potential, total), human(total)),
                Style::new().fg(Color::DarkGray),
            ),
        ]));
        for l in wrap_str(
            "Static heuristics: sizes are exact; whether you can remove a thing depends on what runs at runtime.",
            WRAP,
        ) {
            out.push(Line::from(Span::styled(l, Style::new().fg(Color::DarkGray))));
        }
        out.push(Line::from(""));
        for f in findings {
            finding_block(f, total, &mut out);
        }
    }

    if !notes.is_empty() {
        out.push(section("notes"));
        for n in notes {
            for l in wrap_str(&format!("- {n}"), WRAP) {
                out.push(Line::from(Span::styled(l, Style::new().fg(Color::Gray))));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Image report
// ---------------------------------------------------------------------------

pub fn image_detail(r: &ImageReport) -> Detail {
    let os = if r.os_name.is_empty() {
        "unknown distro"
    } else {
        r.os_name.as_str()
    };
    Detail {
        title: format!("xray: image {}", r.name),
        subtitle: format!("{}  ·  {}  ·  {}", r.os_arch, human(r.total), os),
        tabs: vec![
            Tab {
                title: "summary".to_string(),
                lines: image_summary(r),
            },
            Tab {
                title: format!("layers ({})", r.layers.len()),
                lines: image_layers(r),
            },
            Tab {
                title: "files".to_string(),
                lines: image_files(r),
            },
            Tab {
                title: format!("hints ({})", r.findings.len()),
                lines: hints_lines(&r.findings, r.total, &r.notes),
            },
        ],
        tab: 0,
        scroll: 0,
    }
}

fn image_summary(r: &ImageReport) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();
    let os = if r.os_name.is_empty() {
        "unknown distro".to_string()
    } else {
        r.os_name.clone()
    };
    out.extend(kv("image", &r.name));
    out.extend(kv("os / arch", &format!("{}  ({})", r.os_arch, os)));
    out.extend(kv(
        "uncompressed",
        &format!("{} across {} files", human(r.total), r.total_files),
    ));
    out.extend(kv("archive size", &human(r.compressed_total)));
    out.extend(kv(
        "hidden waste",
        &format!(
            "{} ({:.1}%) overwritten or deleted in later layers",
            human(r.hidden_waste),
            percent(r.hidden_waste, r.total)
        ),
    ));
    out.extend(kv("layers", &format!("{}", r.layers.len())));
    out.extend(kv("command", &r.cmd));
    out.extend(kv("workdir", &r.working_dir));
    out.extend(kv("user", &r.user));
    out.extend(kv("env vars", &format!("{}", r.env_count)));
    out.push(Line::from(""));

    // Layers: top 6 by size.
    let mut layers: Vec<&crate::model::LayerInfo> = r.layers.iter().collect();
    layers.sort_by(|a, b| b.size.cmp(&a.size));
    let max_l = layers.first().map(|l| l.size).unwrap_or(1).max(1);
    out.push(section("largest layers"));
    let count = layers.len().min(6);
    for (rank, l) in layers.iter().take(count).enumerate() {
        let color = palette(l.index);
        let label = if l.created_by.is_empty() {
            "(no history)".to_string()
        } else {
            l.created_by.clone()
        };
        out.push(Line::from(vec![
            Span::styled(
                format!("#{:<2} ", l.index),
                Style::new().fg(color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                bar(l.size as f64 / max_l as f64, 20),
                Style::new().fg(color),
            ),
            Span::raw(" "),
            Span::styled(
                format!("{:>9} {:>5.1}%  ", human(l.size), percent(l.size, r.total)),
                Style::new().fg(Color::White),
            ),
            Span::styled(
                truncate(&label, WRAP.saturating_sub(49)),
                Style::new().fg(Color::DarkGray),
            ),
        ]));
        let _ = rank;
    }
    if layers.len() > count {
        out.push(Line::from(Span::styled(
            format!("... and {} smaller layers — see the layers tab", layers.len() - count),
            Style::new().fg(Color::DarkGray),
        )));
    }
    out.push(Line::from(""));

    // Directories: top 8.
    if !r.top_dirs.is_empty() {
        let max_d = r.top_dirs.first().map(|d| d.size).unwrap_or(1).max(1);
        out.push(section("largest directories"));
        for (i, d) in r.top_dirs.iter().take(8).enumerate() {
            let color = palette(i);
            out.push(Line::from(vec![
                Span::raw(format!("{:<34} ", truncate(&d.path, 34))),
                Span::styled(
                    bar(d.size as f64 / max_d as f64, 20),
                    Style::new().fg(color),
                ),
                Span::raw(" "),
                Span::styled(
                    format!("{:>9} {:>5.1}%", human(d.size), percent(d.size, r.total)),
                    Style::new().fg(Color::White),
                ),
            ]));
        }
        out.push(Line::from(""));
    }

    if !r.findings.is_empty() {
        out.push(section("top hints"));
        for f in r.findings.iter().take(3) {
            let mut spans = vec![
                badge(f.severity),
                Span::raw(" "),
                Span::styled(
                    f.title.clone(),
                    Style::new().fg(sev_color(f.severity)),
                ),
            ];
            if f.savings > 0 {
                spans.push(Span::raw(format!(
                    "  {}{}",
                    approx_prefix(f.estimated),
                    human(f.savings)
                )));
            }
            out.push(Line::from(spans));
        }
        out.push(Line::from(Span::styled(
            "→ Tab switches to hints for details and fixes",
            Style::new().fg(Color::DarkGray),
        )));
    }
    out
}

fn image_layers(r: &ImageReport) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();
    out.push(Line::from(Span::styled(
        format!(
            "{} layers  ·  {} uncompressed  ·  {} in archive",
            r.layers.len(),
            human(r.total),
            human(r.compressed_total)
        ),
        Style::new().fg(Color::DarkGray),
    )));
    out.push(Line::from(""));

    let max = r.layers.iter().map(|l| l.size).max().unwrap_or(1).max(1);
    for l in &r.layers {
        let color = palette(l.index);
        out.push(Line::from(vec![
            Span::styled(
                format!("[#{:<2}] ", l.index),
                Style::new().fg(color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                bar(l.size as f64 / max as f64, 20),
                Style::new().fg(color),
            ),
            Span::raw(" "),
            Span::styled(format!("{:>9}", human(l.size)), Style::new().fg(Color::White)),
            Span::styled(
                format!(" {:>5.1}%", percent(l.size, r.total)),
                Style::new().fg(Color::Gray),
            ),
            Span::styled(
                format!("  archive {}", human(l.compressed)),
                Style::new().fg(Color::DarkGray),
            ),
            Span::styled(
                format!("  · {} files", l.files),
                Style::new().fg(Color::DarkGray),
            ),
            Span::styled(
                format!("  · id {}", l.id),
                Style::new().fg(Color::DarkGray),
            ),
        ]));

        if !l.created_by.is_empty() {
            let parts = wrap_str(&l.created_by, WRAP.saturating_sub(7));
            for part in parts.iter().take(3) {
                out.push(Line::from(Span::styled(
                    format!("       {part}"),
                    Style::new().fg(Color::Gray),
                )));
            }
        }
        if !l.top_dirs.is_empty() {
            let joined = l
                .top_dirs
                .iter()
                .map(|(d, s)| format!("{} {}", d, human(*s)))
                .collect::<Vec<_>>()
                .join("  ·  ");
            for part in wrap_str(&format!("dirs: {joined}"), WRAP.saturating_sub(7)) {
                out.push(Line::from(Span::styled(
                    format!("       {part}"),
                    Style::new().fg(Color::DarkGray),
                )));
            }
        }
        out.push(Line::from(""));
    }
    out
}

fn image_files(r: &ImageReport) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();
    out.push(Line::from(Span::styled(
        format!(
            "top {} of {} files by size (uncompressed)  ·  L<n> = layer where the file lives",
            r.top_files.len(),
            r.total_files
        ),
        Style::new().fg(Color::DarkGray),
    )));
    out.push(Line::from(""));
    let path_w = WRAP.saturating_sub(16);
    for f in &r.top_files {
        let color = palette(f.layer);
        out.push(Line::from(vec![
            Span::styled(format!("L{:<2} ", f.layer), Style::new().fg(color)),
            Span::styled(format!("{:>9}  ", human(f.size)), Style::new().fg(Color::White)),
            Span::raw(truncate(&f.path, path_w)),
        ]));
    }
    out
}

// ---------------------------------------------------------------------------
// Binary report
// ---------------------------------------------------------------------------

pub fn binary_detail(r: &BinaryReport) -> Detail {
    let arch_part = if r.bits == 0 {
        r.format.clone()
    } else {
        format!("{} {}-bit {}", r.format, r.bits, r.arch)
    };
    Detail {
        title: format!("xray: binary {}", r.path),
        subtitle: format!("{}  ·  {}  ·  {}", arch_part, r.kind, human(r.file_size)),
        tabs: vec![
            Tab {
                title: "summary".to_string(),
                lines: binary_summary(r),
            },
            Tab {
                title: format!("sections ({})", r.sections.len()),
                lines: binary_sections(r),
            },
            Tab {
                title: format!("libraries ({})", r.libraries.len()),
                lines: binary_libraries(r),
            },
            Tab {
                title: format!("hints ({})", r.findings.len()),
                lines: hints_lines(&r.findings, r.file_size, &r.notes),
            },
        ],
        tab: 0,
        scroll: 0,
    }
}

fn category_bar(
    name: &str,
    size: u64,
    total: u64,
    frac: f64,
    color: Color,
) -> Line<'static> {
    Line::from(vec![
        Span::raw(format!("{:<15} ", truncate(name, 15))),
        Span::styled(bar(frac, 22), Style::new().fg(color)),
        Span::raw(" "),
        Span::styled(format!("{:>9}", human(size)), Style::new().fg(Color::White)),
        Span::styled(
            format!(" {:>5.1}%", percent(size, total)),
            Style::new().fg(Color::Gray),
        ),
    ])
}

fn binary_summary(r: &BinaryReport) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();
    out.extend(kv("file", &r.path));
    if r.bits == 0 {
        out.extend(kv("format", &format!("{}  ·  {}", r.format, r.kind)));
    } else {
        out.extend(kv(
            "format",
            &format!("{} {}-bit {}  ·  {}", r.format, r.bits, r.arch, r.kind),
        ));
    }
    out.extend(kv("size", &human(r.file_size)));
    out.extend(kv("runtime", &r.runtime));
    if r.entry != 0 {
        out.extend(kv("entry point", &format!("0x{:x}", r.entry)));
    }
    if let Some(i) = &r.interpreter {
        out.extend(kv("interpreter", i));
    }
    if let Some(s) = &r.soname {
        out.extend(kv("soname", s));
    }
    out.extend(kv("libraries", &format!("{} linked", r.libraries.len())));
    let potential: u64 = r.findings.iter().map(|f| f.savings).sum();
    out.extend(kv(
        "findings",
        &format!("{}  ·  up to ~{} potential", r.findings.len(), human(potential)),
    ));
    out.push(Line::from(""));

    let max = r.categories.iter().map(|(_, v)| *v).max().unwrap_or(0).max(1);
    if !r.categories.is_empty() {
        out.push(section("composition (on-disk bytes)"));
        for (i, (cat, size)) in r.categories.iter().enumerate() {
            out.push(category_bar(
                cat,
                *size,
                r.file_size,
                *size as f64 / max as f64,
                palette(i),
            ));
        }
        if r.unaccounted > 0 {
            out.push(category_bar(
                "headers/pad",
                r.unaccounted,
                r.file_size,
                r.unaccounted as f64 / max as f64,
                Color::DarkGray,
            ));
        }
        out.push(Line::from(""));
    }

    if !r.findings.is_empty() {
        out.push(section("top hints"));
        for f in r.findings.iter().take(3) {
            let mut spans = vec![
                badge(f.severity),
                Span::raw(" "),
                Span::styled(f.title.clone(), Style::new().fg(sev_color(f.severity))),
            ];
            if f.savings > 0 {
                spans.push(Span::raw(format!(
                    "  {}{}",
                    approx_prefix(f.estimated),
                    human(f.savings)
                )));
            }
            out.push(Line::from(spans));
        }
        out.push(Line::from(Span::styled(
            "→ Tab switches to hints for details and fixes",
            Style::new().fg(Color::DarkGray),
        )));
    }
    out
}

fn binary_sections(r: &BinaryReport) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();
    if r.sections.is_empty() {
        out.push(Line::from(Span::styled(
            "No section table for this format yet — see notes in the hints tab.",
            Style::new().fg(Color::Gray),
        )));
        return out;
    }
    out.push(Line::from(Span::styled(
        format!(
            "{} sections, sorted by on-disk size  ·  {} total",
            r.sections.len(),
            human(r.file_size)
        ),
        Style::new().fg(Color::DarkGray),
    )));
    out.push(Line::from(""));

    let max = r.sections.first().map(|s| s.size).unwrap_or(1).max(1);
    for (i, s) in r.sections.iter().take(48).enumerate() {
        let color = palette(i);
        out.push(Line::from(vec![
            Span::raw(format!("{:<24} ", truncate(&s.name, 24))),
            Span::styled(
                bar(s.size as f64 / max as f64, 16),
                Style::new().fg(color),
            ),
            Span::raw(" "),
            Span::styled(format!("{:>9}", human(s.size)), Style::new().fg(Color::White)),
            Span::styled(
                format!(" {:>5.1}%  ", percent(s.size, r.file_size)),
                Style::new().fg(Color::Gray),
            ),
            Span::styled(s.category.to_string(), Style::new().fg(Color::DarkGray)),
        ]));
    }
    if r.sections.len() > 48 {
        out.push(Line::from(Span::styled(
            format!("... and {} smaller sections", r.sections.len() - 48),
            Style::new().fg(Color::DarkGray),
        )));
    }
    if r.unaccounted > 0 {
        out.push(Line::from(""));
        out.push(category_bar(
            "headers/pad",
            r.unaccounted,
            r.file_size,
            r.unaccounted as f64 / max as f64,
            Color::DarkGray,
        ));
    }
    out
}

fn binary_libraries(r: &BinaryReport) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();
    if r.libraries.is_empty() {
        out.push(Line::from(Span::styled(
            "No dynamic libraries listed — statically linked, or the format does not expose imports.",
            Style::new().fg(Color::Gray),
        )));
        out.push(Line::from(""));
        out.push(Line::from(Span::styled(
            "Statically linked binaries cannot drop 'unused' libraries without linker tricks; focus on strip/LTO/unwind.",
            Style::new().fg(Color::DarkGray),
        )));
        return out;
    }
    out.push(Line::from(Span::styled(
        format!("{} dynamic dependencies", r.libraries.len()),
        Style::new().fg(Color::DarkGray),
    )));
    out.push(Line::from(""));
    for (i, lib) in r.libraries.iter().enumerate() {
        out.push(Line::from(vec![
            Span::styled(format!("{:>3}  ", i + 1), Style::new().fg(Color::DarkGray)),
            Span::raw(truncate(lib, WRAP.saturating_sub(5))),
        ]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_keeps_words() {
        let lines = wrap_str("the quick brown fox jumps over the lazy dog", 12);
        assert!(lines.iter().all(|l| l.chars().count() <= 12));
        let joined = lines.join(" ");
        assert_eq!(joined, "the quick brown fox jumps over the lazy dog");
    }

    #[test]
    fn wrap_hard_splits_long_words() {
        let lines = wrap_str("abcdefghijklmnop", 8);
        assert_eq!(lines, vec!["abcdefgh".to_string(), "ijklmnop".to_string()]);
    }

    #[test]
    fn scroll_clamps() {
        let mut d = Detail {
            title: "t".into(),
            subtitle: "s".into(),
            tabs: vec![
                Tab {
                    title: "a".into(),
                    lines: vec![Line::from("1"), Line::from("2"), Line::from("3")],
                },
                Tab {
                    title: "b".into(),
                    lines: vec![Line::from("x")],
                },
            ],
            tab: 0,
            scroll: 0,
        };
        d.scroll_by(100);
        assert_eq!(d.scroll, 2);
        d.scroll_by(-100);
        assert_eq!(d.scroll, 0);
        d.next_tab(1);
        assert_eq!(d.tab, 1);
        d.scroll_by(50);
        assert_eq!(d.scroll, 0, "single-line tab cannot scroll");
        d.next_tab(1);
        assert_eq!(d.tab, 0, "tabs wrap around");
    }
}
