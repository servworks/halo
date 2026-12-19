//! Compile-time `HaloWebPlugin` registry controlled by Cargo plugin feature flags.

use halo_plugin::web::HaloWebPlugin;
use std::collections::BTreeMap;

pub struct WebPluginRegistry {
    plugins: BTreeMap<String, Box<dyn HaloWebPlugin>>,
}

impl WebPluginRegistry {
    pub fn with_compiled_defaults() -> Self {
        let mut reg = Self {
            plugins: BTreeMap::new(),
        };

        #[cfg(feature = "plugin-info")]
        reg.register(Box::new(halo_plugin_info::web::InfoWebPlugin));

        #[cfg(feature = "plugin-silo")]
        reg.register(Box::new(halo_plugin_silo::web::SiloWebPlugin));

        #[cfg(feature = "plugin-bank")]
        reg.register(Box::new(halo_plugin_bank::web::BankWebPlugin));

        #[cfg(feature = "plugin-cast")]
        reg.register(Box::new(halo_plugin_cast::web::CastWebPlugin));

        #[cfg(feature = "plugin-warp")]
        reg.register(Box::new(halo_plugin_warp::web::WarpWebPlugin));

        #[cfg(feature = "plugin-gate")]
        reg.register(Box::new(halo_plugin_gate::web::GateWebPlugin));

        #[cfg(feature = "plugin-veco")]
        reg.register(Box::new(halo_plugin_veco::web::VecoWebPlugin));

        #[cfg(feature = "plugin-desk")]
        reg.register(Box::new(halo_plugin_desk::web::DeskWebPlugin));

        reg
    }

    pub fn register(&mut self, plugin: Box<dyn HaloWebPlugin>) {
        self.plugins.insert(plugin.id().to_owned(), plugin);
    }

    pub fn get(&self, id: &str) -> Option<&dyn HaloWebPlugin> {
        self.plugins.get(id).map(Box::as_ref)
    }
}
