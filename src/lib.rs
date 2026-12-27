pub mod audio;
pub mod backends;
pub mod device;
pub mod effects;
#[cfg(feature = "gui")]
pub mod gui;
pub mod hotkeys;
pub mod ipc;
pub mod layout;
pub mod protocol;
pub mod registry;
pub mod settings;

pub use backends::{BackendKind, BackendManager, Capabilities, DiscoveredDevice, RgbBackend};
pub use effects::{build_scene, EffectInfo, RgbFrame, Simulator, EFFECTS};
pub use settings::Settings;
