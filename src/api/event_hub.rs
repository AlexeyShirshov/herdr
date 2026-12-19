#[derive(Clone, Default)]
pub struct EventHub {
    inner: std::sync::Arc<std::sync::Mutex<EventHubState>>,
}

#[derive(Default)]
struct EventHubState {
    next_sequence: u64,
    events: Vec<(u64, crate::api::schema::EventEnvelope)>,
    /// Live OpenCode tab bindings by public pane id: (instance_id, binding_id).
    /// A binding is replaced by a newer subscription and removed when the
    /// subscribing connection drops; it never outlives that connection.
    agent_tab_bindings: std::collections::HashMap<String, (String, String)>,
    /// Panes whose binding was removed by `unbind_agent_tabs`, drained by the
    /// server loop to evict their stored tab snapshots.
    disconnected_agent_tab_panes: Vec<String>,
    next_binding: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EventHistoryError {
    Lost,
    Unavailable,
}

impl EventHub {
    const MAX_EVENTS: usize = 512;

    pub fn push(&self, event: crate::api::schema::EventEnvelope) {
        let Ok(mut state) = self.inner.lock() else {
            return;
        };
        state.next_sequence += 1;
        let sequence = state.next_sequence;
        state.events.push((sequence, event));
        let overflow = state.events.len().saturating_sub(Self::MAX_EVENTS);
        if overflow > 0 {
            state.events.drain(0..overflow);
        }
    }

    pub fn events_after(&self, sequence: u64) -> Vec<(u64, crate::api::schema::EventEnvelope)> {
        let Ok(state) = self.inner.lock() else {
            return Vec::new();
        };
        state
            .events
            .iter()
            .filter(|(event_sequence, _)| *event_sequence > sequence)
            .cloned()
            .collect()
    }

    pub(super) fn events_after_checked(
        &self,
        sequence: u64,
    ) -> Result<Vec<(u64, crate::api::schema::EventEnvelope)>, EventHistoryError> {
        let state = self
            .inner
            .lock()
            .map_err(|_| EventHistoryError::Unavailable)?;
        if state
            .events
            .first()
            .is_some_and(|(first, _)| sequence < first.saturating_sub(1))
        {
            return Err(EventHistoryError::Lost);
        }
        Ok(state
            .events
            .iter()
            .filter(|(event_sequence, _)| *event_sequence > sequence)
            .cloned()
            .collect())
    }

    /// Register a fresh tab binding for a pane, replacing any previous owner.
    pub fn bind_agent_tabs(&self, pane_id: &str, instance_id: &str) -> String {
        let now_nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let Ok(mut state) = self.inner.lock() else {
            return format!("binding-{now_nanos:x}-poisoned");
        };
        state.next_binding = state.next_binding.wrapping_add(1);
        let binding_id = format!("binding-{now_nanos:x}-{}", state.next_binding);
        state.agent_tab_bindings.insert(
            pane_id.to_string(),
            (instance_id.to_string(), binding_id.clone()),
        );
        binding_id
    }

    /// Remove a binding only if it is still the pane's current binding, so a
    /// stale subscription cannot erase its replacement.
    pub fn unbind_agent_tabs(&self, pane_id: &str, binding_id: &str) {
        let Ok(mut state) = self.inner.lock() else {
            return;
        };
        if state
            .agent_tab_bindings
            .get(pane_id)
            .is_some_and(|(_, current)| current == binding_id)
        {
            state.agent_tab_bindings.remove(pane_id);
            state
                .disconnected_agent_tab_panes
                .push(pane_id.to_string());
        }
    }

    /// Drain panes whose tab binding was removed since the last drain, so the
    /// server loop can evict their stored snapshots and repaint clients.
    pub fn take_disconnected_agent_tab_panes(&self) -> Vec<String> {
        let Ok(mut state) = self.inner.lock() else {
            return Vec::new();
        };
        std::mem::take(&mut state.disconnected_agent_tab_panes)
    }

    pub fn agent_tabs_binding_is_current(
        &self,
        pane_id: &str,
        instance_id: &str,
        binding_id: &str,
    ) -> bool {
        let Ok(state) = self.inner.lock() else {
            return false;
        };
        state
            .agent_tab_bindings
            .get(pane_id)
            .is_some_and(|(live_instance, live_binding)| {
                live_instance == instance_id && live_binding == binding_id
            })
    }

    pub fn current_agent_tabs_binding(&self, pane_id: &str) -> Option<(String, String)> {
        let Ok(state) = self.inner.lock() else {
            return None;
        };
        state.agent_tab_bindings.get(pane_id).cloned()
    }

    pub fn current_sequence(&self) -> u64 {
        let Ok(state) = self.inner.lock() else {
            return 0;
        };
        state.next_sequence
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::schema::{EventData, EventEnvelope, EventKind};

    fn event() -> EventEnvelope {
        EventEnvelope {
            event: EventKind::WorkspaceFocused,
            data: EventData::WorkspaceFocused {
                workspace_id: "workspace_1".into(),
            },
        }
    }

    #[test]
    fn checked_history_distinguishes_retained_boundary_from_lost_events() {
        let hub = EventHub::default();
        assert!(hub.events_after_checked(0).unwrap().is_empty());
        for _ in 0..EventHub::MAX_EVENTS {
            hub.push(event());
        }
        assert_eq!(
            hub.events_after_checked(0).unwrap().len(),
            EventHub::MAX_EVENTS
        );
        hub.push(event());
        assert_eq!(hub.events_after_checked(0), Err(EventHistoryError::Lost));
        let retained = hub.events_after_checked(1).unwrap();
        assert_eq!(retained.len(), EventHub::MAX_EVENTS);
        assert_eq!(retained.first().unwrap().0, 2);
        assert_eq!(retained.last().unwrap().0, hub.current_sequence());
        assert!(hub
            .events_after_checked(hub.current_sequence())
            .unwrap()
            .is_empty());
    }

    #[test]
    fn checked_history_reports_unavailable_instead_of_empty_after_poison() {
        let hub = EventHub::default();
        assert!(std::panic::catch_unwind(|| {
            let _guard = hub.inner.lock().unwrap();
            panic!("poison the test event history");
        })
        .is_err());
        assert_eq!(
            hub.events_after_checked(0),
            Err(EventHistoryError::Unavailable)
        );
    }
}
