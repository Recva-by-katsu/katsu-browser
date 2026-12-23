//! Tab/session model: pure state, no rendering.
//!
//! The GUI owns one WebView per tab; this module owns *which* tab is active,
//! each tab's back/forward stacks, pinning, zoom, and incognito flag. Keeping
//! it UI-free makes the tab semantics unit-testable and reusable by any
//! future frontend (desktop now, Android later).

use crate::history::now_unix;

#[derive(Debug, Clone, PartialEq)]
pub struct Tab {
    pub id: u64,
    pub url: String,
    pub title: String,
    pub pinned: bool,
    pub incognito: bool,
    pub zoom: f64,
    pub loading: bool,
    pub back_stack: Vec<String>,
    pub forward_stack: Vec<String>,
    pub last_active: u64,
}

impl Tab {
    fn new(id: u64, url: impl Into<String>, incognito: bool) -> Tab {
        Tab {
            id,
            url: url.into(),
            title: String::new(),
            pinned: false,
            incognito,
            zoom: 1.0,
            loading: true,
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            last_active: now_unix(),
        }
    }

    /// Push the current URL onto the back stack and move to `url`.
    /// A fresh navigation invalidates the forward stack.
    pub fn navigate(&mut self, url: impl Into<String>) {
        let url = url.into();
        if url == self.url {
            return;
        }
        self.back_stack.push(self.url.clone());
        self.forward_stack.clear();
        self.url = url;
        self.loading = true;
    }

    pub fn go_back(&mut self) -> Option<String> {
        let previous = self.back_stack.pop()?;
        self.forward_stack
            .push(std::mem::replace(&mut self.url, previous));
        self.loading = true;
        Some(self.url.clone())
    }

    pub fn go_forward(&mut self) -> Option<String> {
        let next = self.forward_stack.pop()?;
        self.back_stack.push(std::mem::replace(&mut self.url, next));
        self.loading = true;
        Some(self.url.clone())
    }

    pub fn can_go_back(&self) -> bool {
        !self.back_stack.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward_stack.is_empty()
    }
}

#[derive(Debug, Clone, Default)]
pub struct BrowserState {
    pub tabs: Vec<Tab>,
    pub active_id: Option<u64>,
    next_id: u64,
}

impl BrowserState {
    pub fn new() -> Self {
        BrowserState {
            tabs: Vec::new(),
            active_id: None,
            next_id: 1,
        }
    }

    pub fn open_tab(&mut self, url: impl Into<String>, incognito: bool) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(Tab::new(id, url, incognito));
        self.active_id = Some(id);
        id
    }

    pub fn open_new_tab(&mut self) -> u64 {
        self.open_tab("katsu://newtab", false)
    }

    pub fn close_tab(&mut self, id: u64) -> bool {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else {
            return false;
        };
        self.tabs.remove(index);
        if self.active_id == Some(id) {
            self.active_id = self
                .tabs
                .iter()
                .rev()
                .find(|t| !t.pinned)
                .map(|t| t.id)
                .or_else(|| self.tabs.last().map(|t| t.id));
        }
        true
    }

    /// Close every non-pinned tab except `keep_id`.
    pub fn close_others(&mut self, keep_id: u64) {
        self.tabs.retain(|t| t.pinned || t.id == keep_id);
        if self
            .active_id
            .is_some_and(|id| !self.tabs.iter().any(|t| t.id == id))
        {
            self.active_id = self.tabs.last().map(|t| t.id);
        }
    }

    pub fn activate(&mut self, id: u64) -> bool {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
            tab.last_active = now_unix();
            self.active_id = Some(id);
            true
        } else {
            false
        }
    }

    pub fn active(&self) -> Option<&Tab> {
        self.active_id
            .and_then(|id| self.tabs.iter().find(|t| t.id == id))
    }

    pub fn active_mut(&mut self) -> Option<&mut Tab> {
        let id = self.active_id?;
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn find(&self, id: u64) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn find_mut(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn toggle_pin(&mut self, id: u64) -> Option<bool> {
        self.find_mut(id).map(|tab| {
            tab.pinned = !tab.pinned;
            tab.pinned
        })
    }

    /// Duplicate a tab, including its navigation stacks.
    pub fn duplicate(&mut self, id: u64) -> Option<u64> {
        let copy = self.find(id)?.clone();
        let new_id = self.next_id;
        self.next_id += 1;
        let mut tab = copy;
        tab.id = new_id;
        tab.last_active = now_unix();
        self.tabs.push(tab);
        self.active_id = Some(new_id);
        Some(new_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_stacks() {
        let mut state = BrowserState::new();
        let id = state.open_tab("https://example.com/", false);
        state
            .find_mut(id)
            .unwrap()
            .navigate("https://example.com/a");
        state
            .find_mut(id)
            .unwrap()
            .navigate("https://example.com/b");
        assert_eq!(
            state.find_mut(id).unwrap().go_back(),
            Some("https://example.com/a".into())
        );
        assert_eq!(
            state.find_mut(id).unwrap().go_forward(),
            Some("https://example.com/b".into())
        );
        // Fresh navigation clears forward history.
        state
            .find_mut(id)
            .unwrap()
            .navigate("https://example.com/c");
        assert!(!state.find(id).unwrap().can_go_forward());
    }

    #[test]
    fn close_activates_neighbor() {
        let mut state = BrowserState::new();
        let a = state.open_tab("https://a.example/", false);
        let b = state.open_tab("https://b.example/", false);
        assert!(state.close_tab(b));
        assert_eq!(state.active().unwrap().id, a);
    }

    #[test]
    fn close_others_keeps_pinned_and_target() {
        let mut state = BrowserState::new();
        let a = state.open_tab("https://a.example/", false);
        let b = state.open_tab("https://b.example/", false);
        state.toggle_pin(a);
        state.open_tab("https://c.example/", false);
        state.close_others(b);
        assert_eq!(state.len(), 2);
        assert!(state.find(a).is_some());
        assert!(state.find(b).is_some());
    }

    #[test]
    fn duplicate_copies_state() {
        let mut state = BrowserState::new();
        let id = state.open_tab("https://example.com/", false);
        let dup = state.duplicate(id).unwrap();
        assert_ne!(dup, id);
        assert_eq!(state.find(dup).unwrap().url, "https://example.com/");
    }
}
