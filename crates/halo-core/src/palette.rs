//! Renderer-agnostic `Ctrl+K` command palette index and keyboard reducer.

use halo_protocol::{AppKind, tokens::SERVICES};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaletteKind {
    Service,
    Route,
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

#[derive(Debug, Clone, Default)]
pub struct PaletteState {
    pub open: bool,
    pub query: String,
    pub selected: usize,
    items: Vec<PaletteItem>,
}

impl PaletteState {
    pub fn for_app(app: AppKind, extra_routes: Vec<PaletteItem>) -> Self {
        let mut items = Vec::with_capacity(SERVICES.len() + extra_routes.len());
        for svc in SERVICES {
            items.push(PaletteItem {
                id: format!("svc:{}", svc.id),
                label: svc.name.to_owned(),
                description: svc.description.to_owned(),
                icon: svc.icon.to_owned(),
                kind: PaletteKind::Service,
                target: svc.url.to_owned(),
                is_current: svc.id == app.as_str(),
            });
        }
        items.extend(extra_routes);
        Self {
            open: false,
            query: String::new(),
            selected: 0,
            items,
        }
    }

    pub fn open_palette(&mut self) {
        self.open = true;
        self.query.clear();
        self.selected = 0;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.selected = 0;
    }

    pub fn toggle(&mut self) {
        if self.open {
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
        if q.is_empty() {
            return self.items.iter().collect();
        }
        self.items
            .iter()
            .filter(|item| {
                item.label.to_ascii_lowercase().contains(&q)
                    || item.description.to_ascii_lowercase().contains(&q)
                    || item.target.to_ascii_lowercase().contains(&q)
            })
            .collect()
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
