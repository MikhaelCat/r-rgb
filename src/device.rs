//! Compatibility facade wrapping the universal `crate::backends` architecture.

use std::io;
use std::path::PathBuf;

use crate::backends::{self, BackendKind, BackendManager, DiscoveredDevice};
use crate::effects::{RgbFrame, Scene};
use crate::settings::Settings;

pub use crate::backends::steelseries_klc::{REPORT_GAP, SUPPORTED_PIDS};

/// Known Vendor IDs handled by native HID backends.
pub const KNOWN_VENDOR_IDS: &[u16] = &[0x1038, 0x1770, 0x1532, 0x046D, 0x1B1C, 0x03EB, 0x31E3];

#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub device_id: String,
    pub path: PathBuf,
    pub vendor_id: u16,
    pub product_id: u16,
    pub name: String,
    pub backend: BackendKind,
    pub writable: bool,
    pub capabilities_summary: String,
}

impl From<DiscoveredDevice> for DeviceInfo {
    fn from(d: DiscoveredDevice) -> Self {
        let capabilities_summary = d.capabilities.summary();
        Self {
            device_id: d.device_id,
            path: d.path,
            vendor_id: d.vendor_id,
            product_id: d.product_id,
            name: d.name,
            backend: d.backend,
            writable: d.writable,
            capabilities_summary,
        }
    }
}

pub fn list_all_hid_candidates() -> Vec<(String, u16, u16, String, PathBuf)> {
    backends::scan_hidraw()
        .into_iter()
        .map(|e| (e.name, e.vendor_id, e.product_id, e.hid_id, e.dev_path))
        .collect()
}

pub fn find_all_devices() -> Vec<DeviceInfo> {
    backends::discover_all(&Settings::default())
        .into_iter()
        .map(DeviceInfo::from)
        .collect()
}

pub fn find_all_devices_with_settings(settings: &Settings) -> Vec<DeviceInfo> {
    backends::discover_all(settings)
        .into_iter()
        .map(DeviceInfo::from)
        .collect()
}

pub struct MultiDeviceManager {
    inner: BackendManager,
}

impl MultiDeviceManager {
    pub fn load_all() -> io::Result<Self> {
        Self::load_all_with_settings(&Settings::default())
    }

    pub fn load_all_with_settings(settings: &Settings) -> io::Result<Self> {
        Ok(Self {
            inner: BackendManager::load_all(settings)?,
        })
    }

    pub fn apply_scene(&mut self, scene: &Scene) -> io::Result<()> {
        self.apply_scene_with_settings(scene, &Settings::default())
    }

    pub fn apply_scene_with_settings(
        &mut self,
        scene: &Scene,
        settings: &Settings,
    ) -> io::Result<()> {
        self.inner.apply_scene(scene, settings)
    }

    pub fn apply_settings_scoped(
        &mut self,
        prev: Option<&Settings>,
        next: &Settings,
        force: bool,
    ) -> io::Result<()> {
        self.inner.apply_settings_scoped(prev, next, force)
    }

    pub fn apply_scenes_zoned(&mut self, kb_scene: &Scene, bar_scene: &Scene) -> io::Result<()> {
        let kb_settings = Settings::default();
        let bar_settings = Settings::default();
        self.inner
            .apply_scenes_zoned(kb_scene, &kb_settings, bar_scene, &bar_settings)
    }

    pub fn apply_scenes_zoned_with_settings(
        &mut self,
        kb_scene: &Scene,
        kb_settings: &Settings,
        bar_scene: &Scene,
        bar_settings: &Settings,
    ) -> io::Result<()> {
        self.inner
            .apply_scenes_zoned(kb_scene, kb_settings, bar_scene, bar_settings)
    }

    pub fn apply_frame(&mut self, frame: &RgbFrame) -> io::Result<()> {
        self.inner.apply_frame(frame)
    }

    pub fn needs_streaming(&self, settings: &Settings) -> bool {
        self.inner.needs_streaming(settings)
    }

    pub fn devices(&self) -> Vec<&DiscoveredDevice> {
        self.inner.devices()
    }
}
