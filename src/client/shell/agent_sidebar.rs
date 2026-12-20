use std::collections::HashMap;

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::Line,
    widgets::{Paragraph, Widget},
};

use super::*;

pub(super) struct AgentRow {
    pub(super) pane_id: String,
    pub(super) status: crate::api::schema::AgentStatus,
    pub(super) focused: bool,
    pub(super) rows: Vec<Vec<crate::ui::ResolvedToken>>,
    pub(super) has_agent_tabs: bool,
    pub(super) tabs_expanded: bool,
    pub(super) navigate_selected: bool,
    pub(super) tab_children: Vec<AgentTabChildRow>,
}

pub(super) struct AgentTabChildRow {
    pub(super) target: AgentTabChildTarget,
    pub(super) branch: &'static str,
    pub(super) glyph: char,
    pub(super) state: crate::protocol::ClientShellAgentTabState,
    pub(super) active: bool,
    pub(super) navigate_selected: bool,
    pub(super) title: String,
}

pub(super) fn ordered_agent_pane_ids(
    snapshot: &ClientShellSnapshot,
    sort: crate::config::AgentPanelSortConfig,
) -> Vec<String> {
    if snapshot.agent_view_label.is_some() {
        return snapshot
            .agent_order
            .iter()
            .filter(|pane_id| {
                snapshot
                    .agents
                    .iter()
                    .any(|agent| agent.pane_id == pane_id.as_str())
            })
            .cloned()
            .collect();
    }
    let mut agents = snapshot.agents.iter().collect::<Vec<_>>();
    if sort == crate::config::AgentPanelSortConfig::Priority {
        agents.sort_by_key(|agent| {
            (
                std::cmp::Reverse(status_priority(agent.agent_status)),
                std::cmp::Reverse(agent.state_change_seq),
            )
        });
    }
    agents
        .into_iter()
        .map(|agent| agent.pane_id.clone())
        .collect()
}

pub(super) fn render_agent_panel(
    buffer: &mut Buffer,
    area: Rect,
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    agent_scroll: &mut usize,
    agent_tabs_collapsed: &std::collections::HashSet<String>,
    navigate_agent_target: Option<&super::state::AgentNavigationTarget>,
    working_phase: usize,
    hits: &mut ShellHitMap,
) {
    if !render_agent_panel_header(
        buffer,
        area,
        snapshot.agent_view_label.as_deref(),
        config,
        hits,
    ) {
        return;
    }

    let rows = agent_rows(
        snapshot,
        config,
        None,
        agent_tabs_collapsed,
        true,
        navigate_agent_target,
        working_phase,
    );
    render_agent_list(
        buffer,
        area,
        &rows,
        snapshot
            .agent_view_label
            .as_ref()
            .map(|_| " no matching agents"),
        config,
        agent_scroll,
        hits,
        |row| row.rows.len() + row.tab_children.len(),
        |buffer, rect, row, hits| {
            let parent_height = (row.rows.len().max(1) as u16).min(rect.height);
            hits.agents.push((
                Rect::new(rect.x, rect.y, rect.width, parent_height),
                row.pane_id.clone(),
            ));
            if row.has_agent_tabs && rect.height > 0 {
                hits.agent_tab_toggles
                    .push((Rect::new(rect.x, rect.y, 2, 1), row.pane_id.clone()));
            }
            if let Some(close_rect) = agent_close_button_rect(rect) {
                hits.agent_close_buttons
                    .push((close_rect, row.pane_id.clone()));
            }
            for (index, child) in row.tab_children.iter().enumerate() {
                let line = parent_height as usize + index;
                if line < rect.height as usize {
                    hits.agent_tab_children.push((
                        Rect::new(rect.x, rect.y + line as u16, rect.width, 1),
                        child.target.clone(),
                    ));
                }
            }
            render_agent_row(buffer, rect, row, config, working_phase, true);
        },
    );
}

pub(super) fn render_agent_panel_header(
    buffer: &mut Buffer,
    area: Rect,
    agent_view_label: Option<&str>,
    config: &ClientShellConfig,
    hits: &mut ShellHitMap,
) -> bool {
    if area.height == 0 {
        return false;
    }
    put_text(
        buffer,
        area.x,
        area.y,
        area.width,
        &"─".repeat(area.width as usize),
        Style::default().fg(config.palette.surface_dim),
    );
    if area.height < 2 {
        return false;
    }
    put_text(
        buffer,
        area.x,
        area.y + 1,
        area.width,
        " agents",
        Style::default()
            .fg(config.palette.overlay0)
            .add_modifier(Modifier::BOLD),
    );
    let sort_label = agent_view_label.unwrap_or(match config.agent_panel_sort {
        crate::config::AgentPanelSortConfig::Spaces => "grouped",
        crate::config::AgentPanelSortConfig::Priority => "priority",
    });
    let sort_width = display_width(sort_label).min(area.width as usize) as u16;
    let sort_rect = Rect::new(
        area.right().saturating_sub(sort_width),
        area.y + 1,
        sort_width,
        1,
    );
    hits.agent_sort_toggle = if config.mouse_capture && agent_view_label.is_none() {
        sort_rect
    } else {
        Rect::default()
    };
    put_text(
        buffer,
        sort_rect.x,
        sort_rect.y,
        sort_rect.width,
        sort_label,
        Style::default()
            .fg(if agent_view_label.is_some() {
                config.palette.accent
            } else {
                config.palette.overlay0
            })
            .add_modifier(Modifier::BOLD),
    );
    true
}

pub(super) fn render_agent_list<T>(
    buffer: &mut Buffer,
    area: Rect,
    rows: &[T],
    empty_message: Option<&str>,
    config: &ClientShellConfig,
    agent_scroll: &mut usize,
    hits: &mut ShellHitMap,
    row_lines: impl Fn(&T) -> usize,
    mut render_row: impl FnMut(&mut Buffer, Rect, &T, &mut ShellHitMap),
) {
    let body = Rect::new(
        area.x,
        area.y.saturating_add(3),
        area.width,
        area.height.saturating_sub(3),
    );
    hits.agent_body = body;
    if body.is_empty() || rows.is_empty() {
        *agent_scroll = 0;
        if let Some(message) = empty_message.filter(|_| !body.is_empty()) {
            put_text(
                buffer,
                body.x,
                body.y,
                body.width,
                message,
                Style::default()
                    .fg(config.palette.overlay0)
                    .add_modifier(Modifier::DIM),
            );
        }
        return;
    }

    let row_heights = rows
        .iter()
        .map(|row| row_lines(row).max(1).min(u16::MAX as usize) as u16)
        .collect::<Vec<_>>();
    let gaps = rows
        .iter()
        .enumerate()
        .map(|(index, _)| {
            if index + 1 < rows.len() {
                config.agents.row_gap
            } else {
                0
            }
        })
        .collect::<Vec<_>>();
    let metrics =
        super::scroll::list_scroll_metrics(&row_heights, &gaps, body.height, *agent_scroll);
    hits.agent_max_scroll = metrics.max_offset_from_bottom;
    hits.agent_scroll_metrics = Some(metrics);
    *agent_scroll = metrics
        .max_offset_from_bottom
        .saturating_sub(metrics.offset_from_bottom);
    let show_scrollbar = metrics.max_offset_from_bottom > 0 && body.width > 1;
    let content_width = body.width.saturating_sub(u16::from(show_scrollbar));
    let mut y = body.y;
    for (index, row) in rows.iter().enumerate().skip(*agent_scroll) {
        let height = row_heights[index].min(body.height);
        if y.saturating_add(height) > body.bottom() {
            break;
        }
        let rect = Rect::new(body.x, y, content_width, height);
        render_row(buffer, rect, row, hits);
        y = y
            .saturating_add(height)
            .saturating_add(if index + 1 < rows.len() {
                config.agents.row_gap
            } else {
                0
            });
    }

    if show_scrollbar {
        let track = Rect::new(body.right().saturating_sub(1), body.y, 1, body.height);
        hits.agent_scrollbar = track;
        super::scroll::render_list_scrollbar(buffer, track, metrics, &config.palette);
    }
}

pub(super) fn agent_rows(
    snapshot: &ClientShellSnapshot,
    config: &ClientShellConfig,
    machine: Option<&str>,
    agent_tabs_collapsed: &std::collections::HashSet<String>,
    include_agent_tabs: bool,
    navigate_agent_target: Option<&super::state::AgentNavigationTarget>,
    working_phase: usize,
) -> Vec<AgentRow> {
    ordered_agent_pane_ids(snapshot, config.agent_panel_sort)
        .into_iter()
        .filter_map(|pane_id| {
            agent_row(
                snapshot,
                &pane_id,
                config,
                machine,
                agent_tabs_collapsed,
                include_agent_tabs,
                navigate_agent_target,
                working_phase,
            )
        })
        .collect()
}

pub(super) fn agent_row(
    snapshot: &ClientShellSnapshot,
    pane_id: &str,
    config: &ClientShellConfig,
    machine: Option<&str>,
    agent_tabs_collapsed: &std::collections::HashSet<String>,
    include_agent_tabs: bool,
    navigate_agent_target: Option<&super::state::AgentNavigationTarget>,
    working_phase: usize,
) -> Option<AgentRow> {
    let agent = snapshot
        .agents
        .iter()
        .find(|agent| agent.pane_id == pane_id)?;
    let workspace = snapshot
        .workspaces
        .iter()
        .find(|workspace| workspace.workspace_id == agent.workspace_id)?;
    let tab = snapshot.tabs.iter().find(|tab| tab.tab_id == agent.tab_id);
    let pane = snapshot
        .panes
        .iter()
        .find(|pane| pane.pane_id == agent.pane_id);
    let tab_count = snapshot
        .tabs
        .iter()
        .filter(|candidate| candidate.workspace_id == agent.workspace_id)
        .count();
    let tab_label = tab
        .filter(|tab| tab_count > 1 || tab.custom_label)
        .map(|tab| tab.label.as_str());
    let agent_label = agent
        .display_agent
        .as_deref()
        .or(agent.name.as_deref())
        .or(agent.agent.as_deref())
        .or(agent.title.as_deref());
    let labels = agent
        .state_labels
        .iter()
        .cloned()
        .collect::<HashMap<_, _>>();
    let tokens = agent.tokens.iter().cloned().collect::<HashMap<_, _>>();
    // OpenCode tab children exist only for the local panel (never remote
    // endpoints) and only from two open root tabs up.
    let agent_tabs = if include_agent_tabs {
        agent
            .agent_tabs
            .as_ref()
            .filter(|tabs| tabs.tabs.len() >= 2)
    } else {
        None
    };
    let has_agent_tabs = agent_tabs.is_some();
    let tabs_expanded = has_agent_tabs && !agent_tabs_collapsed.contains(pane_id);
    let effective_status = if has_agent_tabs {
        // Parent status aggregates all tabs (blocked > working > idle)
        // in both expanded and collapsed form; unknown-only (including
        // done, which arrives as unknown) keeps the stock panel status.
        aggregate_tab_status(agent_tabs.expect("checked above")).unwrap_or(agent.agent_status)
    } else {
        agent.agent_status
    };
    let state_text = labels
        .get(status_text(effective_status))
        .map(String::as_str)
        .unwrap_or_else(|| sidebar_status_text(effective_status));
    let canonical_agent = agent
        .agent
        .as_deref()
        .and_then(crate::detect::parse_agent_label);
    let rows = crate::ui::sidebar_agent_rows(
        &config.agents,
        crate::ui::AgentTokenContext {
            machine,
            workspace: &workspace.label,
            tab: tab_label,
            pane: agent
                .title
                .as_deref()
                .or_else(|| pane.and_then(|pane| pane.label.as_deref())),
            agent_label,
            terminal_title: agent.terminal_title.as_deref(),
            terminal_title_stripped: agent.terminal_title_stripped.as_deref(),
            canonical_agent,
            tokens: &tokens,
        },
        state_text,
    );
    let mut tab_children = if tabs_expanded {
        build_tab_children(agent_tabs.expect("checked above"), &agent.pane_id, working_phase)
    } else {
        Vec::new()
    };
    let navigate_selected = navigate_agent_target
        .is_some_and(|target| target.session_id.is_none() && target.pane_id == agent.pane_id);
    for child in &mut tab_children {
        child.navigate_selected = navigate_agent_target.is_some_and(|target| {
            target.pane_id == child.target.pane_id
                && target.session_id.as_deref() == Some(child.target.session_id.as_str())
        });
    }
    Some(AgentRow {
        pane_id: agent.pane_id.clone(),
        status: effective_status,
        focused: agent.focused,
        rows,
        has_agent_tabs,
        tabs_expanded,
        navigate_selected,
        tab_children,
    })
}

pub(super) fn aggregate_tab_status(
    tabs: &crate::protocol::ClientShellAgentTabs,
) -> Option<crate::api::schema::AgentStatus> {
    use crate::api::schema::AgentStatus;
    use crate::protocol::ClientShellAgentTabState;
    let mut best: Option<AgentStatus> = None;
    let mut best_rank = 0u8;
    for tab in &tabs.tabs {
        let (status, rank) = match tab.state {
            ClientShellAgentTabState::Blocked => (AgentStatus::Blocked, 4),
            ClientShellAgentTabState::Working => (AgentStatus::Working, 3),
            ClientShellAgentTabState::Done => (AgentStatus::Done, 2),
            ClientShellAgentTabState::Idle => (AgentStatus::Idle, 1),
            ClientShellAgentTabState::Unknown => continue,
        };
        if rank > best_rank {
            best = Some(status);
            best_rank = rank;
        }
    }
    best
}

fn tab_status_glyph(state: crate::protocol::ClientShellAgentTabState) -> char {
    use crate::protocol::ClientShellAgentTabState;
    match state {
        ClientShellAgentTabState::Blocked => '◐',
        ClientShellAgentTabState::Working => '●',
        ClientShellAgentTabState::Done => '●',
        ClientShellAgentTabState::Idle => '○',
        ClientShellAgentTabState::Unknown => '–',
    }
}

fn sanitize_tab_title(raw: &str, session_id: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        session_id.chars().take(8).collect()
    } else {
        cleaned
    }
}

fn tab_child_titles(tabs: &crate::protocol::ClientShellAgentTabs) -> Vec<String> {
    let base = tabs
        .tabs
        .iter()
        .map(|tab| sanitize_tab_title(&tab.title, &tab.session_id))
        .collect::<Vec<_>>();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for title in &base {
        *counts.entry(title.as_str()).or_default() += 1;
    }
    tabs.tabs
        .iter()
        .enumerate()
        .map(|(index, tab)| {
            let title = &base[index];
            if counts.get(title.as_str()).copied().unwrap_or(0) < 2 {
                return title.clone();
            }
            // Shortest session-id prefix (>=4 chars) unique within the group.
            let group = tabs
                .tabs
                .iter()
                .zip(&base)
                .filter(|(_, other)| *other == title)
                .map(|(other_tab, _)| other_tab.session_id.as_str())
                .collect::<Vec<_>>();
            let id_chars = tab.session_id.chars().count();
            let mut prefix_len = 4usize;
            while prefix_len < id_chars
                && group.iter().any(|other| {
                    *other != tab.session_id
                        && other.chars().take(prefix_len).collect::<String>()
                            == tab.session_id.chars().take(prefix_len).collect::<String>()
                })
            {
                prefix_len += 1;
            }
            let prefix: String = tab.session_id.chars().take(prefix_len).collect();
            format!("{title} ({prefix})")
        })
        .collect()
}

fn build_tab_children(
    tabs: &crate::protocol::ClientShellAgentTabs,
    pane_id: &str,
    working_phase: usize,
) -> Vec<AgentTabChildRow> {
    let titles = tab_child_titles(tabs);
    let last = tabs.tabs.len().saturating_sub(1);
    tabs.tabs
        .iter()
        .enumerate()
        .map(|(index, tab)| AgentTabChildRow {
            target: AgentTabChildTarget {
                pane_id: pane_id.to_string(),
                instance_id: tabs.instance_id.clone(),
                binding_id: tabs.binding_id.clone(),
                session_id: tab.session_id.clone(),
            },
            branch: if index == last { "└─" } else { "├─" },
            glyph: if tab.state == crate::protocol::ClientShellAgentTabState::Working {
                working_pulse_glyph(working_phase).chars().next().unwrap_or('●')
            } else {
                tab_status_glyph(tab.state)
            },
            state: tab.state,
            active: tabs.active_session_id.as_deref() == Some(tab.session_id.as_str()),
            navigate_selected: false,
            title: titles[index].clone(),
        })
        .collect()
}

fn truncate_with_ellipsis(text: &str, max_width: usize) -> String {
    use unicode_width::UnicodeWidthChar;
    if display_width(text) <= max_width {
        return text.to_string();
    }
    if max_width == 0 {
        return String::new();
    }
    if max_width == 1 {
        return "…".to_string();
    }
    let mut out = String::new();
    let mut width = 0usize;
    for character in text.chars() {
        let char_width = UnicodeWidthChar::width(character).unwrap_or(0);
        if width + char_width > max_width - 1 {
            break;
        }
        out.push(character);
        width += char_width;
    }
    out.push('…');
    out
}

fn navigation_selection_bg(palette: &Palette) -> ratatui::style::Color {
    if palette.selection_bg == ratatui::style::Color::Reset {
        palette.active_row_bg
    } else {
        palette.selection_bg
    }
}

/// Close-button hit area on the first line of an agent row: a blank
/// separator cell plus the glyph cell at the right edge. Rows narrower
/// than this keep the full width for their tokens and get no button.
pub(super) fn agent_close_button_rect(rect: Rect) -> Option<Rect> {
    (rect.width >= 6 && rect.height > 0).then(|| Rect::new(rect.x + rect.width - 2, rect.y, 2, 1))
}

pub(super) fn render_agent_row(
    buffer: &mut Buffer,
    rect: Rect,
    row: &AgentRow,
    config: &ClientShellConfig,
    working_phase: usize,
    show_close_button: bool,
) {
    let palette = &config.palette;
    let row_style = if row.navigate_selected {
        Style::default().bg(navigation_selection_bg(palette))
    } else if row.focused {
        Style::default().bg(palette.active_row_bg)
    } else {
        Style::default()
    };
    let name_style = if row.focused {
        Style::default()
            .fg(palette.text)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
            .fg(palette.subtext0)
            .add_modifier(Modifier::BOLD)
    };
    let status_style = Style::default().fg(status_color(row.status, palette));
    let secondary = Style::default().fg(palette.overlay0);
    let icon = (
        status_icon_at(row.status, config.status_indicators, working_phase),
        Style::default().fg(status_color(row.status, palette)),
    );
    let rows = if row.rows.is_empty() {
        vec![vec![crate::ui::ResolvedToken {
            kind: crate::ui::ResolvedTokenKind::StateIcon,
            style: Default::default(),
            align: crate::config::SidebarTokenAlign::Left,
        }]]
    } else {
        row.rows.clone()
    };
    for (index, tokens) in rows.iter().take(rect.height as usize).enumerate() {
        let prefix: String = if index == 0 && row.has_agent_tabs {
            format!("{} ", if row.tabs_expanded { "▾" } else { "▸" })
        } else if index == 0 {
            " ".to_string()
        } else {
            " ".repeat(3)
        };
        let indent_width = display_width(&prefix);
        // The close button owns the last two cells of the first line.
        let reserve_width =
            if index == 0 && show_close_button && agent_close_button_rect(rect).is_some() {
                2
            } else {
                0
            };
        let mut spans = vec![ratatui::text::Span::raw(prefix)];
        spans.extend(crate::ui::resolved_token_spans(
            tokens,
            icon,
            status_style,
            name_style,
            secondary,
            secondary,
            palette,
            rect.width
                .saturating_sub(indent_width as u16)
                .saturating_sub(reserve_width) as usize,
        ));
        Paragraph::new(Line::from(spans)).style(row_style).render(
            Rect::new(rect.x, rect.y + index as u16, rect.width, 1),
            buffer,
        );
    }
    let parent_lines = rows.len();
    if show_close_button {
        if let Some(close_rect) = agent_close_button_rect(rect) {
            // Keep the row background already painted under the cell;
            // only swap the glyph and foreground.
            if let Some(cell) = buffer.cell_mut((close_rect.x + 1, close_rect.y)) {
                cell.set_char('×').set_fg(palette.overlay0);
            }
        }
    }
    for (index, child) in row.tab_children.iter().enumerate() {
        let line = parent_lines + index;
        if line >= rect.height as usize {
            break;
        }
        let child_style = if child.navigate_selected {
            Style::default()
                .bg(navigation_selection_bg(palette))
                .fg(palette.text)
                .add_modifier(Modifier::BOLD)
        } else if child.active && row.focused {
            Style::default()
                .bg(palette.active_row_bg)
                .fg(palette.text)
                .add_modifier(Modifier::BOLD)
        } else {
            secondary
        };
        let glyph_style = Style::default().fg(status_color(
            match child.state {
                crate::protocol::ClientShellAgentTabState::Blocked => {
                    crate::api::schema::AgentStatus::Blocked
                }
                crate::protocol::ClientShellAgentTabState::Working => {
                    crate::api::schema::AgentStatus::Working
                }
                crate::protocol::ClientShellAgentTabState::Idle => {
                    crate::api::schema::AgentStatus::Idle
                }
                crate::protocol::ClientShellAgentTabState::Done => {
                    crate::api::schema::AgentStatus::Done
                }
                crate::protocol::ClientShellAgentTabState::Unknown => row.status,
            },
            palette,
        ));
        let marker = if child.active { "›" } else { " " };
        let prefix = format!("  {} {} {} ", child.branch, child.glyph, marker);
        let prefix_width = display_width(&prefix);
        let title_budget = (rect.width as usize).saturating_sub(prefix_width);
        let title = truncate_with_ellipsis(&child.title, title_budget);
        let spans = vec![
            ratatui::text::Span::raw("  "),
            ratatui::text::Span::styled(child.branch.to_string(), secondary),
            ratatui::text::Span::raw(" "),
            ratatui::text::Span::styled(child.glyph.to_string(), glyph_style),
            ratatui::text::Span::raw(format!(" {marker} ")),
            ratatui::text::Span::styled(title, child_style),
        ];
        Paragraph::new(Line::from(spans)).style(child_style).render(
            Rect::new(rect.x, rect.y + line as u16, rect.width, 1),
            buffer,
        );
    }
}

fn put_text(buffer: &mut Buffer, x: u16, y: u16, width: u16, text: &str, style: Style) {
    for (offset, character) in text.chars().take(width as usize).enumerate() {
        if let Some(cell) = buffer.cell_mut((x + offset as u16, y)) {
            cell.set_char(character).set_style(style);
        }
    }
}

fn display_width(text: &str) -> usize {
    unicode_width::UnicodeWidthStr::width(text)
}

fn sidebar_status_text(status: crate::api::schema::AgentStatus) -> &'static str {
    use crate::api::schema::AgentStatus;
    match status {
        AgentStatus::Blocked => "blocked",
        AgentStatus::Done => "done",
        AgentStatus::Working => "working",
        AgentStatus::Idle | AgentStatus::Unknown => "idle",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{ClientShellAgentTab, ClientShellAgentTabState, ClientShellAgentTabs};

    fn tabs(states: &[ClientShellAgentTabState]) -> ClientShellAgentTabs {
        ClientShellAgentTabs {
            instance_id: "i".into(),
            binding_id: "b".into(),
            seq: 1,
            active_session_id: None,
            tabs: states
                .iter()
                .enumerate()
                .map(|(index, state)| ClientShellAgentTab {
                    session_id: format!("sess-{index}"),
                    title: format!("Tab {index}"),
                    state: *state,
                })
                .collect(),
            result: None,
        }
    }

    #[test]
    fn collapsed_parent_status_uses_blocked_working_idle_priority() {
        use crate::api::schema::AgentStatus;
        use ClientShellAgentTabState::*;
        assert_eq!(
            aggregate_tab_status(&tabs(&[Idle, Working, Blocked])),
            Some(AgentStatus::Blocked)
        );
        assert_eq!(
            aggregate_tab_status(&tabs(&[Idle, Working])),
            Some(AgentStatus::Working)
        );
        assert_eq!(
            aggregate_tab_status(&tabs(&[Unknown, Idle])),
            Some(AgentStatus::Idle)
        );
        assert_eq!(
            aggregate_tab_status(&tabs(&[Blocked, Working])),
            Some(AgentStatus::Blocked)
        );
        assert_eq!(
            aggregate_tab_status(&tabs(&[Idle, Idle])),
            Some(AgentStatus::Idle)
        );
        // Done (unread completion) outranks Idle but never Working or
        // Blocked; unknown-only still aggregates to None.
        assert_eq!(
            aggregate_tab_status(&tabs(&[Done, Idle])),
            Some(AgentStatus::Done)
        );
        assert_eq!(
            aggregate_tab_status(&tabs(&[Done, Working])),
            Some(AgentStatus::Working)
        );
        assert_eq!(
            aggregate_tab_status(&tabs(&[Done, Blocked])),
            Some(AgentStatus::Blocked)
        );
        assert_eq!(aggregate_tab_status(&tabs(&[Unknown, Unknown])), None);
    }

    #[test]
    fn working_pulse_phases_are_standard_braille_frames() {
        use crate::api::schema::AgentStatus;
        use crate::config::StatusIndicatorStyle;
        for (phase, glyph) in [(0, "⠋"), (1, "⠙"), (2, "⠹"), (5, "⠴"), (9, "⠏"), (10, "⠋")]
        {
            assert_eq!(
                super::super::status_icon_at(AgentStatus::Working, StatusIndicatorStyle::Dots, phase),
                glyph,
                "dots phase={phase}"
            );
            assert_eq!(
                super::super::status_icon_at(
                    AgentStatus::Working,
                    StatusIndicatorStyle::Symbols,
                    phase
                ),
                glyph,
                "symbols phase={phase}"
            );
        }
        assert_eq!(
            super::super::status_icon_at(AgentStatus::Idle, StatusIndicatorStyle::Dots, 1),
            "○"
        );
        assert_eq!(
            super::super::status_icon_at(AgentStatus::Blocked, StatusIndicatorStyle::Symbols, 1),
            "×"
        );
        assert_eq!(
            super::super::status_icon_at(AgentStatus::Blocked, StatusIndicatorStyle::Dots, 1),
            "●"
        );
        let palette = crate::app::state::Palette::catppuccin();
        assert_eq!(
            super::super::status_color(AgentStatus::Working, &palette),
            palette.blue
        );
        let one_dark = crate::app::state::Palette::one_dark();
        assert_eq!(one_dark.blue, ratatui::style::Color::Rgb(97, 175, 239));
        assert_eq!(
            super::super::status_color(AgentStatus::Working, &one_dark),
            ratatui::style::Color::Rgb(97, 175, 239)
        );
        assert_eq!(
            super::super::status_color(AgentStatus::Idle, &palette),
            palette.green
        );
        assert_eq!(
            super::super::status_color(AgentStatus::Blocked, &palette),
            palette.red
        );
    }

    #[test]
    fn tab_titles_are_sanitized_and_disambiguated() {
        assert_eq!(
            sanitize_tab_title("  Alpha\nBeta\t", "sess-123456"),
            "Alpha Beta"
        );
        assert_eq!(
            sanitize_tab_title("\u{1b}[31mRed", "sess-123456"),
            "[31mRed"
        );
        assert_eq!(sanitize_tab_title("", "sess-123456"), "sess-123");
        assert_eq!(sanitize_tab_title(" \n ", "sess-123456"), "sess-123");

        let snapshot = ClientShellAgentTabs {
            instance_id: "i".into(),
            binding_id: "b".into(),
            seq: 1,
            active_session_id: None,
            tabs: vec![
                ClientShellAgentTab {
                    session_id: "alpha-session-1111".into(),
                    title: "Same".into(),
                    state: ClientShellAgentTabState::Idle,
                },
                ClientShellAgentTab {
                    session_id: "alpha-session-2222".into(),
                    title: "Same".into(),
                    state: ClientShellAgentTabState::Idle,
                },
                ClientShellAgentTab {
                    session_id: "omega-session-3333".into(),
                    title: "Other".into(),
                    state: ClientShellAgentTabState::Idle,
                },
            ],
            result: None,
        };
        let titles = tab_child_titles(&snapshot);
        assert_eq!(titles[2], "Other");
        assert!(titles[0].starts_with("Same ("), "{titles:?}");
        assert!(titles[1].starts_with("Same ("), "{titles:?}");
        assert_ne!(titles[0], titles[1]);
    }

    #[test]
    fn tab_title_truncation_preserves_ellipsis_within_width() {
        let truncated = truncate_with_ellipsis("abcdefghij", 5);
        assert_eq!(display_width(&truncated), 5);
        assert!(truncated.ends_with('…'));
        assert_eq!(truncate_with_ellipsis("abc", 5), "abc");
        let wide = truncate_with_ellipsis("日本語タイトルです", 6);
        assert!(display_width(&wide) <= 6, "{wide}");
        assert!(wide.ends_with('…'));
    }
}
