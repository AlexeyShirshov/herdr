use super::*;

#[test]
fn mouse_hits_use_stable_workspace_tab_and_pane_ids() {
    let config = ClientShellConfig::from_config(&Config::default());
    let mut state = ClientShellState::new(config);
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    state.compose(106, 20).expect("composed frame");

    let workspace_down =
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row: 2,
            modifiers: KeyModifiers::empty(),
        })]);
    assert!(workspace_down.actions.is_empty());
    let workspace =
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 2,
            row: 2,
            modifiers: KeyModifiers::empty(),
        })]);
    assert!(workspace.requests.is_empty());
    let [ClientShellAction::Endpoint { request, .. }] = &workspace.actions[..] else {
        panic!("workspace click should use the endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::WorkspaceFocus(target)
            if target.workspace_id == "ws_1"
    ));

    let pane = state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 27,
        row: 1,
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(pane.requests.is_empty());
    let [ClientShellAction::Endpoint { request, .. }] = &pane.actions[..] else {
        panic!("pane click should use the endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::PaneFocus(target) if target.pane_id == "pane_1"
    ));
}

#[test]
fn collapsed_workspace_jitter_remains_a_click() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.sidebar_collapsed = true;
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    state.compose(106, 20).expect("collapsed sidebar");
    let workspace = state.hits.workspaces[0].rect;
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: workspace.x,
        row: workspace.y,
        modifiers: KeyModifiers::empty(),
    })]);
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: workspace.x + 1,
        row: workspace.y,
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(state.chrome_drag.is_none());
    assert!(state.workspace_press.is_some());
    let release =
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: workspace.x + 1,
            row: workspace.y,
            modifiers: KeyModifiers::empty(),
        })]);
    assert!(matches!(
        &release.actions[..],
        [ClientShellAction::Endpoint { request, .. }]
            if matches!(
                &request.method,
                crate::api::schema::Method::WorkspaceFocus(target)
                    if target.workspace_id == "ws_1"
            )
    ));
}

#[test]
fn grouped_worktrees_render_parent_branch_and_indented_child() {
    let config = ClientShellConfig::from_config(&Config::default());
    let mut state = ClientShellState::new(config);
    let mut snapshot = snapshot();
    snapshot.workspaces[0].worktree = Some(ClientShellWorktree {
        key: "repo".into(),
        label: "repo".into(),
        is_linked_worktree: false,
    });
    snapshot.workspaces.push(ClientShellWorkspace {
        workspace_id: "ws_2".into(),
        active_tab_id: "tab_ws2".into(),
        new_workspace_cwd: "/repo/feature".into(),
        number: 2,
        label: "repo-feature".into(),
        custom_label: false,
        branch: Some("worktree/feature".into()),
        git_ahead_behind: None,
        tokens: Vec::new(),
        worktree: Some(ClientShellWorktree {
            key: "repo".into(),
            label: "repo".into(),
            is_linked_worktree: true,
        }),
        focused: false,
        agent_status: AgentStatus::Idle,
    });
    state.set_snapshot(Box::new(snapshot));
    state.set_pane_surface(surface());
    let frame = state.compose(106, 20).expect("composed frame");
    let text = frame
        .cells
        .chunks(frame.width as usize)
        .map(|row| {
            row.iter()
                .map(|cell| cell.symbol.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("main"));
    assert!(text.contains("└─"));
    assert!(text.contains("feature"));

    let mut replacement = (**state.snapshot.as_ref().expect("snapshot")).clone();
    replacement.revision = 2;
    replacement.focused_workspace_id = Some("ws_2".into());
    replacement.workspaces[0].focused = false;
    replacement.workspaces[1].focused = true;
    replacement.workspaces[1].agent_status = AgentStatus::Blocked;
    let mut replacement_surface = surface();
    replacement_surface.projection_revision = 2;
    state.collapsed_groups.insert("repo".into());
    state.set_snapshot(Box::new(replacement));
    state.set_pane_surface(replacement_surface);
    let collapsed = state.compose(106, 20).expect("collapsed worktree group");
    let parent = state.hits.workspaces[0].rect;
    let status_cell = usize::from(parent.y) * usize::from(collapsed.width)
        + usize::from(parent.x.saturating_add(1));
    assert_eq!(
        collapsed.cells[status_cell].fg,
        crate::protocol::color_to_u32(state.config.palette.red)
    );

    let mut next = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::NextWorkspace),
        &mut next,
    );
    assert!(matches!(
        &next.actions[..],
        [ClientShellAction::Endpoint { request, .. }]
            if matches!(
                &request.method,
                crate::api::schema::Method::WorkspaceFocus(target)
                    if target.workspace_id == "ws_1"
            )
    ));
}

#[test]
fn duplicate_repo_parents_remain_visible_and_focusable_when_collapsed() {
    for linked_child in [false, true] {
        let mut projected = snapshot();
        projected.workspaces[0].agent_status = AgentStatus::Idle;
        projected.workspaces[0].worktree = Some(ClientShellWorktree {
            key: "repo".into(),
            label: "repo".into(),
            is_linked_worktree: false,
        });
        let mut duplicate = projected.workspaces[0].clone();
        duplicate.workspace_id = "ws_duplicate".into();
        duplicate.label = "duplicate-repo".into();
        duplicate.focused = false;
        duplicate.agent_status = AgentStatus::Blocked;
        projected.workspaces.push(duplicate);
        if linked_child {
            let mut child = projected.workspaces[0].clone();
            child.workspace_id = "ws_child".into();
            child.focused = false;
            child.worktree.as_mut().unwrap().is_linked_worktree = true;
            projected.workspaces.push(child);
        }

        let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
        state.set_snapshot(Box::new(projected));
        state.set_pane_surface(surface());
        for collapsed in [false, true] {
            if collapsed {
                state.collapsed_groups.insert("repo".into());
            }
            let frame = state
                .compose(106, 24)
                .expect("duplicate repository parents");
            for workspace_id in ["ws_1", "ws_duplicate"] {
                let hit = state
                    .hits
                    .workspaces
                    .iter()
                    .find(|hit| hit.workspace_id == workspace_id)
                    .expect("repository parent remains visible");
                assert!(!hit.indented);
                assert_eq!(hit.group_toggle.is_some(), linked_child);
            }
            let parent = state.hits.workspaces[0].rect;
            let status_cell =
                usize::from(parent.y) * usize::from(frame.width) + usize::from(parent.x + 1);
            assert_ne!(
                frame.cells[status_cell].fg,
                crate::protocol::color_to_u32(state.config.palette.red)
            );
            assert_eq!(
                state
                    .hits
                    .workspaces
                    .iter()
                    .any(|hit| hit.workspace_id == "ws_child" && hit.indented),
                linked_child && !collapsed
            );
            let duplicate = state.hits.workspaces[1].rect;
            state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: duplicate.x + 2,
                row: duplicate.y,
                modifiers: KeyModifiers::empty(),
            })]);
            let click = state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
                kind: MouseEventKind::Up(MouseButton::Left),
                column: duplicate.x + 2,
                row: duplicate.y,
                modifiers: KeyModifiers::empty(),
            })]);
            assert!(matches!(click.actions.as_slice(),
                [ClientShellAction::Endpoint { request, .. }]
                    if matches!(&request.method, crate::api::schema::Method::WorkspaceFocus(target)
                        if target.workspace_id == "ws_duplicate")));
        }
        let original = state.snapshot.as_deref().unwrap().clone();
        for confirm_close in [false, true] {
            let mut restored = original.clone();
            restored.revision = state.snapshot.as_deref().unwrap().revision + 1;
            state.set_snapshot(Box::new(restored));
            state.config.confirm_close = confirm_close;
            state.open_workspace_context_menu("ws_duplicate".into(), 0, 0);
            let Some(ClientShellOverlay::ContextMenu(menu)) = state.overlay.as_ref() else {
                panic!("repository workspace context menu");
            };
            assert_eq!(menu.items()[1].label, "Close");
            assert_eq!(
                menu.items()
                    .iter()
                    .any(|item| matches!(item.action, ClientContextMenuAction::ToggleGroup)),
                linked_child
            );
            if linked_child {
                let mut replacement = original.clone();
                replacement.revision = state.snapshot.as_deref().unwrap().revision + 1;
                replacement
                    .workspaces
                    .retain(|workspace| workspace.workspace_id != "ws_1");
                state.set_snapshot(Box::new(replacement));
            }
            let mut close = ClientShellInput::default();
            state.activate_context_menu_item(1, &mut close);
            if confirm_close {
                assert!(close.actions.is_empty());
                assert!(matches!(state.overlay.as_ref(),
                    Some(ClientShellOverlay::ConfirmClose(confirm))
                        if confirm.title == "Close workspace?" && !confirm.close_group));
                close = state.handle_input_bytes(b"\r");
            }
            assert!(matches!(close.actions.as_slice(),
                [ClientShellAction::Endpoint { request, .. }]
                    if matches!(&request.method, crate::api::schema::Method::WorkspaceClose(params)
                        if params.workspace_id == "ws_duplicate" && !params.close_group)));
        }
    }
}

#[test]
fn hide_inactive_workspaces_persists_across_client_restart() {
    let path = std::env::temp_dir().join(format!(
        "herdr-shell-hide-inactive-state-{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let make_state = |path: &std::path::Path| {
        let config =
            ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.to_path_buf());
        let mut state = ClientShellState::new(config);
        state.set_snapshot(Box::new(snapshot()));
        state.set_pane_surface(surface());
        state
    };
    let click_toggle = |state: &mut ClientShellState| {
        state.compose(106, 24).expect("frame");
        let toggle = state.hits.spaces_hide_toggle;
        assert!(toggle.width > 0, "eye toggle must be hit-testable");
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: toggle.x,
            row: toggle.y,
            modifiers: KeyModifiers::empty(),
        })]);
    };

    // No saved value: default off. Toggling on persists immediately.
    {
        let mut state = make_state(&path);
        assert!(!state.hide_inactive_workspaces);
        click_toggle(&mut state);
        assert!(state.hide_inactive_workspaces);
    }
    // A fresh client state loads the persisted flag.
    {
        let mut state = make_state(&path);
        assert!(state.hide_inactive_workspaces);
        click_toggle(&mut state);
        assert!(!state.hide_inactive_workspaces);
    }
    {
        let state = make_state(&path);
        assert!(!state.hide_inactive_workspaces);
    }
    let _ = std::fs::remove_file(&path);
}

#[test]
fn spaces_hide_toggle_hides_workspaces_without_agents() {
    let mut projected = snapshot();
    for index in 2..=4 {
        let mut workspace = projected.workspaces[0].clone();
        workspace.workspace_id = format!("ws_{index}");
        workspace.number = index;
        workspace.label = format!("workspace-{index}");
        workspace.focused = false;
        projected.workspaces.push(workspace);
    }
    // ws_3 has two tabs and its last-active tab is the second one; the
    // hidden-spaces popup must open the first tab instead.
    for (tab_id, number, label) in [
        ("tab_ws3_first", 1, "3-1"),
        ("tab_ws3_last", 2, "3-2"),
    ] {
        projected.tabs.push(ClientShellTab {
            tab_id: tab_id.into(),
            workspace_id: "ws_3".into(),
            number,
            label: label.into(),
            custom_label: false,
            zoomed: false,
            focused: false,
            agent_status: AgentStatus::Idle,
        });
    }
    projected
        .workspaces
        .iter_mut()
        .find(|workspace| workspace.workspace_id == "ws_3")
        .expect("ws_3 workspace")
        .active_tab_id = "tab_ws3_last".into();
    projected.panes.push(ClientShellPane {
        pane_id: "pane_4".into(),
        workspace_id: "ws_4".into(),
        tab_id: "tab_1".into(),
        label: None,
        cwd: Some("/repo".into()),
        foreground_cwd: Some("/repo".into()),
        focused: false,
        right_click_passthrough: false,
    });
    // ws_1 is focused but has no agent; ws_2/ws_4 host agents; ws_3 has none.
    for workspace_id in ["ws_2", "ws_4"] {
        let pane_id = format!("pane_{}", &workspace_id[3..]);
        projected.agents.push(ClientShellAgent {
            pane_id: pane_id.clone(),
            workspace_id: workspace_id.into(),
            tab_id: "tab_1".into(),
            name: Some("opencode".into()),
            display_agent: None,
            agent: Some("opencode".into()),
            title: None,
            terminal_title: None,
            terminal_title_stripped: None,
            agent_status: AgentStatus::Idle,
            state_change_seq: 1,
            state_labels: Vec::new(),
            tokens: Vec::new(),
            focused: false,
            agent_tabs: None,
        });
    }
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    let frame = state.compose(106, 24).expect("three workspaces");
    let rows_of = |frame: &FrameData| {
        frame
            .cells
            .chunks(frame.width as usize)
            .map(|row| {
                row.iter()
                    .map(|cell| cell.symbol.as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
    };
    let toggle = state.hits.spaces_hide_toggle;
    assert_eq!(toggle.width, 2, "nerd font glyph reserves two cells");
    assert_eq!(toggle.height, 1);
    // Two empty columns remain inside the workspace area to its right.
    assert_eq!(toggle.right(), state.hits.workspace_body.right() - 2);
    assert_eq!(
        rows_of(&frame)[toggle.y as usize]
            .chars()
            .nth(toggle.x as usize),
        Some('\u{f06e}'),
        "eye glyph fully inside the spaces header"
    );
    assert_eq!(state.hits.workspaces.len(), 4);
    assert!(!state.hide_inactive_workspaces);

    // The geometry holds at several total widths.
    for cols in [84_u16, 72] {
        let frame = state.compose(cols, 24).expect("narrower frame");
        let toggle = state.hits.spaces_hide_toggle;
        assert_eq!(toggle.width, 2, "cols={cols}");
        assert_eq!(
            toggle.right(),
            state.hits.workspace_body.right() - 2,
            "cols={cols}"
        );
        assert_eq!(
            rows_of(&frame)[toggle.y as usize]
                .chars()
                .nth(toggle.x as usize),
            Some('\u{f06e}'),
            "cols={cols}"
        );
    }
    state.compose(106, 24).expect("three workspaces again");
    let toggle = state.hits.spaces_hide_toggle;

    // Clicks away from the glyph cells do not toggle: the old extreme
    // last column, the empty margin right of the glyph, and the header
    // text left of the button.
    for column in [
        state.hits.workspace_body.right() - 1,
        toggle.right(),
        toggle.x.saturating_sub(2),
    ] {
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row: toggle.y,
            modifiers: KeyModifiers::empty(),
        })]);
        assert!(!state.hide_inactive_workspaces, "column={column}");
    }

    // A click exactly on the button hides inactive workspaces.
    let outcome =
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: toggle.x,
            row: toggle.y,
            modifiers: KeyModifiers::empty(),
        })]);
    assert!(outcome.repaint);
    assert!(state.hide_inactive_workspaces);

    let frame = state.compose(106, 24).expect("filtered workspaces");
    // Only agent-hosting workspaces (ws_2, ws_4) stay visible. There is
    // no focused-workspace exemption: ws_1 is focused but has no agents,
    // and ws_3 has neither, so both are hidden.
    let visible = state
        .hits
        .workspaces
        .iter()
        .map(|hit| hit.workspace_id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(visible, ["ws_2", "ws_4"]);
    let toggle = state.hits.spaces_hide_toggle;
    assert_eq!(
        rows_of(&frame)[toggle.y as usize]
            .chars()
            .nth(toggle.x as usize),
        Some('\u{f070}'),
        "eye-slash glyph while inactive spaces are hidden"
    );

    // Right-click on the eye lists the hidden workspaces (ws_1 and ws_3
    // have no agents); selecting one focuses it while the filter stays on.
    let right_click =
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Right),
            column: toggle.x,
            row: toggle.y,
            modifiers: KeyModifiers::empty(),
        })]);
    assert!(right_click.repaint);
    let hidden_items = match state.overlay.as_ref() {
        Some(ClientShellOverlay::ContextMenu(menu)) => menu.items(),
        _ => panic!("right-click on the eye should open the hidden workspaces menu"),
    };
    assert_eq!(
        hidden_items
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>(),
        ["client-shell", "workspace-3"]
    );
    assert!(hidden_items
        .iter()
        .all(|item| item.action == ClientContextMenuAction::FocusWorkspace));
    state.compose(106, 24).expect("hidden workspaces menu");
    let second_row = state.hits.context_menu_rows[1].0;
    let outcome =
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: second_row.x + 1,
            row: second_row.y,
            modifiers: KeyModifiers::empty(),
        })]);
    // Selecting a hidden workspace opens its first tab (tab_ws3_first),
    // not its last-active tab (tab_ws3_last).
    assert!(matches!(
        &outcome.actions[..],
        [ClientShellAction::Endpoint { request, .. }]
            if matches!(
                &request.method,
                crate::api::schema::Method::TabFocus(target)
                    if target.tab_id == "tab_ws3_first"
            )
    ));
    assert!(state.overlay.is_none());
    assert!(
        state.hide_inactive_workspaces,
        "focusing a hidden workspace keeps the eye filter on"
    );

    // Once the server snapshot reports ws_3 focused, the revealed row
    // stays listed even though ws_3 still has no agents.
    let mut focused_snapshot = state.snapshot.as_deref().expect("snapshot").clone();
    for workspace in &mut focused_snapshot.workspaces {
        workspace.focused = workspace.workspace_id == "ws_3";
    }
    focused_snapshot.focused_workspace_id = Some("ws_3".into());
    state.set_snapshot(Box::new(focused_snapshot));
    state.compose(106, 24).expect("revealed workspace focused");
    let visible = state
        .hits
        .workspaces
        .iter()
        .map(|hit| hit.workspace_id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(visible, ["ws_2", "ws_3", "ws_4"]);

    // Restore the original focused snapshot for the steps below: focus
    // alone (ws_1, never revealed) is still no exemption.
    let mut restored = state.snapshot.as_deref().expect("snapshot").clone();
    for workspace in &mut restored.workspaces {
        workspace.focused = workspace.workspace_id == "ws_1";
    }
    restored.focused_workspace_id = Some("ws_1".into());
    state.set_snapshot(Box::new(restored));

    // Removing an agent hides its workspace on the next plain re-render
    // (no clicks): pane focus is on pane_4 (ws_4), while ws_1 still
    // carries a stale focused flag / focused_workspace_id.
    let mut updated = state.snapshot.as_deref().expect("snapshot").clone();
    updated.agents.retain(|agent| agent.pane_id != "pane_2");
    updated.focused_pane_id = Some("pane_4".into());
    state.set_snapshot(Box::new(updated.clone()));
    state.compose(106, 24).expect("refiltered workspaces");
    let visible = state
        .hits
        .workspaces
        .iter()
        .map(|hit| hit.workspace_id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(visible, ["ws_4"]);

    // An agent appearing in ws_3 makes that workspace visible again.
    let mut ws3_agent = updated.agents[0].clone();
    ws3_agent.pane_id = "pane_3".into();
    ws3_agent.workspace_id = "ws_3".into();
    updated.agents.push(ws3_agent);
    state.set_snapshot(Box::new(updated.clone()));
    state.compose(106, 24).expect("agent appeared");
    let visible = state
        .hits
        .workspaces
        .iter()
        .map(|hit| hit.workspace_id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(visible, ["ws_3", "ws_4"]);

    // Pointing pane focus back at pane_1 (ws_1, no agents) does not
    // resurrect ws_1: focus alone never keeps a workspace in the
    // active list. The focused pane itself is unaffected in the main
    // area; only its Spaces row is hidden.
    updated.focused_pane_id = Some("pane_1".into());
    state.set_snapshot(Box::new(updated));
    state.compose(106, 24).expect("pane focus moved");
    let visible = state
        .hits
        .workspaces
        .iter()
        .map(|hit| hit.workspace_id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(visible, ["ws_3", "ws_4"]);

    // No agents anywhere: the visible list is empty and rendering the
    // spaces body must not panic or invent rows.
    let mut ws1_agent = state.snapshot.as_deref().expect("snapshot").agents[0].clone();
    ws1_agent.pane_id = "pane_1".into();
    ws1_agent.workspace_id = "ws_1".into();
    let mut updated = state.snapshot.as_deref().expect("snapshot").clone();
    updated.agents.clear();
    state.set_snapshot(Box::new(updated.clone()));
    state.compose(106, 24).expect("no active workspaces");
    assert!(state.hits.workspaces.is_empty());

    // An agent in the focused ws_1 makes exactly that workspace visible.
    updated.agents.push(ws1_agent);
    state.set_snapshot(Box::new(updated.clone()));
    state.compose(106, 24).expect("agent back in focused workspace");
    let visible = state
        .hits
        .workspaces
        .iter()
        .map(|hit| hit.workspace_id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(visible, ["ws_1"]);

    // Toggling off shows every workspace again.
    let toggle = state.hits.spaces_hide_toggle;
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: toggle.x,
        row: toggle.y,
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(!state.hide_inactive_workspaces);
    state.compose(106, 24).expect("unfiltered workspaces");
    assert_eq!(state.hits.workspaces.len(), 4);

    // With the filter off nothing is hidden, so right-clicking the eye
    // opens no menu.
    let toggle = state.hits.spaces_hide_toggle;
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Right),
        column: toggle.x,
        row: toggle.y,
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(state.overlay.is_none());
}

#[test]
fn working_pulse_tick_advances_every_100ms() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    let mut projected = snapshot();
    projected.workspaces[0].agent_status = AgentStatus::Working;
    state.set_snapshot(Box::new(projected));
    let t0 = state.started_at;
    assert!(!state.tick_working_pulse(t0));
    assert_eq!(state.working_pulse_phase, 0);
    assert!(!state.tick_working_pulse(t0 + std::time::Duration::from_millis(99)));
    assert_eq!(state.working_pulse_phase, 0);
    assert!(state.tick_working_pulse(t0 + std::time::Duration::from_millis(100)));
    assert_eq!(state.working_pulse_phase, 1);
    assert!(!state.tick_working_pulse(t0 + std::time::Duration::from_millis(199)));
    assert!(state.tick_working_pulse(t0 + std::time::Duration::from_millis(200)));
    assert_eq!(state.working_pulse_phase, 2);
    assert!(state.tick_working_pulse(t0 + std::time::Duration::from_millis(1_000)));
    assert_eq!(state.working_pulse_phase, 0);

    // Going idle never resets the stored phase (it keeps tracking
    // elapsed time) and never repaints for the pulse.
    assert!(state.tick_working_pulse(t0 + std::time::Duration::from_millis(1_100)));
    assert_eq!(state.working_pulse_phase, 1);
    let mut updated = state.snapshot.as_deref().expect("snapshot").clone();
    updated.workspaces[0].agent_status = AgentStatus::Idle;
    state.set_snapshot(Box::new(updated));
    assert!(!state.tick_working_pulse(t0 + std::time::Duration::from_millis(1_200)));
    assert_eq!(state.working_pulse_phase, 2);
    assert!(!state.tick_working_pulse(t0 + std::time::Duration::from_millis(2_300)));
    assert_eq!(state.working_pulse_phase, 3);
}

#[test]
fn evicted_working_tabs_snapshot_stops_child_rows_and_pulse() {
    use crate::protocol::ClientShellAgentTabState;
    let config = ClientShellConfig::from_config(&Config::default());
    let collapsed = std::collections::HashSet::new();
    let rows_of = |snapshot: &ClientShellSnapshot| {
        crate::client::shell::agent_sidebar::agent_rows(
            snapshot,
            &config,
            None,
            &collapsed,
            true,
            None,
            2,
        )
    };

    // A live agent whose snapshot has a working tab: child row spins at
    // pulse phase 2.
    let live = two_tab_snapshot(1);
    let rows = rows_of(&live);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].tab_children.len(), 2);
    assert_eq!(
        rows[0].tab_children[0].state,
        ClientShellAgentTabState::Working
    );
    assert_eq!(rows[0].tab_children[0].glyph, '⠹');

    // Integration disconnect: the server snapshot no longer carries the
    // tabs, so the children are gone even if the panel row lingers a beat.
    let mut disconnected = live.clone();
    disconnected.agents[0].agent_tabs = None;
    let rows = rows_of(&disconnected);
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].has_agent_tabs);
    assert!(rows[0].tab_children.is_empty());

    // The working pulse is driven purely by the current snapshot: live
    // working tabs advance it, the disconnected snapshot stops it for good.
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(two_tab_snapshot(1)));
    let t0 = state.started_at;
    assert!(state.tick_working_pulse(t0 + std::time::Duration::from_millis(100)));
    assert_eq!(state.working_pulse_phase, 1);
    state.set_snapshot(Box::new(disconnected.clone()));
    // No working status left: the stored phase keeps tracking elapsed
    // time but the pulse never asks for a repaint again.
    assert!(!state.tick_working_pulse(t0 + std::time::Duration::from_millis(200)));
    assert_eq!(state.working_pulse_phase, 2);
    assert!(!state.tick_working_pulse(t0 + std::time::Duration::from_millis(1_000)));
    assert_eq!(state.working_pulse_phase, 0);
    assert!(!state.tick_working_pulse(t0 + std::time::Duration::from_millis(9_000)));

    // Fully gone: no agent row at all once the agent leaves the snapshot.
    let mut gone = disconnected;
    gone.agents.clear();
    assert!(rows_of(&gone).is_empty());
    assert!(
        crate::client::shell::agent_sidebar::agent_row(
            &gone,
            "pane_1",
            &config,
            None,
            &collapsed,
            true,
            None,
            2,
        )
        .is_none()
    );
}

#[test]
fn working_pulse_boundaries_drive_parent_child_and_rollup_glyphs() {
    use crate::protocol::ClientShellAgentTabState;
    let config = ClientShellConfig::from_config(&Config::default());
    let collapsed = std::collections::HashSet::new();
    let live = two_tab_snapshot(1);
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(live.clone()));
    let t0 = state.started_at;
    for (ms, phase, glyph) in [
        (0_u128, 0_usize, '⠋'),
        (99, 0, '⠋'),
        (100, 1, '⠙'),
        (199, 1, '⠙'),
        (200, 2, '⠹'),
        (500, 5, '⠴'),
        (999, 9, '⠏'),
        (1_000, 0, '⠋'),
    ] {
        let _ = state.tick_working_pulse(t0 + std::time::Duration::from_millis(ms as u64));
        assert_eq!(state.working_pulse_phase, phase, "ms={ms}");
        let row = crate::client::shell::agent_sidebar::agent_row(
            &live,
            "pane_1",
            &config,
            None,
            &collapsed,
            true,
            None,
            phase,
        )
        .expect("agent row");
        assert_eq!(row.status, AgentStatus::Working, "ms={ms}");
        // Parent glyph: the same status_icon_at the row renderer uses.
        assert_eq!(
            super::status_icon_at(row.status, config.status_indicators, phase)
                .chars()
                .next()
                .expect("glyph"),
            glyph,
            "parent ms={ms}"
        );
        // Child glyph baked at row-build time from the same phase.
        assert_eq!(row.tab_children[0].state, ClientShellAgentTabState::Working);
        assert_eq!(row.tab_children[0].glyph, glyph, "child ms={ms}");
        // Workspace rollup status feeds the identical icon call.
        let ws_status = crate::client::shell::sidebar::displayed_workspace_status(
            &live,
            &live.workspaces[0],
            &collapsed,
        );
        assert_eq!(ws_status, AgentStatus::Working, "ms={ms}");
        assert_eq!(
            super::status_icon_at(ws_status, config.status_indicators, phase)
                .chars()
                .next()
                .expect("glyph"),
            glyph,
            "rollup ms={ms}"
        );
    }
}

#[test]
fn workspace_status_rolls_up_effective_agent_statuses() {
    use crate::protocol::ClientShellAgentTabState;
    let displayed = |snapshot: &ClientShellSnapshot, index: usize| {
        crate::client::shell::sidebar::displayed_workspace_status(
            snapshot,
            &snapshot.workspaces[index],
            &std::collections::HashSet::new(),
        )
    };
    // two_tab_snapshot: ws_1 server rollup Idle, agent panel Idle with
    // tabs [Working, Idle] -> workspace rolls up to Working.
    let mut projected = two_tab_snapshot(1);
    assert_eq!(displayed(&projected, 0), AgentStatus::Working);

    let tabs = projected.agents[0].agent_tabs.as_mut().expect("tabs");
    tabs.tabs[0].state = ClientShellAgentTabState::Blocked;
    assert_eq!(displayed(&projected, 0), AgentStatus::Blocked);

    let tabs = projected.agents[0].agent_tabs.as_mut().expect("tabs");
    for tab in &mut tabs.tabs {
        tab.state = ClientShellAgentTabState::Idle;
    }
    assert_eq!(displayed(&projected, 0), AgentStatus::Idle);

    // No tabs snapshot: the agent's panel status is used.
    projected.agents[0].agent_tabs = None;
    projected.agents[0].agent_status = AgentStatus::Working;
    assert_eq!(displayed(&projected, 0), AgentStatus::Working);

    // No agents at all: the server workspace rollup is the fallback.
    projected.agents.clear();
    projected.workspaces[0].agent_status = AgentStatus::Done;
    assert_eq!(displayed(&projected, 0), AgentStatus::Done);
}

#[test]
fn workspace_click_waits_for_release_and_drag_reorders_by_stable_id() {
    let mut projected = snapshot();
    for index in 2..=3 {
        let mut workspace = projected.workspaces[0].clone();
        workspace.workspace_id = format!("ws_{index}");
        workspace.number = index;
        workspace.label = format!("workspace-{index}");
        workspace.focused = false;
        projected.workspaces.push(workspace);
    }
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state.compose(106, 24).expect("three workspaces");
    let first = state.hits.workspaces[0].rect;
    let third = state.hits.workspaces[2].rect;

    let down = state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: first.x + 2,
        row: first.y,
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(down.actions.is_empty());
    let drag = state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: third.x + 2,
        row: third.bottom(),
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(drag.repaint);
    assert!(matches!(
        state.chrome_drag,
        Some(ClientChromeDrag::Workspace {
            ref source_workspace_id,
            target: Some((None, _)),
        }) if source_workspace_id == "ws_1"
    ));
    let frame = state.compose(106, 24).expect("workspace drop indicator");
    assert!(frame
        .cells
        .chunks(frame.width as usize)
        .any(|row| row.iter().take(20).any(|cell| cell.symbol == "─")));

    let release =
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: third.x + 2,
            row: third.bottom(),
            modifiers: KeyModifiers::empty(),
        })]);
    assert!(matches!(
        &release.actions[..],
        [ClientShellAction::Endpoint { request, .. }]
            if matches!(
                &request.method,
                crate::api::schema::Method::WorkspaceMove(params)
                    if params.workspace_id == "ws_1" && params.insert_index == 3
            )
    ));

    state.compose(106, 24).expect("workspaces after drag");
    let second = state.hits.workspaces[1].rect;
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: second.x + 2,
        row: second.y,
        modifiers: KeyModifiers::empty(),
    })]);
    let click = state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: second.x + 2,
        row: second.y,
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(matches!(
        &click.actions[..],
        [ClientShellAction::Endpoint { request, .. }]
            if matches!(
                &request.method,
                crate::api::schema::Method::WorkspaceFocus(target)
                    if target.workspace_id == "ws_2"
            )
    ));
}

#[test]
fn duplicate_repo_parent_drag_does_not_target_its_own_move_block() {
    let mut projected = snapshot();
    projected.workspaces[0].worktree = Some(ClientShellWorktree {
        key: "repo".into(),
        label: "repo".into(),
        is_linked_worktree: false,
    });
    let mut other = projected.workspaces[0].clone();
    other.workspace_id = "ws_other".into();
    other.worktree = None;
    other.focused = false;
    let mut duplicate = projected.workspaces[0].clone();
    duplicate.workspace_id = "ws_duplicate".into();
    duplicate.focused = false;
    projected.workspaces.extend([other, duplicate]);
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state
        .compose(106, 24)
        .expect("separated repository parents");
    let source = state.hits.workspaces[0].rect;
    let target = state.hits.workspaces[2].rect;
    for (kind, rect, row) in [
        (MouseEventKind::Down(MouseButton::Left), source, source.y),
        (
            MouseEventKind::Drag(MouseButton::Left),
            target,
            target.y.saturating_sub(1),
        ),
    ] {
        state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
            kind,
            column: rect.x + 2,
            row,
            modifiers: KeyModifiers::empty(),
        })]);
    }
    assert!(
        matches!(state.chrome_drag.as_ref(), Some(ClientChromeDrag::Workspace {
        target: Some((Some(workspace_id), _)), ..
    }) if workspace_id == "ws_duplicate")
    );
    let drop = state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: target.x + 2,
        row: target.y.saturating_sub(1),
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(drop.actions.is_empty());
}

#[test]
fn workspace_drag_moves_parent_worktree_as_one_block_and_rejects_child() {
    let mut projected = snapshot();
    projected.workspaces[0].worktree = Some(ClientShellWorktree {
        key: "repo".into(),
        label: "repo".into(),
        is_linked_worktree: false,
    });
    let mut child = projected.workspaces[0].clone();
    child.workspace_id = "ws_child".into();
    child.number = 2;
    child.label = "feature".into();
    child.focused = false;
    child.worktree = Some(ClientShellWorktree {
        key: "repo".into(),
        label: "repo".into(),
        is_linked_worktree: true,
    });
    let mut other = projected.workspaces[0].clone();
    other.workspace_id = "ws_other".into();
    other.number = 3;
    other.label = "other".into();
    other.focused = false;
    other.worktree = None;
    projected.workspaces.extend([child, other]);

    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state.compose(106, 24).expect("worktree workspaces");
    assert!(state.hits.workspaces[1].indented);
    let parent = state.hits.workspaces[0].rect;
    let child = state.hits.workspaces[1].rect;
    let other = state.hits.workspaces[2].rect;

    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: parent.x + 2,
        row: parent.y,
        modifiers: KeyModifiers::empty(),
    })]);
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Drag(MouseButton::Left),
        column: other.x + 2,
        row: other.bottom(),
        modifiers: KeyModifiers::empty(),
    })]);
    let moved = state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        column: other.x + 2,
        row: other.bottom(),
        modifiers: KeyModifiers::empty(),
    })]);
    assert!(matches!(
        &moved.actions[..],
        [ClientShellAction::Endpoint { request, .. }]
            if matches!(
                &request.method,
                crate::api::schema::Method::WorkspaceMoveBlock(params)
                    if params.workspace_ids == ["ws_1", "ws_child"]
                        && params.before_workspace_id.is_none()
            )
    ));

    state.compose(106, 24).expect("worktree child");
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: child.x + 2,
        row: child.y,
        modifiers: KeyModifiers::empty(),
    })]);
    let dragging_child =
        state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: other.x + 2,
            row: other.bottom(),
            modifiers: KeyModifiers::empty(),
        })]);
    assert!(dragging_child.actions.is_empty());
    assert!(state.chrome_drag.is_none());

    let mut projected = state.snapshot.as_deref().unwrap().clone();
    let mut duplicate = projected.workspaces[0].clone();
    duplicate.workspace_id = "ws_duplicate".into();
    duplicate.focused = false;
    projected.workspaces.push(duplicate);
    state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state
        .compose(106, 24)
        .expect("repository block with duplicate root");
    let duplicate = state.hits.workspaces[1].rect;
    let other = state.hits.workspaces[3].rect;
    for (source, target_row, moving_duplicate) in [
        (other, duplicate.y.saturating_sub(1), false),
        (duplicate, other.bottom(), true),
    ] {
        state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: source.x + 2,
            row: source.y,
            modifiers: KeyModifiers::empty(),
        })]);
        state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: source.x + 2,
            row: target_row,
            modifiers: KeyModifiers::empty(),
        })]);
        let moved = state.handle_raw_events(vec![RawInputEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: source.x + 2,
            row: target_row,
            modifiers: KeyModifiers::empty(),
        })]);
        if moving_duplicate {
            assert!(matches!(moved.actions.as_slice(),
                [ClientShellAction::Endpoint { request, .. }]
                    if matches!(&request.method, crate::api::schema::Method::WorkspaceMoveBlock(params)
                        if params.workspace_ids == ["ws_duplicate", "ws_1", "ws_child"] && params.before_workspace_id.is_none())));
        } else {
            assert!(matches!(moved.actions.as_slice(),
                [ClientShellAction::Endpoint { request, .. }]
                    if matches!(&request.method, crate::api::schema::Method::WorkspaceMove(params)
                        if params.workspace_id == "ws_other" && params.insert_index == 0)));
        }
    }
}

#[test]
fn pane_cycle_last_and_agent_actions_resolve_to_stable_pane_ids() {
    let mut initial = snapshot();
    let mut second = initial.panes[0].clone();
    second.pane_id = "pane_2".into();
    second.focused = false;
    initial.panes.push(second);
    initial.agents = vec![
        ClientShellAgent {
            pane_id: "pane_1".into(),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: Some("first".into()),
            display_agent: None,
            agent: None,
            title: None,
            terminal_title: None,
            terminal_title_stripped: None,
            agent_status: AgentStatus::Idle,
            state_change_seq: 1,
            state_labels: Vec::new(),
            tokens: Vec::new(),
            focused: true,
            agent_tabs: None,
        },
        ClientShellAgent {
            pane_id: "pane_2".into(),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: Some("second".into()),
            display_agent: None,
            agent: None,
            title: None,
            terminal_title: None,
            terminal_title_stripped: None,
            agent_status: AgentStatus::Idle,
            state_change_seq: 2,
            state_labels: Vec::new(),
            tokens: Vec::new(),
            focused: false,
            agent_tabs: None,
        },
    ];
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(initial.clone()));

    let mut cycle = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::CyclePaneNext),
        &mut cycle,
    );
    let [ClientShellAction::Endpoint { request, .. }] = &cycle.actions[..] else {
        panic!("pane cycle should use endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::PaneFocus(target) if target.pane_id == "pane_2"
    ));

    let mut replacement = initial;
    replacement.revision = 2;
    replacement.focused_pane_id = Some("pane_2".into());
    replacement.panes[0].focused = false;
    replacement.panes[1].focused = true;
    state.set_snapshot(Box::new(replacement));
    let mut last = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::LastPane),
        &mut last,
    );
    let [ClientShellAction::Endpoint { request, .. }] = &last.actions[..] else {
        panic!("last pane should use endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::PaneFocus(target) if target.pane_id == "pane_1"
    ));

    let mut agent = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::FocusAgent(1)),
        &mut agent,
    );
    let [ClientShellAction::Endpoint { request, .. }] = &agent.actions[..] else {
        panic!("agent focus should use endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::PaneFocus(target) if target.pane_id == "pane_2"
    ));
}

#[test]
fn agent_sidebar_honors_priority_symbols_tokens_and_stable_hits() {
    let mut projected = snapshot();
    let mut second_pane = projected.panes[0].clone();
    second_pane.pane_id = "pane_2".into();
    second_pane.focused = false;
    projected.panes.push(second_pane);
    projected.agents = vec![
        ClientShellAgent {
            pane_id: "pane_1".into(),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: Some("pi one".into()),
            display_agent: None,
            agent: Some("pi".into()),
            title: None,
            terminal_title: Some("first title".into()),
            terminal_title_stripped: Some("first".into()),
            agent_status: AgentStatus::Done,
            state_change_seq: 10,
            state_labels: Vec::new(),
            tokens: vec![("summary".into(), "review complete".into())],
            focused: true,
            agent_tabs: None,
        },
        ClientShellAgent {
            pane_id: "pane_2".into(),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: Some("pi two".into()),
            display_agent: None,
            agent: Some("pi".into()),
            title: None,
            terminal_title: Some("second title".into()),
            terminal_title_stripped: Some("second".into()),
            agent_status: AgentStatus::Blocked,
            state_change_seq: 20,
            state_labels: vec![("blocked".into(), "needs input".into())],
            tokens: vec![("summary".into(), "waiting for Can".into())],
            focused: false,
            agent_tabs: None,
        },
    ];
    let mut config = Config::default();
    config.ui.agent_panel_sort = crate::config::AgentPanelSortConfig::Priority;
    config.ui.status_indicators = crate::config::StatusIndicatorStyle::Symbols;
    config.ui.sidebar.agents.rows = vec![vec![crate::config::AgentSidebarToken::Agent]];
    config.ui.sidebar.agents.rows_by_agent.insert(
        "pi".into(),
        vec![
            vec![
                crate::config::AgentSidebarToken::StateIcon,
                crate::config::AgentSidebarToken::StateText,
            ],
            vec![
                crate::config::AgentSidebarToken::Agent,
                crate::config::AgentSidebarToken::Custom("summary".into()),
            ],
        ],
    );
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&config));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());

    let frame = state.compose(106, 30).expect("agent sidebar frame");
    let text = frame
        .cells
        .chunks(frame.width as usize)
        .map(|row| {
            row.iter()
                .map(|cell| cell.symbol.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("× needs input"), "frame: {text}");
    assert!(text.contains("pi two"), "frame: {text}");
    assert!(text.contains("waiting for"), "frame: {text}");
    assert_eq!(
        state
            .hits
            .agents
            .first()
            .map(|(_, pane_id)| pane_id.as_str()),
        Some("pane_2")
    );

    let first = state.hits.agents[0].0;
    let click = state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: first.x,
        row: first.y,
        modifiers: KeyModifiers::empty(),
    })]);
    let [ClientShellAction::Endpoint { request, .. }] = &click.actions[..] else {
        panic!("agent row should focus through endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::PaneFocus(target) if target.pane_id == "pane_2"
    ));

    state.compose(106, 10).expect("short agent sidebar frame");
    assert_eq!(
        state
            .hits
            .agents
            .first()
            .map(|(_, pane_id)| pane_id.as_str()),
        Some("pane_2")
    );
    let body = state.hits.agent_body;
    state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: body.x,
        row: body.y,
        modifiers: KeyModifiers::empty(),
    })]);
    state
        .compose(106, 10)
        .expect("scrolled agent sidebar frame");
    assert_eq!(
        state
            .hits
            .agents
            .first()
            .map(|(_, pane_id)| pane_id.as_str()),
        Some("pane_1")
    );

    state.sidebar_collapsed = true;
    let compact = state.compose(106, 30).expect("compact agent sidebar frame");
    let blocked = state
        .hits
        .agents
        .iter()
        .find(|(_, pane_id)| pane_id == "pane_2")
        .expect("blocked compact agent")
        .0;
    let row_start = blocked.y as usize * compact.width as usize + blocked.x as usize;
    assert_ne!(compact.cells[row_start].fg, compact.cells[row_start + 2].fg);
    assert_eq!(compact.cells[row_start].bg, compact.cells[row_start + 2].bg);
}

fn agent_tabs_fixture(
    active: &str,
    result: Option<crate::protocol::ClientShellAgentTabResult>,
    tabs: Vec<crate::protocol::ClientShellAgentTab>,
) -> crate::protocol::ClientShellAgentTabs {
    crate::protocol::ClientShellAgentTabs {
        instance_id: "inst-1".into(),
        binding_id: "bind-1".into(),
        seq: 7,
        active_session_id: Some(active.into()),
        tabs,
        result,
    }
}

fn two_tab_snapshot(revision: u64) -> ClientShellSnapshot {
    use crate::protocol::{ClientShellAgentTab, ClientShellAgentTabState};
    let mut snapshot = snapshot();
    snapshot.revision = revision;
    snapshot.agents = vec![ClientShellAgent {
        pane_id: "pane_1".into(),
        workspace_id: "ws_1".into(),
        tab_id: "tab_1".into(),
        name: Some("opencode".into()),
        display_agent: None,
        agent: Some("opencode".into()),
        title: None,
        terminal_title: None,
        terminal_title_stripped: None,
        agent_status: AgentStatus::Idle,
        state_change_seq: 1,
        state_labels: Vec::new(),
        tokens: Vec::new(),
        focused: true,
        agent_tabs: Some(agent_tabs_fixture(
            "sess-b",
            None,
            vec![
                ClientShellAgentTab {
                    session_id: "sess-a".into(),
                    title: "Alpha".into(),
                    state: ClientShellAgentTabState::Working,
                },
                ClientShellAgentTab {
                    session_id: "sess-b".into(),
                    title: "Beta".into(),
                    state: ClientShellAgentTabState::Idle,
                },
            ],
        )),
    }];
    snapshot
}

#[test]
fn expanded_parent_status_aggregates_all_agent_tabs() {
    use crate::protocol::{ClientShellAgentTab, ClientShellAgentTabState};
    fn parent_status(
        states: Option<&[ClientShellAgentTabState]>,
        panel_status: AgentStatus,
        collapsed: bool,
    ) -> AgentStatus {
        let mut snapshot = snapshot();
        let tabs = states.map(|states| {
            agent_tabs_fixture(
                "sess-0",
                None,
                states
                    .iter()
                    .enumerate()
                    .map(|(index, state)| ClientShellAgentTab {
                        session_id: format!("sess-{index}"),
                        title: format!("Tab {index}"),
                        state: *state,
                    })
                    .collect(),
            )
        });
        snapshot.agents = vec![ClientShellAgent {
            pane_id: "pane_1".into(),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: Some("opencode".into()),
            display_agent: None,
            agent: Some("opencode".into()),
            title: None,
            terminal_title: None,
            terminal_title_stripped: None,
            agent_status: panel_status,
            state_change_seq: 1,
            state_labels: Vec::new(),
            tokens: Vec::new(),
            focused: true,
            agent_tabs: tabs,
        }];
        let config = ClientShellConfig::from_config(&Config::default());
        let collapsed_groups = if collapsed {
            std::collections::HashSet::from(["pane_1".to_owned()])
        } else {
            std::collections::HashSet::new()
        };
        crate::client::shell::agent_sidebar::agent_row(
            &snapshot,
            "pane_1",
            &config,
            None,
            &collapsed_groups,
            true,
            None,
            0,
        )
        .expect("agent row")
        .status
    }
    use ClientShellAgentTabState::*;
    // Expanded parent: a background blocked tab raises the idle parent.
    assert_eq!(
        parent_status(Some(&[Idle, Blocked]), AgentStatus::Idle, false),
        AgentStatus::Blocked
    );
    assert_eq!(
        parent_status(Some(&[Idle, Working]), AgentStatus::Idle, false),
        AgentStatus::Working
    );
    // Collapsed parent keeps the same priority aggregate.
    assert_eq!(
        parent_status(Some(&[Blocked, Working]), AgentStatus::Idle, true),
        AgentStatus::Blocked
    );
    assert_eq!(
        parent_status(Some(&[Idle, Idle]), AgentStatus::Working, false),
        AgentStatus::Idle
    );
    // Unknown-only (done arrives as unknown) falls back to the panel.
    assert_eq!(
        parent_status(Some(&[Unknown, Unknown]), AgentStatus::Working, false),
        AgentStatus::Working
    );
    // Without a tabs snapshot the panel status is used unchanged.
    assert_eq!(
        parent_status(None, AgentStatus::Working, false),
        AgentStatus::Working
    );
    assert_eq!(
        parent_status(None, AgentStatus::Idle, true),
        AgentStatus::Idle
    );
}

#[test]
fn agent_navigation_moves_across_parents_and_children() {
    let mut projected = two_tab_snapshot(1);
    let mut second = projected.agents[0].clone();
    second.pane_id = "pane_2".into();
    second.focused = false;
    second.agent_tabs = None;
    projected.agents.push(second);
    let mut config = Config::default();
    config.keys.agent_navigation = crate::config::BindingConfig::one("prefix+a");
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&config));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state.compose(106, 30).expect("agents frame");

    let send_key = |state: &mut ClientShellState, code: KeyCode| {
        state.handle_raw_events(vec![RawInputEvent::Key(crate::input::TerminalKey::new(
            code,
            KeyModifiers::empty(),
        ))])
    };
    let target = |state: &ClientShellState| {
        state
            .navigate_agent_target
            .as_ref()
            .map(|target| (target.pane_id.clone(), target.session_id.clone()))
    };

    // Enter agent navigation through the prefix binding.
    state.mode = ClientShellMode::Prefix;
    send_key(&mut state, KeyCode::Char('a'));
    assert_eq!(state.mode, ClientShellMode::Navigate);
    assert_eq!(target(&state), Some(("pane_1".into(), None)));

    // Down walks parent -> tab children -> next parent, wrapping around.
    send_key(&mut state, KeyCode::Down);
    assert_eq!(
        target(&state),
        Some(("pane_1".into(), Some("sess-a".into())))
    );
    // The selected child is flagged for rendering.
    let rows = crate::client::shell::agent_sidebar::agent_rows(
        state.snapshot.as_deref().expect("snapshot"),
        &state.config,
        None,
        &state.agent_tabs_collapsed,
        true,
        state.navigate_agent_target.as_ref(),
        0,
    );
    assert!(rows[0]
        .tab_children
        .iter()
        .any(|child| child.navigate_selected && child.target.session_id == "sess-a"));
    send_key(&mut state, KeyCode::Down);
    assert_eq!(
        target(&state),
        Some(("pane_1".into(), Some("sess-b".into())))
    );
    send_key(&mut state, KeyCode::Down);
    assert_eq!(target(&state), Some(("pane_2".into(), None)));
    send_key(&mut state, KeyCode::Down);
    assert_eq!(
        target(&state),
        Some(("pane_1".into(), None)),
        "wraps to first row"
    );
    send_key(&mut state, KeyCode::Up);
    assert_eq!(target(&state), Some(("pane_2".into(), None)), "wraps back");

    // Left collapses the focused parent's children; Right expands them.
    send_key(&mut state, KeyCode::Down);
    send_key(&mut state, KeyCode::Left);
    assert!(state.agent_tabs_collapsed.contains("pane_1"));
    send_key(&mut state, KeyCode::Down);
    assert_eq!(
        target(&state),
        Some(("pane_2".into(), None)),
        "children skipped"
    );
    send_key(&mut state, KeyCode::Up);
    send_key(&mut state, KeyCode::Right);
    assert!(!state.agent_tabs_collapsed.contains("pane_1"));
    send_key(&mut state, KeyCode::Down);
    assert_eq!(
        target(&state),
        Some(("pane_1".into(), Some("sess-a".into())))
    );

    // Enter on a child requests focus of that exact tab and exits.
    let outcome = send_key(&mut state, KeyCode::Enter);
    assert_eq!(state.mode, ClientShellMode::Terminal);
    assert_eq!(target(&state), None);
    assert!(
        outcome.actions.iter().any(|action| matches!(
            action,
            ClientShellAction::Endpoint { request, .. }
                if matches!(
                    &request.method,
                    crate::api::schema::Method::PaneRequestAgentTabFocus(params)
                        if params.session_id == "sess-a"
                )
        )),
        "child enter must request its session: {:?}",
        outcome.actions
    );

    // Enter on a parent focuses its pane.
    state.mode = ClientShellMode::Prefix;
    send_key(&mut state, KeyCode::Char('a'));
    send_key(&mut state, KeyCode::Down);
    send_key(&mut state, KeyCode::Down);
    send_key(&mut state, KeyCode::Down);
    assert_eq!(target(&state), Some(("pane_2".into(), None)));
    let outcome = send_key(&mut state, KeyCode::Enter);
    assert_eq!(state.mode, ClientShellMode::Terminal);
    assert!(
        outcome.actions.iter().any(|action| matches!(
            action,
            ClientShellAction::Endpoint { request, .. }
                if matches!(
                    &request.method,
                    crate::api::schema::Method::PaneFocus(target)
                        if target.pane_id == "pane_2"
                )
        )),
        "parent enter must focus the pane: {:?}",
        outcome.actions
    );

    // Esc cancels without any focus action.
    state.mode = ClientShellMode::Prefix;
    send_key(&mut state, KeyCode::Char('a'));
    assert_eq!(state.mode, ClientShellMode::Navigate);
    let outcome = send_key(&mut state, KeyCode::Esc);
    assert_eq!(state.mode, ClientShellMode::Terminal);
    assert_eq!(target(&state), None);
    assert!(outcome.actions.is_empty());
}

fn surface_at(revision: u64) -> PaneSurfaceFrame {
    let mut frame = surface();
    frame.projection_revision = revision;
    frame
}

fn frame_text(frame: &FrameData) -> String {
    frame
        .cells
        .chunks(frame.width as usize)
        .map(|row| {
            row.iter()
                .map(|cell| cell.symbol.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn mouse_down(column: u16, row: u16) -> RawInputEvent {
    RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::empty(),
    })
}

#[test]
fn agent_tab_children_render_hit_test_and_confirm_focus_once() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(two_tab_snapshot(1)));
    state.set_pane_surface(surface_at(1));
    let frame = state.compose(106, 30).expect("agent tabs frame");
    let text = frame_text(&frame);
    assert!(text.contains("▾"), "frame: {text}");
    assert!(text.contains("Alpha"), "frame: {text}");
    assert!(text.contains("Beta"), "frame: {text}");
    assert!(text.contains("›"), "frame: {text}");
    assert_eq!(state.hits.agent_tab_toggles.len(), 1);
    assert_eq!(state.hits.agent_tab_children.len(), 2);
    let child_a = state.hits.agent_tab_children[0].clone();
    assert_eq!(child_a.1.session_id, "sess-a");
    assert_eq!(child_a.1.instance_id, "inst-1");
    assert_eq!(child_a.1.binding_id, "bind-1");
    assert_eq!(state.hits.agent_tab_children[1].1.session_id, "sess-b");
    assert_ne!(child_a.0.y, state.hits.agent_tab_children[1].0.y);

    let click = state.handle_raw_events(vec![mouse_down(child_a.0.x + 3, child_a.0.y)]);
    let [ClientShellAction::Endpoint { request, .. }] = &click.actions[..] else {
        panic!("child click should request tab focus through the endpoint API");
    };
    let crate::api::schema::Method::PaneRequestAgentTabFocus(params) = &request.method else {
        panic!(
            "child click must not focus the pane directly: {:?}",
            request.method
        );
    };
    assert_eq!(params.pane_id, "pane_1");
    assert_eq!(params.instance_id, "inst-1");
    assert_eq!(params.binding_id, "bind-1");
    assert_eq!(params.session_id, "sess-a");
    let request_id = params.request_id.clone();
    assert!(state.agent_tab_focus_pending.is_some());

    // Confirmed snapshot: the tick drains exactly one pane focus.
    let mut confirmed = two_tab_snapshot(2);
    confirmed.agents[0].agent_tabs = Some(agent_tabs_fixture(
        "sess-a",
        Some(crate::protocol::ClientShellAgentTabResult {
            request_id: request_id.clone(),
            outcome: crate::protocol::ClientShellAgentTabOutcome::Focused,
        }),
        confirmed.agents[0]
            .agent_tabs
            .as_ref()
            .expect("tabs fixture")
            .tabs
            .clone(),
    ));
    state.set_snapshot(Box::new(confirmed));
    state.set_pane_surface(surface_at(2));
    let mut outcome = ClientShellInput::default();
    assert!(state.tick_agent_tab_focus(std::time::Instant::now(), &mut outcome));
    assert!(matches!(
        &outcome.actions[..],
        [ClientShellAction::Endpoint { request, .. }]
            if matches!(&request.method, crate::api::schema::Method::PaneFocus(target)
                if target.pane_id == "pane_1")
    ));
    assert!(state.agent_tab_focus_pending.is_none());

    // A late duplicate confirmation must not focus again.
    let mut outcome = ClientShellInput::default();
    state.tick_agent_tab_focus(std::time::Instant::now(), &mut outcome);
    assert!(outcome.actions.is_empty());
}

#[test]
fn agent_tab_toggle_persists_manual_collapse_through_one_tab() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(two_tab_snapshot(1)));
    state.set_pane_surface(surface_at(1));
    state.compose(106, 30).expect("expanded frame");
    assert_eq!(state.hits.agent_tab_children.len(), 2);

    // Arrow click only toggles; it emits no endpoint action.
    let toggle = state.hits.agent_tab_toggles[0].0;
    let click = state.handle_raw_events(vec![mouse_down(toggle.x, toggle.y)]);
    assert!(click.actions.is_empty());
    assert!(state.agent_tabs_collapsed.contains("pane_1"));
    let frame = state.compose(106, 30).expect("collapsed frame");
    let text = frame_text(&frame);
    assert!(text.contains("▸"), "frame: {text}");
    assert!(!text.contains("Alpha"), "frame: {text}");
    assert!(state.hits.agent_tab_children.is_empty());

    // 2 -> 1: stock row, no toggle or children.
    let mut one = two_tab_snapshot(2);
    one.agents[0]
        .agent_tabs
        .as_mut()
        .expect("tabs fixture")
        .tabs
        .retain(|tab| tab.session_id == "sess-a");
    state.set_snapshot(Box::new(one));
    state.set_pane_surface(surface_at(2));
    state.compose(106, 30).expect("one-tab frame");
    assert!(state.hits.agent_tab_toggles.is_empty());
    assert!(state.hits.agent_tab_children.is_empty());

    // 1 -> 2: manual collapse from before is still applied.
    state.set_snapshot(Box::new(two_tab_snapshot(3)));
    state.set_pane_surface(surface_at(3));
    let frame = state.compose(106, 30).expect("two-tab frame");
    let text = frame_text(&frame);
    assert!(!text.contains("Alpha"), "frame: {text}");
    assert!(state.hits.agent_tab_children.is_empty());

    // Toggling again expands without moving focus.
    let toggle = state.hits.agent_tab_toggles[0].0;
    let focused_before = state
        .snapshot
        .as_deref()
        .and_then(|s| s.focused_pane_id.clone());
    let click = state.handle_raw_events(vec![mouse_down(toggle.x, toggle.y)]);
    assert!(click.actions.is_empty());
    assert_eq!(
        state
            .snapshot
            .as_deref()
            .and_then(|s| s.focused_pane_id.clone()),
        focused_before
    );
    state.compose(106, 30).expect("re-expanded frame");
    assert_eq!(state.hits.agent_tab_children.len(), 2);
}

#[test]
fn agent_tab_focus_times_out_and_late_result_does_not_focus() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(two_tab_snapshot(1)));
    state.set_pane_surface(surface_at(1));
    state.compose(106, 30).expect("agent tabs frame");
    let child_a = state.hits.agent_tab_children[0].clone();
    let click = state.handle_raw_events(vec![mouse_down(child_a.0.x + 3, child_a.0.y)]);
    let request_id = match &click.actions[..] {
        [ClientShellAction::Endpoint { request, .. }] => match &request.method {
            crate::api::schema::Method::PaneRequestAgentTabFocus(params) => {
                params.request_id.clone()
            }
            other => panic!("unexpected method: {other:?}"),
        },
        _ => panic!("child click should produce one endpoint action"),
    };
    assert!(state.agent_tab_focus_pending.is_some());

    let mut outcome = ClientShellInput::default();
    let after_deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
    assert!(state.tick_agent_tab_focus(after_deadline, &mut outcome));
    assert!(state.agent_tab_focus_pending.is_none());
    assert!(state.endpoint_error.is_some());
    assert!(outcome.actions.is_empty());

    // The confirmation arriving after the deadline has no right to focus.
    let mut late = two_tab_snapshot(2);
    late.agents[0].agent_tabs = Some(agent_tabs_fixture(
        "sess-a",
        Some(crate::protocol::ClientShellAgentTabResult {
            request_id,
            outcome: crate::protocol::ClientShellAgentTabOutcome::Focused,
        }),
        late.agents[0]
            .agent_tabs
            .as_ref()
            .expect("tabs fixture")
            .tabs
            .clone(),
    ));
    state.set_snapshot(Box::new(late));
    state.set_pane_surface(surface_at(2));
    let mut outcome = ClientShellInput::default();
    state.tick_agent_tab_focus(std::time::Instant::now(), &mut outcome);
    assert!(outcome.actions.is_empty());
}

#[test]
fn agent_close_button_closes_the_harness_not_the_pane() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(two_tab_snapshot(1)));
    state.set_pane_surface(surface_at(1));
    let frame = state.compose(106, 30).expect("agent close frame");
    let text = frame_text(&frame);
    assert!(text.contains('×'), "frame: {text}");
    assert_eq!(state.hits.agent_close_buttons.len(), 1);
    let (rect, pane_id) = state.hits.agent_close_buttons[0].clone();
    assert_eq!(pane_id, "pane_1");
    assert_eq!(rect.width, 2);

    // The click closes the harness process in the pane via agent.close;
    // it must not focus the pane or close the pane itself.
    let click = state.handle_raw_events(vec![mouse_down(rect.x, rect.y)]);
    assert!(matches!(
        &click.actions[..],
        [ClientShellAction::Endpoint { request, .. }]
            if matches!(&request.method, crate::api::schema::Method::AgentClose(target)
                if target.target == "pane_1")
    ));
    assert!(state.overlay.is_none());
}

#[test]
fn muted_agent_sidebar_rows_do_not_stack_terminal_faint() {
    let mut projected = snapshot();
    projected.tabs[0].label = "second".into();
    projected.tabs[0].custom_label = true;
    projected.agents = vec![ClientShellAgent {
        pane_id: "pane_1".into(),
        workspace_id: "ws_1".into(),
        tab_id: "tab_1".into(),
        name: Some("reviewer".into()),
        display_agent: None,
        agent: Some("pi".into()),
        title: None,
        terminal_title: None,
        terminal_title_stripped: None,
        agent_status: AgentStatus::Working,
        state_change_seq: 1,
        state_labels: Vec::new(),
        tokens: Vec::new(),
        focused: true,
        agent_tabs: None,
    }];
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    let frame = state.compose(106, 30).expect("agent sidebar frame");
    let row = state.hits.agents.first().expect("agent row hit").0;
    let buffer = frame.to_ratatui_buffer().expect("agent sidebar buffer");

    for (label, needle) in [("tab", "second"), ("agent", "reviewer"), ("separator", "·")] {
        let (x, y) = cell_symbol_position(&frame, row, needle);
        let cell = buffer.cell((x, y)).expect("muted sidebar cell");
        assert!(
            !cell.modifier.contains(Modifier::DIM),
            "{label} cell at ({x},{y}) should not stack terminal faint: {cell:?}"
        );
    }
}

#[test]
fn workspace_state_text_does_not_stack_terminal_faint() {
    use crate::config::SpaceSidebarToken;

    let mut config = Config::default();
    config.ui.sidebar.spaces.rows = vec![
        vec![SpaceSidebarToken::StateIcon, SpaceSidebarToken::Workspace],
        vec![SpaceSidebarToken::StateText],
    ];
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&config));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    let frame = state.compose(106, 30).expect("workspace sidebar frame");
    let rect = state.hits.workspaces.first().expect("workspace hit").rect;
    let buffer = frame.to_ratatui_buffer().expect("workspace sidebar buffer");
    let (x, y) = cell_symbol_position(&frame, rect, "idle");
    let cell = buffer.cell((x, y)).expect("workspace state text cell");
    assert!(
        !cell.modifier.contains(Modifier::DIM),
        "workspace state text at ({x},{y}) should not stack terminal faint: {cell:?}"
    );
}

#[test]
fn active_agent_view_controls_sidebar_order_and_focus_indices() {
    let mut projected = snapshot();
    let mut second_pane = projected.panes[0].clone();
    second_pane.pane_id = "pane_2".into();
    second_pane.focused = false;
    projected.panes.push(second_pane.clone());
    let mut third_pane = second_pane;
    third_pane.pane_id = "pane_3".into();
    projected.panes.push(third_pane);
    projected.agents = vec![
        ClientShellAgent {
            pane_id: "pane_1".into(),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: Some("first".into()),
            display_agent: None,
            agent: Some("pi".into()),
            title: None,
            terminal_title: None,
            terminal_title_stripped: None,
            agent_status: AgentStatus::Idle,
            state_change_seq: 1,
            state_labels: Vec::new(),
            tokens: Vec::new(),
            focused: true,
            agent_tabs: None,
        },
        ClientShellAgent {
            pane_id: "pane_2".into(),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: Some("second".into()),
            display_agent: None,
            agent: Some("pi".into()),
            title: None,
            terminal_title: None,
            terminal_title_stripped: None,
            agent_status: AgentStatus::Blocked,
            state_change_seq: 2,
            state_labels: Vec::new(),
            tokens: Vec::new(),
            focused: false,
            agent_tabs: None,
        },
        ClientShellAgent {
            pane_id: "pane_3".into(),
            workspace_id: "ws_1".into(),
            tab_id: "tab_1".into(),
            name: Some("third".into()),
            display_agent: None,
            agent: Some("pi".into()),
            title: None,
            terminal_title: None,
            terminal_title_stripped: None,
            agent_status: AgentStatus::Idle,
            state_change_seq: 3,
            state_labels: Vec::new(),
            tokens: Vec::new(),
            focused: false,
            agent_tabs: None,
        },
    ];
    projected.agent_view_label = Some("review".into());
    projected.agent_order = vec!["pane_2".into(), "pane_3".into()];
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state.compose(106, 30).expect("filtered agent sidebar");
    assert_eq!(
        state
            .hits
            .agents
            .iter()
            .map(|(_, pane_id)| pane_id.as_str())
            .collect::<Vec<_>>(),
        vec!["pane_2", "pane_3"]
    );
    assert_eq!(state.hits.agent_sort_toggle, Rect::default());

    let mut focus = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::FocusAgent(0)),
        &mut focus,
    );
    assert!(matches!(
        &focus.actions[..],
        [ClientShellAction::Endpoint { request, .. }]
            if matches!(
                &request.method,
                crate::api::schema::Method::PaneFocus(target) if target.pane_id == "pane_2"
            )
    ));

    let mut next = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::NextAgent),
        &mut next,
    );
    assert!(matches!(
        &next.actions[..],
        [ClientShellAction::Endpoint { request, .. }]
            if matches!(
                &request.method,
                crate::api::schema::Method::PaneFocus(target) if target.pane_id == "pane_2"
            )
    ));
}

#[test]
fn agent_sort_toggle_is_client_local_and_persists_per_endpoint() {
    let path = std::env::temp_dir().join(format!(
        "herdr-shell-agent-sort-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos()
    ));
    let mut projected = snapshot();
    projected.agents.push(ClientShellAgent {
        pane_id: "pane_1".into(),
        workspace_id: "ws_1".into(),
        tab_id: "tab_1".into(),
        name: Some("pi".into()),
        display_agent: None,
        agent: Some("pi".into()),
        title: None,
        terminal_title: None,
        terminal_title_stripped: None,
        agent_status: AgentStatus::Working,
        state_change_seq: 1,
        state_labels: Vec::new(),
        tokens: Vec::new(),
        focused: true,
        agent_tabs: None,
    });
    let config =
        ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone());
    let mut state = ClientShellState::new(config);
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state.compose(106, 30).expect("agent sidebar frame");
    let toggle = state.hits.agent_sort_toggle;

    let click = state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: toggle.x,
        row: toggle.y,
        modifiers: KeyModifiers::empty(),
    })]);

    assert_eq!(
        state.config.agent_panel_sort,
        crate::config::AgentPanelSortConfig::Priority
    );
    assert!(click.actions.is_empty());
    let reloaded_config =
        ClientShellConfig::from_config(&Config::default()).with_preferences_path(path.clone());
    let reloaded = ClientShellState::new(reloaded_config);
    assert_eq!(
        reloaded.config.agent_panel_sort,
        crate::config::AgentPanelSortConfig::Priority
    );
    assert!(reloaded.agent_panel_sort_manual);
    std::fs::remove_file(path).expect("remove agent sort preferences");
}

#[test]
fn workspace_actions_preserve_selected_target_and_client_confirmation() {
    let mut snapshot = snapshot();
    let mut second = snapshot.workspaces[0].clone();
    second.workspace_id = "ws_2".into();
    second.number = 2;
    second.label = "second".into();
    second.focused = false;
    snapshot.workspaces.push(second);
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot));
    state.mode = ClientShellMode::Navigate;
    state.navigate_workspace_id = state.navigation_target(&ClientEndpointId::Local, "ws_2");

    let rename = state.handle_raw_events(vec![RawInputEvent::Key(crate::input::TerminalKey::new(
        KeyCode::Char('w'),
        KeyModifiers::SHIFT,
    ))]);
    assert!(rename.actions.is_empty());
    assert!(matches!(
        state.overlay.as_ref(),
        Some(ClientShellOverlay::Rename(ClientRenameOverlay {
            target: ClientRenameTarget::Workspace { workspace_id },
            ..
        })) if workspace_id == "ws_2"
    ));
    assert!(state.handle_input_bytes(&[0x15]).actions.is_empty());
    assert!(state.handle_input_bytes(b"renamed").actions.is_empty());
    let save = state.handle_input_bytes(b"\r");
    let [ClientShellAction::Endpoint { request, .. }] = &save.actions[..] else {
        panic!("workspace rename should use endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::WorkspaceRename(params)
            if params.workspace_id == "ws_2" && params.label == "renamed"
    ));

    state.navigate_workspace_id = state.navigation_target(&ClientEndpointId::Local, "ws_2");
    let mut close = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::CloseWorkspace),
        &mut close,
    );
    assert!(close.actions.is_empty());
    assert!(matches!(
        state.overlay.as_ref(),
        Some(ClientShellOverlay::ConfirmClose(ClientConfirmCloseOverlay {
            workspace_id,
            ..
        })) if workspace_id == "ws_2"
    ));
    let confirm = state.handle_input_bytes(b"\r");
    let [ClientShellAction::Endpoint { request, .. }] = &confirm.actions[..] else {
        panic!("workspace confirmation should use endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::WorkspaceClose(params)
            if params.workspace_id == "ws_2" && !params.close_group
    ));
}

#[test]
fn desktop_workspace_navigation_reveals_overflowing_selection() {
    let mut projected = snapshot();
    for index in 2..=8 {
        let mut workspace = projected.workspaces[0].clone();
        workspace.workspace_id = format!("ws_{index}");
        workspace.number = index;
        workspace.label = format!("workspace-{index}");
        workspace.focused = false;
        projected.workspaces.push(workspace);
    }
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    state.mode = ClientShellMode::Navigate;
    state.navigate_workspace_id = state.navigation_target(&ClientEndpointId::Local, "ws_1");
    state.compose(106, 12).expect("overflowing sidebar");

    for _ in 0..6 {
        state.handle_input_bytes(b"\x1b[B");
        state.compose(106, 12).expect("revealed workspace");
        let selected = state
            .navigate_workspace_id
            .as_ref()
            .expect("selection")
            .workspace_id
            .as_str();
        assert!(
            state
                .hits
                .workspaces
                .iter()
                .any(|hit| hit.workspace_id == selected),
            "{selected} should remain visible"
        );
    }
}

#[test]
fn named_workspace_overlay_targets_projected_source_workspace() {
    let mut config = Config::default();
    config.ui.prompt_new_workspace_name = true;
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&config));
    state.set_snapshot(Box::new(snapshot()));
    let mut open = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::NewWorkspace),
        &mut open,
    );
    assert!(matches!(
        state.overlay.as_ref(),
        Some(ClientShellOverlay::Rename(ClientRenameOverlay {
            input: value,
            target: ClientRenameTarget::NewWorkspace {
                source_workspace_id,
                ..
            },
            ..
        })) if value.as_str() == "repo" && source_workspace_id.as_deref() == Some("ws_1")
    ));
    let create = state.handle_input_bytes(b"\r");
    let [ClientShellAction::Endpoint { request, .. }] = &create.actions[..] else {
        panic!("named workspace should use endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::WorkspaceCreate(params)
            if params.source_workspace_id.as_deref() == Some("ws_1")
                && params.cwd.as_deref() == Some("/repo")
                && params.label.is_none()
    ));
}

#[test]
fn navigate_mode_selects_workspace_locally_then_focuses_by_stable_id() {
    let mut snapshot = snapshot();
    let mut second = snapshot.workspaces[0].clone();
    second.workspace_id = "ws_2".into();
    second.number = 2;
    second.label = "second".into();
    second.focused = false;
    snapshot.workspaces.push(second);
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot));
    state.set_pane_surface(surface());

    assert!(state.handle_input_bytes(&[0x02]).actions.is_empty());
    let enter_navigate = state.handle_input_bytes(b"w");
    assert!(enter_navigate.repaint);
    assert_eq!(state.mode, ClientShellMode::Navigate);
    assert_eq!(
        state.navigate_workspace_id,
        state.navigation_target(&ClientEndpointId::Local, "ws_1")
    );

    let invalid = state.handle_input_bytes(b"9");
    assert!(invalid.actions.is_empty());
    assert_eq!(state.mode, ClientShellMode::Navigate);
    assert_eq!(
        state.navigate_workspace_id,
        state.navigation_target(&ClientEndpointId::Local, "ws_1")
    );

    let move_selection = state.handle_input_bytes(b"\x1b[B");
    assert!(move_selection.actions.is_empty());
    assert_eq!(
        state.navigate_workspace_id,
        state.navigation_target(&ClientEndpointId::Local, "ws_2")
    );
    let frame = state.compose(106, 20).expect("navigate frame");
    let text = frame
        .cells
        .chunks(frame.width as usize)
        .map(|row| {
            row.iter()
                .map(|cell| cell.symbol.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("second"));
    assert!(text.contains("NAVIGATE"));

    let focus = state.handle_input_bytes(b"\r");
    let [ClientShellAction::Endpoint { request, .. }] = &focus.actions[..] else {
        panic!("selected workspace should use endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::WorkspaceFocus(target)
            if target.workspace_id == "ws_2"
    ));
    assert_eq!(state.mode, ClientShellMode::Terminal);
}

#[test]
fn worktree_create_previews_the_endpoint_owned_checkout_path() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    let mut prepare = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::NewWorktree),
        &mut prepare,
    );
    let [ClientShellAction::Endpoint { request, .. }] = &prepare.actions[..] else {
        panic!("new worktree should prepare through worktree.list");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::WorktreeList(params)
            if params.workspace_id.as_deref() == Some("ws_1")
    ));
    let request_id = request.id.clone();
    assert!(
        state
            .handle_endpoint_result("boot-1", &request_id, Ok(worktree_list_result(None)))
            .0
    );
    let frame = state.compose(106, 30).expect("new worktree modal");
    let text = frame
        .cells
        .chunks(frame.width as usize)
        .map(|row| {
            row.iter()
                .map(|cell| cell.symbol.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("new worktree"));
    assert!(text.contains("create and open"));
    assert!(frame.cursor.as_ref().is_some_and(|cursor| cursor.visible));

    assert!(state
        .handle_input_bytes(b"feature/client-shell")
        .actions
        .is_empty());
    assert!(matches!(
        &state.overlay,
        Some(ClientShellOverlay::WorktreeCreate(create))
            if create.checkout_path
                == "/tmp/herdr-worktrees/repo/feature-client-shell"
    ));
    let submit = state.handle_input_bytes(b"\r");
    let [ClientShellAction::Endpoint { request, .. }] = &submit.actions[..] else {
        panic!("worktree create should use endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::WorktreeCreate(params)
            if params.workspace_id.as_deref() == Some("ws_1")
                && params.branch.as_deref() == Some("feature/client-shell")
                && params.path.is_none()
                && !params.focus
    ));
}

#[test]
fn unavailable_worktree_create_does_not_wedge_the_overlay() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    let mut prepare = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::NewWorktree),
        &mut prepare,
    );
    let [ClientShellAction::Endpoint { request, .. }] = &prepare.actions[..] else {
        panic!("new worktree should prepare through worktree.list");
    };
    state.handle_endpoint_result("boot-1", &request.id, Ok(worktree_list_result(None)));
    state.set_endpoint_methods(Some(vec!["worktree.list".into()]));
    state.handle_input_bytes(b"feature/unavailable");

    let submit = state.handle_input_bytes(b"\r");

    assert!(submit.actions.is_empty());
    assert!(matches!(
        &state.overlay,
        Some(ClientShellOverlay::WorktreeCreate(create)) if !create.creating
    ));
    assert!(state
        .visible_endpoint_notice
        .as_ref()
        .is_some_and(|notice| notice.key.code == "worktree.create"));
}

#[test]
fn worktree_action_errors_expire_without_more_input() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());

    let mut guard = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::RemoveWorktree),
        &mut guard,
    );
    let message = "This workspace is not a Herdr-managed worktree checkout.";
    assert_eq!(state.endpoint_error.as_deref(), Some(message));

    let deadline = state.endpoint_error_deadline.expect("deadline");
    assert!(!state.tick_endpoint_error(deadline - std::time::Duration::from_secs(1)));
    assert_eq!(state.endpoint_error.as_deref(), Some(message));

    assert!(state.tick_endpoint_error(deadline + std::time::Duration::from_millis(1)));
    assert!(state.endpoint_error.is_none());

    // A repeated identical message must start a fresh lifetime instead of
    // inheriting the earlier deadline.
    let before_repeat = std::time::Instant::now();
    state.set_endpoint_error(message);
    assert!(
        state.endpoint_error_deadline.expect("deadline")
            >= before_repeat + std::time::Duration::from_secs(5)
    );
}

#[test]
fn worktree_prepare_rejection_notice_expires() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    let mut prepare = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::NewWorktree),
        &mut prepare,
    );
    let [ClientShellAction::Endpoint { request, .. }] = &prepare.actions[..] else {
        panic!("new worktree should prepare through worktree.list");
    };
    let request_id = request.id.clone();
    state.handle_endpoint_result(
        "boot-1",
        &request_id,
        Err(ClientShellEndpointError {
            code: Some("not_git_worktree".into()),
            message: "Herdr worktree actions require a workspace inside a Git work tree".into(),
        }),
    );
    let notice = state
        .visible_endpoint_notice
        .as_ref()
        .expect("rejection notice");
    assert!(notice.key.code.contains("not_git_worktree"));
    let deadline = notice.deadline;

    let (_, repaint) = state.tick_notifications(deadline + std::time::Duration::from_millis(1));
    assert!(repaint);
    assert!(state.visible_endpoint_notice.is_none());
}

#[test]
fn worktree_open_filters_and_clicks_a_stable_public_entry() {
    let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
    state.set_snapshot(Box::new(snapshot()));
    state.set_pane_surface(surface());
    let mut prepare = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::OpenWorktree),
        &mut prepare,
    );
    let [ClientShellAction::Endpoint { request, .. }] = &prepare.actions[..] else {
        panic!("open worktree should prepare through worktree.list");
    };
    let request_id = request.id.clone();
    state.handle_endpoint_result("boot-1", &request_id, Ok(worktree_list_result(None)));
    let frame = state.compose(106, 30).expect("open worktree modal");
    let text = frame
        .cells
        .chunks(frame.width as usize)
        .map(|row| {
            row.iter()
                .map(|cell| cell.symbol.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("feature"));
    let row = state.hits.worktree_rows[0].0;
    let open = state.handle_raw_events(vec![RawInputEvent::Mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: row.x + 2,
        row: row.y,
        modifiers: KeyModifiers::empty(),
    })]);
    let [ClientShellAction::Endpoint { request, .. }] = &open.actions[..] else {
        panic!("worktree row should open through endpoint API");
    };
    assert!(matches!(
        &request.method,
        crate::api::schema::Method::WorktreeOpen(params)
            if params.workspace_id.as_deref() == Some("ws_1")
                && params.path.as_deref() == Some("/repo-feature")
                && params.focus
    ));
}

#[test]
fn worktree_remove_escalates_recoverable_failure_to_force_confirmation() {
    for (code, message, expect_force) in [
        ("dirty_worktree_requires_force", "dirty worktree", true),
        (
            "worktree_remove_failed",
            "fatal: '/repo-feature' is not a working tree",
            true,
        ),
        ("worktree_remove_failed", "Permission denied", false),
        ("server_unavailable", "is not a working tree", false),
    ] {
        let mut snapshot = snapshot();
        snapshot.workspaces[0].worktree = Some(ClientShellWorktree {
            key: "repo-key".into(),
            label: "repo".into(),
            is_linked_worktree: true,
        });
        let mut state = ClientShellState::new(ClientShellConfig::from_config(&Config::default()));
        state.set_snapshot(Box::new(snapshot));
        state.set_pane_surface(surface());
        let mut prepare = ClientShellInput::default();
        state.record_binding(
            crate::input::KeybindMatch::Action(crate::input::KeybindAction::RemoveWorktree),
            &mut prepare,
        );
        let [ClientShellAction::Endpoint { request, .. }] = &prepare.actions[..] else {
            panic!("remove worktree should prepare through worktree.list");
        };
        let request_id = request.id.clone();
        state.handle_endpoint_result(
            "boot-1",
            &request_id,
            Ok(worktree_list_result(Some("ws_1"))),
        );
        let remove = state.handle_input_bytes(b"\r");
        let [ClientShellAction::Endpoint { request, .. }] = &remove.actions[..] else {
            panic!("worktree remove should use endpoint API");
        };
        assert!(matches!(
            &request.method,
            crate::api::schema::Method::WorktreeRemove(params)
                if params.workspace_id == "ws_1" && !params.force
        ));
        let request_id = request.id.clone();
        let (_, actions) = state.handle_endpoint_result(
            "boot-1",
            &request_id,
            Err(ClientShellEndpointError {
                code: Some(code.into()),
                message: message.into(),
            }),
        );
        assert!(actions.is_empty(), "failure must not retry automatically");
        let Some(ClientShellOverlay::WorktreeRemove(remove)) = &state.overlay else {
            panic!("failed remove should keep its confirmation");
        };
        assert!(!remove.removing);
        assert_eq!(remove.force_confirmation, expect_force);
        if !expect_force {
            assert_eq!(remove.error.as_deref(), Some(message));
            continue;
        }
        assert!(remove.error.is_none());
        let frame = state.compose(106, 30).expect("force remove modal");
        let text = frame
            .cells
            .chunks(frame.width as usize)
            .map(|row| {
                row.iter()
                    .map(|cell| cell.symbol.as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("delete anyway"));
        assert!(text.contains("permanently deleted"));
        let force = state.handle_input_bytes(b"\r");
        let [ClientShellAction::Endpoint { request, .. }] = &force.actions[..] else {
            panic!("forced worktree remove should use endpoint API");
        };
        assert!(matches!(
            &request.method,
            crate::api::schema::Method::WorktreeRemove(params)
                if params.workspace_id == "ws_1" && params.force
        ));
        let request_id = request.id.clone();
        let (_, actions) = state.handle_endpoint_result(
            "boot-1",
            &request_id,
            Err(ClientShellEndpointError {
                code: Some("worktree_remove_failed".into()),
                message: "fatal: '/repo-feature' is not a working tree".into(),
            }),
        );
        assert!(actions.is_empty());
        let Some(ClientShellOverlay::WorktreeRemove(remove)) = &state.overlay else {
            panic!("forced failure should keep its confirmation");
        };
        assert!(!remove.removing);
        assert_eq!(
            remove.error.as_deref(),
            Some("fatal: '/repo-feature' is not a working tree")
        );
        state.handle_input_bytes(b"\x1b");
        assert!(state.overlay.is_none());
    }
}

#[test]
fn semantic_notifications_use_client_policy_and_stable_navigation_targets() {
    let mut config = ClientShellConfig::from_config(&Config::default());
    config.toast_delivery = crate::config::ToastDelivery::Herdr;
    config.toast_delay_seconds = 0;
    let mut state = ClientShellState::new(config);
    let mut projected = snapshot();
    projected.agents.push(ClientShellAgent {
        pane_id: "pane_2".into(),
        workspace_id: "ws_2".into(),
        tab_id: "tab_2".into(),
        name: None,
        display_agent: Some("codex".into()),
        agent: Some("codex".into()),
        title: None,
        terminal_title: None,
        terminal_title_stripped: None,
        agent_status: AgentStatus::Blocked,
        state_change_seq: 1,
        state_labels: Vec::new(),
        tokens: Vec::new(),
        focused: false,
        agent_tabs: None,
    });
    state.set_snapshot(Box::new(projected));
    state.set_pane_surface(surface());
    let now = std::time::Instant::now();
    let (effects, repaint) = state.receive_notification(
        &ClientEndpointId::Local,
        SemanticNotification {
            kind: SemanticNotificationKind::NeedsAttention,
            title: "codex needs attention".into(),
            body: Some("other · 2".into()),
            sound: Some(SemanticNotificationSound::Request),
            agent: Some("codex".into()),
            workspace_id: Some("ws_2".into()),
            tab_id: Some("tab_2".into()),
            pane_id: Some("pane_2".into()),
            position: None,
        },
        now,
    );
    assert!(repaint);
    assert!(matches!(
        effects.as_slice(),
        [ClientShellNotificationEffect::Sound {
            sound: crate::sound::Sound::Request,
            ..
        }]
    ));
    let frame = state.compose(100, 28).expect("notification frame");
    let rendered = frame
        .cells
        .chunks(frame.width as usize)
        .map(|row| {
            row.iter()
                .map(|cell| cell.symbol.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rendered.contains("codex needs attention"));
    let hit = state.hits.notification_toast;
    let click = || {
        RawInputEvent::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: hit.x,
            row: hit.y,
            modifiers: KeyModifiers::empty(),
        })
    };
    state.mode = ClientShellMode::Navigate;
    let ignored = state.handle_raw_events(vec![click()]);
    assert!(ignored.actions.is_empty());
    assert!(state.visible_notification.is_some());

    state.mode = ClientShellMode::Terminal;
    let outcome = state.handle_raw_events(vec![click()]);
    assert!(outcome.actions.iter().any(|action| matches!(
        action,
        ClientShellAction::Endpoint { request, .. }
            if matches!(
                &request.method,
                crate::api::schema::Method::PaneFocus(params)
                    if params.pane_id == "pane_2"
            )
    )));
    assert!(state.visible_notification.is_none());

    state.receive_notification(
        &ClientEndpointId::Local,
        SemanticNotification {
            kind: SemanticNotificationKind::NeedsAttention,
            title: "codex needs attention".into(),
            body: None,
            sound: None,
            agent: Some("codex".into()),
            workspace_id: Some("ws_2".into()),
            tab_id: Some("tab_2".into()),
            pane_id: Some("pane_2".into()),
            position: None,
        },
        now,
    );
    let mut keybind = ClientShellInput::default();
    state.record_binding(
        crate::input::KeybindMatch::Action(crate::input::KeybindAction::OpenNotificationTarget),
        &mut keybind,
    );
    assert!(keybind.actions.iter().any(|action| matches!(
        action,
        ClientShellAction::Endpoint { request, .. }
            if matches!(
                &request.method,
                crate::api::schema::Method::PaneFocus(params)
                    if params.pane_id == "pane_2"
            )
    )));
    assert!(state.visible_notification.is_none());

    state.receive_notification(
        &ClientEndpointId::Local,
        SemanticNotification {
            kind: SemanticNotificationKind::NeedsAttention,
            title: "first".into(),
            body: None,
            sound: None,
            agent: Some("codex".into()),
            workspace_id: Some("ws_2".into()),
            tab_id: Some("tab_2".into()),
            pane_id: Some("pane_2".into()),
            position: None,
        },
        now,
    );
    assert!(state.visible_notification.is_some());
    state.config.toast_delay_seconds = 1;
    let (_, repaint) = state.receive_notification(
        &ClientEndpointId::Local,
        SemanticNotification {
            kind: SemanticNotificationKind::NeedsAttention,
            title: "replacement".into(),
            body: None,
            sound: None,
            agent: Some("codex".into()),
            workspace_id: Some("ws_2".into()),
            tab_id: Some("tab_2".into()),
            pane_id: Some("pane_2".into()),
            position: None,
        },
        now,
    );
    assert!(repaint);
    assert!(state.visible_notification.is_none());
    assert_eq!(state.pending_notifications.len(), 1);
}
