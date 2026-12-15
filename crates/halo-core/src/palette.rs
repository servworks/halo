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

fn fuzzy_score(item: &PaletteItem, q: &str) -> Option<u32> {
    let label = item.label.to_ascii_lowercase();
    let desc = item.description.to_ascii_lowercase();
    let target = item.target.to_ascii_lowercase();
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
    if desc.contains(q) {
        return Some(50);
    }
    if target.contains(q) {
        return Some(40);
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
                "Eva tactical HUD geometry & animations",
                "palette",
                "action:style:tsugumori",
            ),
            (
                "act:style-material",
                "Style: Material",
                "Eva Material 3 Expressive tonal surfaces",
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
        let q = self.query.trim().to_ascii_lowercase();
        if self.mode == PaletteMode::Services {
            let services = self.items.iter().filter(|i| i.kind == PaletteKind::Service);
            if q.is_empty() {
                return services.collect();
            }
            let mut scored: Vec<(u32, usize, &PaletteItem)> = services
                .enumerate()
                .filter_map(|(idx, item)| fuzzy_score(item, &q).map(|score| (score, idx, item)))
                .collect();
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            return scored.into_iter().map(|(_, _, item)| item).collect();
        }
        if q.is_empty() {
            let mut out = Vec::with_capacity(self.items.len() + self.dynamic_items.len());
            out.extend(self.items.iter().filter(|i| i.kind == PaletteKind::Route));
            out.extend(self.dynamic_items.iter().take(12));
            out.extend(self.items.iter().filter(|i| i.kind == PaletteKind::Service));
            out.extend(self.items.iter().filter(|i| i.kind == PaletteKind::Action));
            return out;
        }
        let mut scored: Vec<(u32, usize, &PaletteItem)> = self
            .items
            .iter()
            .chain(self.dynamic_items.iter())
            .enumerate()
            .filter_map(|(idx, item)| fuzzy_score(item, &q).map(|score| (score, idx, item)))
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored.into_iter().map(|(_, _, item)| item).collect()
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
