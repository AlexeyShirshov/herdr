use super::*;

const TAB_SCROLL_BUTTON_WIDTH: u16 = 3;
const MIN_TAB_STRIP_WIDTH: u16 =
    MIN_TAB_WIDTH + NEW_TAB_WIDTH + TAB_SCROLL_BUTTON_WIDTH.saturating_mul(2);

pub(crate) fn render_tab_bar(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    tab_scroll: &mut usize,
    reveal_focused_tab: &mut bool,
    tab_drag_insert_index: Option<usize>,
    hits: &mut ShellHitMap,
) {
    let palette = &config.palette;
    buffer.set_style(area, Style::default().bg(palette.panel_bg));
    let tabs = snapshot
        .tabs
        .iter()
        .filter(|tab| Some(tab.workspace_id.as_str()) == snapshot.focused_workspace_id.as_deref())
        .collect::<Vec<_>>();
    let desired_widths = tabs
        .iter()
        .map(|tab| {
            let label = tab_label(tab);
            display_width(&label).saturating_add(4).max(MIN_TAB_WIDTH)
        })
        .collect::<Vec<_>>();
    let content = tab_bar_content_area(snapshot, area);
    let mouse_chrome = config.mouse_capture;
    let new_tab_width = if mouse_chrome { NEW_TAB_WIDTH } else { 0 };
    let desired_total = desired_widths
        .iter()
        .copied()
        .fold(0_u16, u16::saturating_add)
        .saturating_add(tabs.len().saturating_sub(1).min(u16::MAX as usize) as u16)
        .saturating_add(new_tab_width);
    let overflow =
        desired_total > content.width && (!mouse_chrome || content.width >= MIN_TAB_STRIP_WIDTH);
    let available = if overflow && mouse_chrome {
        content
            .width
            .saturating_sub(NEW_TAB_WIDTH)
            .saturating_sub(TAB_SCROLL_BUTTON_WIDTH.saturating_mul(2))
    } else {
        content.width.saturating_sub(new_tab_width)
    };
    let max_scroll = max_tab_scroll(&desired_widths, available);
    if !overflow {
        *tab_scroll = 0;
    } else if *reveal_focused_tab {
        if let Some(focused) = tabs.iter().position(|tab| tab.focused) {
            *tab_scroll = centered_tab_scroll(focused, &desired_widths, available).min(max_scroll);
        }
    } else {
        *tab_scroll = (*tab_scroll).min(max_scroll);
    }
    *reveal_focused_tab = false;

    let mut x = content.x;
    let tab_right = if overflow && mouse_chrome {
        hits.tab_scroll_left = Rect::new(
            content.x,
            content.y,
            TAB_SCROLL_BUTTON_WIDTH.min(content.width),
            1,
        );
        put_text(
            buffer,
            hits.tab_scroll_left.x,
            content.y,
            hits.tab_scroll_left.width,
            " < ",
            Style::default()
                .fg(if *tab_scroll > 0 {
                    palette.overlay1
                } else {
                    palette.overlay0
                })
                .bg(palette.surface0),
        );
        x = hits.tab_scroll_left.right();
        content
            .right()
            .saturating_sub(NEW_TAB_WIDTH + TAB_SCROLL_BUTTON_WIDTH)
    } else {
        content.right().saturating_sub(new_tab_width)
    };

    let mut first_visible = None;
    let mut last_visible = None;
    for (index, tab) in tabs.iter().enumerate().skip(*tab_scroll) {
        let name = tab_label(tab);
        let desired = desired_widths[index];
        let remaining = tab_right.saturating_sub(x);
        let width = desired.min(remaining);
        if width == 0 {
            break;
        }
        let rect = Rect::new(x, area.y, width, 1);
        let style = if tab.focused {
            let base = Style::default()
                .fg(panel_contrast_fg(palette))
                .bg(palette.accent);
            if tab.custom_label {
                base.add_modifier(Modifier::BOLD)
            } else {
                base
            }
        } else if tab.custom_label {
            Style::default().fg(palette.overlay1).bg(palette.surface0)
        } else {
            Style::default().fg(palette.overlay0).bg(palette.surface0)
        };
        let padding = width.saturating_sub(display_width(&name));
        let left = padding / 2;
        let text = format!(
            "{empty:left$}{name}{empty:right_padding$}",
            empty = "",
            left = left as usize,
            right_padding = padding.saturating_sub(left) as usize,
        );
        put_text(buffer, rect.x, rect.y, rect.width, &text, style);
        hits.tabs.push((rect, tab.tab_id.clone()));
        first_visible.get_or_insert(index);
        last_visible = Some(index);
        x = x.saturating_add(width + 1);
        if width < desired {
            break;
        }
    }

    if overflow && mouse_chrome {
        hits.tab_scroll_right = Rect::new(tab_right, area.y, TAB_SCROLL_BUTTON_WIDTH, 1);
        let can_scroll_right = *tab_scroll < max_scroll;
        put_text(
            buffer,
            hits.tab_scroll_right.x,
            area.y,
            hits.tab_scroll_right.width,
            " > ",
            Style::default()
                .fg(if can_scroll_right {
                    palette.overlay1
                } else {
                    palette.overlay0
                })
                .bg(palette.surface0),
        );
        hits.new_tab = Rect::new(
            hits.tab_scroll_right.right(),
            area.y,
            content
                .right()
                .saturating_sub(hits.tab_scroll_right.right())
                .min(NEW_TAB_WIDTH),
            1,
        );
    } else if mouse_chrome {
        hits.new_tab = Rect::new(
            x.min(content.right()),
            area.y,
            content.right().saturating_sub(x).min(NEW_TAB_WIDTH),
            1,
        );
    }
    if mouse_chrome {
        put_text(
            buffer,
            hits.new_tab.x,
            area.y,
            hits.new_tab.width,
            " + ",
            Style::default().fg(palette.overlay1).bg(palette.panel_bg),
        );
    }

    if first_visible.is_some_and(|index| index > 0) {
        let ellipsis_x = if hits.tab_scroll_left.width > 0 {
            hits.tab_scroll_left.right()
        } else {
            content.x
        };
        put_text(
            buffer,
            ellipsis_x,
            area.y,
            u16::from(ellipsis_x < content.right()),
            "…",
            Style::default().fg(palette.overlay0),
        );
    }
    if last_visible.is_some_and(|index| index + 1 < tabs.len()) {
        let ellipsis_x = if hits.tab_scroll_right.width > 0 {
            hits.tab_scroll_right.x.saturating_sub(1)
        } else {
            content.right().saturating_sub(1)
        };
        put_text(
            buffer,
            ellipsis_x,
            area.y,
            u16::from(ellipsis_x >= content.x && ellipsis_x < content.right()),
            "…",
            Style::default().fg(palette.overlay0),
        );
    }

    if let Some(insert_index) = tab_drag_insert_index {
        if let Some(indicator_x) = tab_drop_indicator_x(hits, &tabs, insert_index) {
            put_text(
                buffer,
                indicator_x.min(content.right().saturating_sub(1)),
                area.y,
                1,
                "│",
                Style::default().fg(palette.accent),
            );
        }
    }
    render_tab_bar_status(buffer, area, snapshot, palette);
}

fn apply_sgr_parameters(params: &str, base: Style, style: &mut Style) {
    if !params
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b';')
    {
        return;
    }
    let numbers: Vec<i64> = if params.is_empty() {
        vec![0]
    } else {
        params
            .split(';')
            .map(|part| part.parse::<i64>().unwrap_or(0))
            .collect()
    };
    let mut index = 0;
    while index < numbers.len() {
        let code = numbers[index];
        match code {
            0 => *style = base,
            1 => *style = style.add_modifier(Modifier::BOLD),
            2 => *style = style.add_modifier(Modifier::DIM),
            3 => *style = style.add_modifier(Modifier::ITALIC),
            4 => *style = style.add_modifier(Modifier::UNDERLINED),
            5 => *style = style.add_modifier(Modifier::SLOW_BLINK),
            6 => *style = style.add_modifier(Modifier::RAPID_BLINK),
            22 => *style = style.remove_modifier(Modifier::BOLD | Modifier::DIM),
            23 => *style = style.remove_modifier(Modifier::ITALIC),
            24 => *style = style.remove_modifier(Modifier::UNDERLINED),
            25 => *style = style.remove_modifier(Modifier::SLOW_BLINK | Modifier::RAPID_BLINK),
            30..=37 | 90..=97 => {
                use ratatui::style::Color;
                let color = match code {
                    30 => Color::Black,
                    31 => Color::Red,
                    32 => Color::Green,
                    33 => Color::Yellow,
                    34 => Color::Blue,
                    35 => Color::Magenta,
                    36 => Color::Cyan,
                    37 => Color::Gray,
                    90 => Color::DarkGray,
                    91 => Color::LightRed,
                    92 => Color::LightGreen,
                    93 => Color::LightYellow,
                    94 => Color::LightBlue,
                    95 => Color::LightMagenta,
                    96 => Color::LightCyan,
                    _ => Color::White,
                };
                *style = style.fg(color);
            }
            39 => style.fg = base.fg,
            38 | 48 => {
                // Extended colors: only foreground is applied; background
                // parameters are consumed but ignored (panel background).
                let foreground = code == 38;
                match numbers.get(index + 1).copied() {
                    Some(5) => {
                        if foreground {
                            if let Some(&value) = numbers.get(index + 2) {
                                *style = style
                                    .fg(ratatui::style::Color::Indexed(value.clamp(0, 255) as u8));
                            }
                        }
                        index += 2;
                    }
                    Some(2) => {
                        if foreground {
                            if let (Some(&r), Some(&g), Some(&b)) = (
                                numbers.get(index + 2),
                                numbers.get(index + 3),
                                numbers.get(index + 4),
                            ) {
                                *style = style.fg(ratatui::style::Color::Rgb(
                                    r.clamp(0, 255) as u8,
                                    g.clamp(0, 255) as u8,
                                    b.clamp(0, 255) as u8,
                                ));
                            }
                        }
                        index += 4;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        index += 1;
    }
}

/// Parses SGR escape sequences in custom tab-bar command text into
/// styled spans on top of `base`. Non-SGR escape sequences and other
/// control characters are dropped; plain text yields a single span.
fn tab_status_spans(text: &str, base: Style) -> Vec<(String, Style)> {
    let chars: Vec<char> = text.chars().collect();
    let mut spans = Vec::new();
    let mut current = String::new();
    let mut style = base;
    let mut index = 0;
    while index < chars.len() {
        let character = chars[index];
        if character != '\x1b' {
            if !character.is_control() {
                current.push(character);
            }
            index += 1;
            continue;
        }
        let Some(&next) = chars.get(index + 1) else {
            break;
        };
        if next == '[' {
            let mut end = index + 2;
            let mut params = String::new();
            while end < chars.len() && ('\x20'..='\x3f').contains(&chars[end]) {
                params.push(chars[end]);
                end += 1;
            }
            if end >= chars.len() {
                break;
            }
            let final_character = chars[end];
            if ('\x40'..='\x7e').contains(&final_character) {
                if final_character == 'm' {
                    if !current.is_empty() {
                        spans.push((std::mem::take(&mut current), style));
                    }
                    apply_sgr_parameters(&params, base, &mut style);
                }
                index = end + 1;
            } else {
                index = end;
            }
            continue;
        }
        if next == ']' {
            let mut end = index + 2;
            while end < chars.len() {
                if chars[end] == '\x07' {
                    end += 1;
                    break;
                }
                if chars[end] == '\x1b' && chars.get(end + 1) == Some(&'\\') {
                    end += 2;
                    break;
                }
                end += 1;
            }
            index = end;
            continue;
        }
        let mut end = index + 1;
        while end < chars.len() && ('\x20'..='\x2f').contains(&chars[end]) {
            end += 1;
        }
        if end < chars.len() && ('\x30'..='\x7e').contains(&chars[end]) {
            end += 1;
        }
        index = end;
    }
    if !current.is_empty() {
        spans.push((current, style));
    }
    spans
}

fn tab_status_visible_width(text: &str) -> u16 {
    tab_status_spans(text, Style::default())
        .iter()
        .fold(0u16, |width, (span, _style)| {
            width.saturating_add(display_width(span))
        })
}

pub(crate) fn tab_bar_status_width(snapshot: &ClientShellSnapshot) -> u16 {
    let content = snapshot.tab_bar_right.iter().fold(0u16, |width, segment| {
        width.saturating_add(tab_status_visible_width(&segment.text))
    });
    let separators = snapshot.tab_bar_right.len().saturating_sub(1);
    content.saturating_add(
        display_width(&snapshot.tab_bar_right_separator)
            .saturating_mul(separators.min(u16::MAX as usize) as u16),
    )
}

fn tab_bar_status_area(snapshot: &ClientShellSnapshot, area: Rect) -> Option<Rect> {
    let width = tab_bar_status_width(snapshot);
    if width == 0 {
        return None;
    }
    let reserved = width.saturating_add(1);
    (area.width.saturating_sub(reserved) >= MIN_TAB_STRIP_WIDTH)
        .then(|| Rect::new(area.right().saturating_sub(width), area.y, width, 1))
}

fn tab_bar_content_area(snapshot: &ClientShellSnapshot, area: Rect) -> Rect {
    let reserved = tab_bar_status_area(snapshot, area)
        .map(|status| status.width.saturating_add(1))
        .unwrap_or(0);
    Rect {
        width: area.width.saturating_sub(reserved),
        ..area
    }
}

fn render_tab_bar_status(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    palette: &Palette,
) {
    let Some(status) = tab_bar_status_area(snapshot, area) else {
        return;
    };
    let separator_width = display_width(&snapshot.tab_bar_right_separator);
    let mut x = status.x;
    for (index, segment) in snapshot.tab_bar_right.iter().enumerate() {
        if index > 0 && separator_width > 0 {
            put_text(
                buffer,
                x,
                area.y,
                separator_width,
                &snapshot.tab_bar_right_separator,
                Style::default().fg(palette.overlay0).bg(palette.panel_bg),
            );
            x = x.saturating_add(separator_width);
        }
        let width = tab_status_visible_width(&segment.text);
        let style = if segment.accent {
            Style::default()
                .fg(panel_contrast_fg(palette))
                .bg(palette.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(palette.overlay1).bg(palette.panel_bg)
        };
        let mut remaining = width;
        for (span_text, span_style) in tab_status_spans(&segment.text, style) {
            if remaining == 0 {
                break;
            }
            let span_width = display_width(&span_text).min(remaining);
            if span_width > 0 {
                put_text(buffer, x, area.y, span_width, &span_text, span_style);
            }
            x = x.saturating_add(span_width);
            remaining = remaining.saturating_sub(span_width);
        }
    }
}

fn tab_drop_indicator_x(
    hits: &ShellHitMap,
    tabs: &[&ClientShellTab],
    insert_index: usize,
) -> Option<u16> {
    let visible = hits
        .tabs
        .iter()
        .filter_map(|(rect, tab_id)| {
            tabs.iter()
                .position(|tab| tab.tab_id == *tab_id)
                .map(|index| (index, *rect))
        })
        .collect::<Vec<_>>();
    let (first_index, first_rect) = *visible.first()?;
    let (last_index, last_rect) = *visible.last()?;
    if insert_index == 0 {
        return Some(if first_index == 0 {
            first_rect.x
        } else {
            hits.tab_scroll_left.right()
        });
    }
    if let Some((_, rect)) = visible.iter().find(|(index, _)| *index == insert_index) {
        return Some(rect.x.saturating_sub(1));
    }
    if insert_index >= tabs.len() {
        return Some(if last_index + 1 >= tabs.len() {
            last_rect.right()
        } else {
            hits.tab_scroll_right.x.saturating_sub(1)
        });
    }
    None
}

fn centered_tab_scroll(focused: usize, widths: &[u16], available: u16) -> usize {
    let mut best = focused;
    let mut best_distance = u16::MAX;
    for start in 0..=focused {
        let before = widths
            .iter()
            .copied()
            .enumerate()
            .skip(start)
            .take(focused.saturating_sub(start))
            .fold(0u16, |width, (_, tab)| width.saturating_add(tab + 1));
        if before >= available {
            continue;
        }
        let focused_width = widths[focused].min(available.saturating_sub(before));
        let center = before.saturating_mul(2).saturating_add(focused_width);
        let distance = center.abs_diff(available);
        if distance <= best_distance {
            best_distance = distance;
            best = start;
        }
    }
    best
}

fn max_tab_scroll(widths: &[u16], available: u16) -> usize {
    let Some((&last, preceding)) = widths.split_last() else {
        return 0;
    };
    let mut start = preceding.len();
    let mut used = u32::from(last);
    // Keep the longest fully visible suffix, not merely a sliver of the last tab.
    // An oversized last tab must still be reachable at the start of the strip.
    for width in preceding.iter().rev() {
        let required = used + 1 + u32::from(*width);
        if required > u32::from(available) {
            break;
        }
        used = required;
        start -= 1;
    }
    start
}

fn tab_label(tab: &ClientShellTab) -> String {
    if tab.zoomed {
        format!("{} Z", tab.label)
    } else {
        tab.label.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{max_tab_scroll, tab_status_spans, tab_status_visible_width};

    #[test]
    fn tab_status_sgr_colors_only_the_styled_span() {
        use ratatui::style::{Color, Modifier, Style};
        let base = Style::default().fg(Color::Gray);
        let spans = tab_status_spans("\x1b[33m\u{f0a0}\x1b[0m Disk", base);
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].0, "\u{f0a0}");
        assert_eq!(spans[0].1.fg, Some(Color::Yellow));
        assert_eq!(spans[1].0, " Disk");
        assert_eq!(spans[1].1.fg, Some(Color::Gray));
        assert!(!spans[1].1.add_modifier.contains(Modifier::BOLD));
        // Plain text is a single base-styled span, as before.
        let plain = tab_status_spans("Disk", base);
        assert_eq!(plain, vec![("Disk".to_owned(), base)]);
        assert_eq!(tab_status_visible_width("\x1b[33m\u{f0a0}\x1b[0m Disk"), 6);
    }

    #[test]
    fn tab_status_sgr_blink_bold_and_extended_colors() {
        use ratatui::style::{Color, Modifier, Style};
        let base = Style::default().fg(Color::Gray);
        let spans = tab_status_spans("\x1b[5;31mX\x1b[0mY", base);
        assert_eq!(spans[0].0, "X");
        assert_eq!(spans[0].1.fg, Some(Color::Red));
        assert!(spans[0].1.add_modifier.contains(Modifier::SLOW_BLINK));
        assert_eq!(spans[1].0, "Y");
        assert!(!spans[1].1.add_modifier.contains(Modifier::SLOW_BLINK));

        let spans = tab_status_spans("\x1b[1;38;5;171mA\x1b[38;2;1;2;3mB\x1b[39mC", base);
        assert_eq!(spans[0].1.fg, Some(Color::Indexed(171)));
        assert!(spans[0].1.add_modifier.contains(Modifier::BOLD));
        assert_eq!(spans[1].1.fg, Some(Color::Rgb(1, 2, 3)));
        assert!(spans[1].1.add_modifier.contains(Modifier::BOLD));
        assert_eq!(spans[2].1.fg, Some(Color::Gray));

        // Bright basic color and unknown/malformed sequences are safe.
        let spans = tab_status_spans("\x1b[92mG\x1b[999mH\x1b[31", base);
        assert_eq!(spans[0].1.fg, Some(Color::LightGreen));
        assert_eq!(spans[1].0, "H");
    }

    #[test]
    fn trailing_scroll_limit_accounts_for_full_widths_and_separators() {
        for (widths, available, expected) in [
            (&[][..], 0, 0),
            (&[8, 13][..], 0, 1),
            (&[8, 13][..], 1, 1),
            (&[8, 13][..], 12, 1),
            (&[8, 13][..], 21, 1),
            (&[8, 13][..], 22, 0),
            (&[8, 13][..], 30, 0),
            (&[8, u16::MAX][..], u16::MAX, 1),
        ] {
            assert_eq!(
                max_tab_scroll(widths, available),
                expected,
                "widths={widths:?}, available={available}"
            );
        }
    }
}
