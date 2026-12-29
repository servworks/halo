//! Renderer-agnostic `Ctrl+K` command palette index and keyboard reducer.

use halo_protocol::{PluginManifest, tokens::SERVICES};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaletteKind {
    Service,
    Route,
    Entity,
    Action,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaletteItem {
    pub id: String,
    pub label: String,
    pub description: String,
    pub icon: String,
    pub kind: PaletteKind,
    pub target: String,
    pub is_current: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PaletteMode {
    #[default]
    All,
    Services,
}

#[derive(Debug, Clone, Default)]
pub struct PaletteState {
    pub open: bool,
    pub mode: PaletteMode,
    pub query: String,
    pub selected: usize,
    items: Vec<PaletteItem>,
    dynamic_items: Vec<PaletteItem>,
}

/// Split a palette field into original text and highlighted runs.
pub fn match_parts<'a>(text: &'a str, query: &str, fuzzy_label: bool) -> Vec<(&'a str, bool)> {
    let query = query.trim().to_lowercase();
    if query.is_empty() || text.is_empty() {
        return vec![(text, false)];
    }
    let lower = text.to_lowercase();
    let mut matched = vec![false; lower.len()];
    for word in query.split_whitespace() {
        for (start, _) in lower.match_indices(word) {
            matched[start..start + word.len()].fill(true);
        }
    }
    if !matched.contains(&true) {
        if !fuzzy_label || query.contains(char::is_whitespace) {
            return vec![(text, false)];
        }
        let mut wanted = query.chars().peekable();
        for (i, ch) in lower.char_indices() {
            if wanted.peek() == Some(&ch) {
                matched[i] = true;
                wanted.next();
            }
        }
        if wanted.peek().is_some() {
            return vec![(text, false)];
        }
    }
    // Lowercasing can expand one source character into several bytes.
    let mut runs = Vec::new();
    let (mut start, mut offset, mut hit) = (0, 0, false);
    for (i, ch) in text.char_indices() {
        let end = offset + ch.to_lowercase().map(char::len_utf8).sum::<usize>();
        let next = matched[offset..end].contains(&true);
        if next != hit {
            if i > start {
                runs.push((&text[start..i], hit));
            }
            start = i;
            hit = next;
        }
        offset = end;
    }
    runs.push((&text[start..], hit));
    runs
}

fn fuzzy_score(item: &PaletteItem, q: &str) -> Option<u32> {
    let label = item.label.to_lowercase();
    if label == q {
        return Some(100);
    }
    if label.starts_with(q) {
        return Some(90);
    }
    if label
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| w.starts_with(q))
    {
        return Some(80);
    }
    if label.contains(q) {
        return Some(70);
    }
    let desc = item.description.to_lowercase();
    if desc.contains(q) {
        return Some(50);
    }
    let target = item.target.to_lowercase();
    if target.contains(q) {
        return Some(40);
    }
    if q.contains(char::is_whitespace) {
        let mut score = 65;
        for word in q.split_whitespace() {
            if !label.contains(word) {
                if !desc.contains(word) && !target.contains(word) {
                    return None;
                }
                score = 35;
            }
        }
        return Some(score);
    }
    let mut qi = q.chars().peekable();
    for ch in label.chars() {
        if qi.peek() == Some(&ch) {
            qi.next();
        }
    }
    if qi.peek().is_none() && q.len() >= 2 {
        return Some(25);
    }
    None
}

impl PaletteState {
    /// Builds a palette from known Servworks services plus all dynamically registered plugins.
    pub fn for_plugins(
        active_id: &str,
        plugins: &[PluginManifest],
        extra_routes: Vec<PaletteItem>,
    ) -> Self {
        let mut items = Vec::with_capacity(SERVICES.len() + plugins.len() + extra_routes.len() + 8);
        let mut seen = BTreeSet::new();
        let mut seen_targets = BTreeSet::new();

        for plugin in plugins {
            if plugin.id == active_id {
                for cmd in &plugin.commands {
                    if seen_targets.insert(cmd.target.clone()) {
                        items.push(PaletteItem {
                            id: cmd.id.clone(),
                            label: cmd.label.clone(),
                            description: cmd.description.clone(),
                            icon: cmd.icon.clone(),
                            kind: PaletteKind::Route,
                            target: cmd.target.clone(),
                            is_current: false,
                        });
                    }
                }
            }
        }

        for extra in extra_routes {
            if seen_targets.insert(extra.target.clone()) {
                items.push(extra);
            }
        }

        for svc in SERVICES {
            seen.insert(svc.id.to_owned());
            items.push(PaletteItem {
                id: format!("svc:{}", svc.id),
                label: svc.name.to_owned(),
                description: svc.description.to_owned(),
                icon: svc.icon.to_owned(),
                kind: PaletteKind::Service,
                target: svc.url.to_owned(),
                is_current: svc.id == active_id,
            });
        }

        for plugin in plugins {
            if seen.insert(plugin.id.clone()) {
                items.push(PaletteItem {
                    id: format!("plugin:{}", plugin.id),
                    label: plugin.title.clone(),
                    description: plugin.description.clone(),
                    icon: plugin.icon.clone(),
                    kind: PaletteKind::Service,
                    target: plugin
                        .url
                        .clone()
                        .unwrap_or_else(|| format!("/?app={}", plugin.id)),
                    is_current: plugin.id == active_id,
                });
            }
        }

        let actions = [
            (
                "act:style-pixel",
                "Style: Pixel",
                "Flat controls, pixel type and mosaic motion",
                "palette",
                "action:style:pixel",
            ),
            (
                "act:style-tsugumori",
                "Style: Tsugumori",
                "Instrument panels and precise markings",
                "palette",
                "action:style:tsugumori",
            ),
            (
                "act:style-material",
                "Style: Material",
                "Material You colors and fluid shapes",
                "palette",
                "action:style:material",
            ),
            (
                "act:theme-dark",
                "Theme: Dark",
                "Switch appearance to dark mode",
                "settings",
                "action:theme:dark",
            ),
            (
                "act:theme-light",
                "Theme: Light",
                "Switch appearance to light mode",
                "settings",
                "action:theme:light",
            ),
            (
                "act:theme-system",
                "Theme: System",
                "Follow operating system theme",
                "settings",
                "action:theme:system",
            ),
            (
                "act:density-loose",
                "Density: Loose",
                "Spacious baseline layout density",
                "list",
                "action:density:loose",
            ),
            (
                "act:density-normal",
                "Density: Normal",
                "Balanced layout density (10% denser)",
                "list",
                "action:density:normal",
            ),
            (
                "act:density-dense",
                "Density: Dense",
                "Compact layout density (20% denser)",
                "list",
                "action:density:dense",
            ),
            (
                "act:nav-top",
                "Navigation: Top bar",
                "Place navigation across the top bar",
                "sidebar",
                "action:nav:top",
            ),
            (
                "act:nav-side",
                "Navigation: Left sidebar",
                "Place navigation in the collapsible left rail",
                "sidebar",
                "action:nav:side",
            ),
            (
                "act:zoom-in",
                "Zoom In",
                "Increase interface scale (+10%)",
                "plus",
                "action:zoom:in",
            ),
            (
                "act:zoom-out",
                "Zoom Out",
                "Decrease interface scale (-10%)",
                "filter",
                "action:zoom:out",
            ),
            (
                "act:zoom-reset",
                "Zoom Reset",
                "Reset interface scale to 100%",
                "refresh",
                "action:zoom:reset",
            ),
            (
                "act:accent",
                "Randomize Accent Color",
                "Choose a new accent now and on every reload across services",
                "tag",
                "action:accent:random",
            ),
            (
                "act:shortcuts",
                "Keyboard Shortcuts",
                "Show global and page keyboard bindings (?)",
                "terminal",
                "action:shortcuts",
            ),
        ];
        for (id, label, desc, icon, target) in actions {
            items.push(PaletteItem {
                id: id.to_owned(),
                label: label.to_owned(),
                description: desc.to_owned(),
                icon: icon.to_owned(),
                kind: PaletteKind::Action,
                target: target.to_owned(),
                is_current: false,
            });
        }

        Self {
            open: false,
            mode: PaletteMode::All,
            query: String::new(),
            selected: 0,
            items,
            dynamic_items: Vec::new(),
        }
    }

    /// Replaces dynamic plugin-contributed search items while keeping base routes and services intact.
    pub fn set_dynamic_items(&mut self, items: Vec<PaletteItem>) {
        self.dynamic_items = items;
        let len = self.filtered().len();
        if self.selected >= len {
            self.selected = 0;
        }
    }

    pub fn open_palette(&mut self) {
        self.open = true;
        self.mode = PaletteMode::All;
        self.query.clear();
        self.selected = 0;
    }

    pub fn open_services(&mut self) {
        self.open = true;
        self.mode = PaletteMode::Services;
        self.query.clear();
        self.selected = 0;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.selected = 0;
    }

    pub fn toggle(&mut self) {
        if self.open && self.mode == PaletteMode::All {
            self.close();
        } else {
            self.open_palette();
        }
    }

    pub fn set_query(&mut self, query: String) {
        self.query = query;
        self.selected = 0;
    }

    pub fn filtered(&self) -> Vec<&PaletteItem> {
        let q = self.query.trim().to_lowercase();
        let services_only = self.mode == PaletteMode::Services;
        let items = self
            .items
            .iter()
            .filter(|item| !services_only || item.kind == PaletteKind::Service);
        let dynamic = if services_only {
            &[][..]
        } else {
            self.dynamic_items.as_slice()
        };
        if q.is_empty() {
            let mut out: Vec<_> = items.chain(dynamic.iter().take(12)).collect();
            out.sort_by_key(|item| match item.kind {
                PaletteKind::Route => 0,
                PaletteKind::Entity => 1,
                PaletteKind::Action if item.target.starts_with("tab:") => 2,
                PaletteKind::Action => 3,
                PaletteKind::Service => 4,
            });
            return out;
        }
        let mut scored: Vec<_> = items
            .chain(dynamic)
            .filter_map(|item| fuzzy_score(item, &q).map(|score| (score, item)))
            .collect();
        scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        scored.into_iter().map(|(_, item)| item).collect()
    }

    pub fn move_down(&mut self) {
        let count = self.filtered().len();
        if count > 0 {
            self.selected = (self.selected + 1) % count;
        }
    }

    pub fn move_up(&mut self) {
        let count = self.filtered().len();
        if count > 0 {
            self.selected = (self.selected + count - 1) % count;
        }
    }

    pub fn active_item(&self) -> Option<&PaletteItem> {
        let list = self.filtered();
        list.get(self.selected).copied()
    }
}
