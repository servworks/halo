//! Compile-time `HaloBffPlugin` registry controlled by Cargo plugin feature flags.

use halo_plugin::bff::HaloBffPlugin;
use halo_protocol::PluginManifest;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Default)]
pub struct PluginRegistry {
    plugins: BTreeMap<String, Arc<dyn HaloBffPlugin>>,
}

impl PluginRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers all compiled service plugins enabled by Cargo features, reading each plugin's env config.
    pub fn from_env_defaults() -> anyhow::Result<Self> {
        let mut reg = Self::new();

        #[cfg(feature = "plugin-info")]
        reg.register(Arc::new(halo_plugin_info::bff::InfoPlugin::from_env()));

        #[cfg(feature = "plugin-silo")]
        reg.register(Arc::new(halo_plugin_silo::bff::SiloPlugin::from_env()));

        #[cfg(feature = "plugin-bank")]
        reg.register(Arc::new(halo_plugin_bank::bff::BankPlugin::from_env()));

        #[cfg(feature = "plugin-cast")]
        reg.register(Arc::new(halo_plugin_cast::bff::CastPlugin::from_env()));

        #[cfg(feature = "plugin-warp")]
        reg.register(Arc::new(halo_plugin_warp::bff::WarpPlugin::from_env()));

        #[cfg(feature = "plugin-gate")]
        reg.register(Arc::new(halo_plugin_gate::bff::GatePlugin::from_env()));

        #[cfg(feature = "plugin-veco")]
        reg.register(Arc::new(halo_plugin_veco::bff::VecoPlugin::from_env()));

        #[cfg(feature = "plugin-desk")]
        reg.register(Arc::new(halo_plugin_desk::bff::DeskPlugin::from_env()));

        Ok(reg)
    }

    pub fn register(&mut self, plugin: Arc<dyn HaloBffPlugin>) {
        self.plugins.insert(plugin.id().to_owned(), plugin);
    }

    pub fn get(&self, id: &str) -> Option<Arc<dyn HaloBffPlugin>> {
        self.plugins.get(id).cloned()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.plugins.contains_key(id)
    }

    pub fn all(&self) -> Vec<Arc<dyn HaloBffPlugin>> {
        self.plugins.values().cloned().collect()
    }

    pub fn manifests(&self) -> Vec<PluginManifest> {
        self.plugins.values().map(|p| p.manifest()).collect()
    }
}
