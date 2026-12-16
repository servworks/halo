//! Plugin manifest, discovery, and external plugin UI schema contracts.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginKind {
    #[default]
    Compiled,
    External,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExternalViewKind {
    #[default]
    Dashboard,
    Table,
    KeyValue,
    Markdown,
    Json,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginNavItem {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub view: ExternalViewKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginCommand {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_icon")]
    pub icon: String,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginActionField {
    pub name: String,
    pub label: String,
    #[serde(default)]
    pub placeholder: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub secret: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginActionSpec {
    pub id: String,
    pub label: String,
    #[serde(default = "default_post")]
    pub method: String,
    pub endpoint: String,
    #[serde(default)]
    pub confirm: bool,
    #[serde(default)]
    pub admin_only: bool,
    #[serde(default)]
    pub fields: Vec<PluginActionField>,
}

/// Canonical descriptor for both compiled Rust plugins and runtime external HTTP/UDS plugins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginManifest {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_icon")]
    pub icon: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_hue: Option<u16>,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub kind: PluginKind,
    #[serde(default)]
    pub admin_role: String,
    #[serde(default)]
    pub admin_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health_path: Option<String>,
    #[serde(default)]
    pub api_prefix: String,
    #[serde(default)]
    pub nav: Vec<PluginNavItem>,
    #[serde(default)]
    pub commands: Vec<PluginCommand>,
    #[serde(default)]
    pub actions: Vec<PluginActionSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub healthy: Option<bool>,
}

impl PluginManifest {
    pub fn compiled(
        id: impl Into<String>,
        title: impl Into<String>,
        description: impl Into<String>,
        icon: impl Into<String>,
    ) -> Self {
        let id = id.into();
        let admin_role = crate::admin_role_for(&id);
        let api_prefix = format!("/bff/v1/{id}");
        Self {
            id,
            title: title.into(),
            description: description.into(),
            icon: icon.into(),
            accent_hue: None,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            kind: PluginKind::Compiled,
            admin_role,
            admin_only: false,
            url: None,
            health_path: None,
            api_prefix,
            nav: Vec::new(),
            commands: Vec::new(),
            actions: Vec::new(),
            healthy: Some(true),
        }
    }

    pub fn with_nav(mut self, nav: Vec<PluginNavItem>) -> Self {
        self.nav = nav;
        self
    }

    /// Adds dashboard tabs and their corresponding palette entries.
    pub fn with_sections(mut self, sections: &[(&str, &str, &str, &str)]) -> Self {
        let extra = std::mem::take(&mut self.commands);
        for &(id, label, icon, description) in sections {
            self.nav.push(PluginNavItem {
                id: id.into(),
                label: label.into(),
                path: format!("/{id}"),
                endpoint: None,
                view: ExternalViewKind::Dashboard,
            });
            self.commands.push(PluginCommand {
                id: format!("tab:{id}"),
                label: label.into(),
                description: description.into(),
                icon: icon.into(),
                target: format!("tab:{id}"),
            });
        }
        self.commands.extend(extra);
        self
    }

    pub fn with_commands(mut self, commands: Vec<PluginCommand>) -> Self {
        self.commands = commands;
        self
    }

    pub fn with_url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    pub fn with_accent_hue(mut self, hue: u16) -> Self {
        self.accent_hue = Some(hue);
        self
    }
}

/// JSON payload returned by an external binary at `GET /.well-known/halo-plugin.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalPluginDiscovery {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_icon")]
    pub icon: String,
    #[serde(default)]
    pub accent_hue: Option<u16>,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub admin_role: Option<String>,
    #[serde(default)]
    pub admin_only: bool,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub health_path: Option<String>,
    #[serde(default)]
    pub api_prefix: Option<String>,
    #[serde(default)]
    pub nav: Vec<PluginNavItem>,
    #[serde(default)]
    pub commands: Vec<PluginCommand>,
    #[serde(default)]
    pub actions: Vec<PluginActionSpec>,
}

impl ExternalPluginDiscovery {
    pub fn into_manifest(self) -> PluginManifest {
        let id = crate::normalize_plugin_id(&self.id);
        let title = self.title.unwrap_or_else(|| id.clone());
        let admin_role = self
            .admin_role
            .unwrap_or_else(|| crate::admin_role_for(&id));
        let api_prefix = format!("/bff/v1/ext/{id}");
        PluginManifest {
            id,
            title,
            description: self.description,
            icon: self.icon,
            accent_hue: self.accent_hue,
            version: self.version,
            kind: PluginKind::External,
            admin_role,
            admin_only: self.admin_only,
            url: self.url,
            health_path: self.health_path,
            api_prefix,
            nav: self.nav,
            commands: self.commands,
            actions: self.actions,
            healthy: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginsListResponse {
    pub active: String,
    pub plugins: Vec<PluginManifest>,
}

fn default_icon() -> String {
    "box".to_owned()
}

fn default_version() -> String {
    "0.1.0".to_owned()
}

fn default_post() -> String {
    "POST".to_owned()
}
