//! Windows Virtual Display Driver (VDD) lifecycle and status manager.
//!
//! This crate manages the Windows VDD PnP device separately from
//! `SlimeDisplay-windows-core` (which handles display mode switching, capture,
//! and encoding once a VDD display is active).
//!
//! On Windows, [`VddManager`] delegates directly to SetupAPI, CfgMgr32, and
//! User32 GDI via [`Win32VddBackend`] with zero subprocess overhead.

#[cfg(windows)]
mod win32;

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[cfg(windows)]
pub use win32::Win32VddBackend;

/// Default PnP friendly name / device description for the Windows Virtual Display Driver.
pub const DEFAULT_VDD_FRIENDLY_NAME: &str = "Virtual Display Driver";

/// Default PnP hardware ID substring for the Windows Virtual Display Driver (`Root\MttVDD`).
pub const DEFAULT_VDD_HARDWARE_ID: &str = "MttVDD";

/// Errors returned by [`VddManager`].
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum VddError {
    #[error("virtual display driver device is not installed")]
    NotInstalled,
    #[error("administrator privileges are required to modify the VDD device state")]
    PermissionDenied,
    #[error("a system reboot or device restart is required for the VDD state change to take effect")]
    RebootRequired,
    #[error("timed out waiting for the VDD device to become ready")]
    Timeout,
    #[error("this operation is only supported on Windows")]
    UnsupportedPlatform,
    #[error("Win32 API `{operation}` failed with code {code} (0x{code:08X})")]
    OsError { operation: &'static str, code: u32 },
}

/// PnP status of the VDD display device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VddStatus {
    Enabled,
    Disabled,
    Error(String),
    Unknown(String),
}

/// Snapshot of the installed VDD PnP device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VddDeviceInfo {
    pub friendly_name: String,
    pub instance_id: String,
    pub hardware_ids: Vec<String>,
    pub status: VddStatus,
    pub is_enabled: bool,
    pub problem_code: Option<u32>,
}

/// Display mode exposed by the active VDD adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct VddDisplayMode {
    pub width: u32,
    pub height: u32,
    pub refresh_rate: u32,
}

/// Criteria used to identify the target VDD device and its GDI display adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VddFilter {
    pub hardware_id_pattern: Option<String>,
    pub friendly_name: Option<String>,
}

impl Default for VddFilter {
    fn default() -> Self {
        Self {
            hardware_id_pattern: Some(DEFAULT_VDD_HARDWARE_ID.to_owned()),
            friendly_name: Some(DEFAULT_VDD_FRIENDLY_NAME.to_owned()),
        }
    }
}

impl VddFilter {
    /// Matches a PnP device using hardware IDs first, then friendly name / description.
    pub fn matches_pnp_device(&self, hardware_ids: &[String], friendly_name: &str) -> bool {
        let hw_match = self.hardware_id_pattern.as_deref().is_some_and(|pattern| {
            hardware_ids
                .iter()
                .any(|id| contains_ascii_case_insensitive(id, pattern))
        });
        let name_match = self
            .friendly_name
            .as_deref()
            .is_some_and(|name| friendly_name.eq_ignore_ascii_case(name));

        hw_match || name_match
    }

    /// Matches a GDI `DISPLAY_DEVICEW` adapter using `DeviceString` or `DeviceID`.
    pub fn matches_display_adapter(&self, device_string: &str, device_id: &str) -> bool {
        let hw_match = self
            .hardware_id_pattern
            .as_deref()
            .is_some_and(|pattern| contains_ascii_case_insensitive(device_id, pattern));
        let name_match = self
            .friendly_name
            .as_deref()
            .is_some_and(|name| contains_ascii_case_insensitive(device_string, name));

        hw_match || name_match
    }
}

fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack
        .to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

/// Strategy trait abstracting OS-level VDD operations for testability and decoupling.
pub trait VddBackend {
    fn status(&self, filter: &VddFilter) -> Result<VddDeviceInfo, VddError>;
    fn set_enabled(&self, filter: &VddFilter, enable: bool) -> Result<(), VddError>;
    fn supported_modes(&self, filter: &VddFilter) -> Result<Vec<VddDisplayMode>, VddError>;
    fn install_driver(
        &self,
        _filter: &VddFilter,
        _inf_path: &std::path::Path,
    ) -> Result<(), VddError> {
        Err(VddError::UnsupportedPlatform)
    }
}

/// Fallback backend for non-Windows platforms.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnsupportedVddBackend;

impl VddBackend for UnsupportedVddBackend {
    fn status(&self, _filter: &VddFilter) -> Result<VddDeviceInfo, VddError> {
        Err(VddError::UnsupportedPlatform)
    }

    fn set_enabled(&self, _filter: &VddFilter, _enable: bool) -> Result<(), VddError> {
        Err(VddError::UnsupportedPlatform)
    }

    fn supported_modes(&self, _filter: &VddFilter) -> Result<Vec<VddDisplayMode>, VddError> {
        Err(VddError::UnsupportedPlatform)
    }
}

#[cfg(windows)]
pub type DefaultVddBackend = Win32VddBackend;
#[cfg(not(windows))]
pub type DefaultVddBackend = UnsupportedVddBackend;

/// Manager for activating, deactivating, and inspecting the Windows VDD device.
#[derive(Debug, Clone)]
pub struct VddManager<B: VddBackend = DefaultVddBackend> {
    filter: VddFilter,
    backend: B,
}

impl Default for VddManager<DefaultVddBackend> {
    fn default() -> Self {
        Self::new()
    }
}

impl VddManager<DefaultVddBackend> {
    /// Creates a manager targeting the default Windows Virtual Display Driver (`MttVDD`).
    pub fn new() -> Self {
        Self {
            filter: VddFilter::default(),
            backend: DefaultVddBackend::default(),
        }
    }

    /// Creates a manager targeting a custom PnP friendly name / description.
    pub fn with_friendly_name(friendly_name: impl Into<String>) -> Self {
        Self {
            filter: VddFilter {
                hardware_id_pattern: None,
                friendly_name: Some(friendly_name.into()),
            },
            backend: DefaultVddBackend::default(),
        }
    }

    /// Creates a manager with a custom [`VddFilter`].
    pub fn with_filter(filter: VddFilter) -> Self {
        Self {
            filter,
            backend: DefaultVddBackend::default(),
        }
    }
}

impl<B: VddBackend> VddManager<B> {
    /// Creates a manager with an explicit [`VddFilter`] and [`VddBackend`] implementation.
    pub fn with_backend(filter: VddFilter, backend: B) -> Self {
        Self { filter, backend }
    }

    /// Returns the active [`VddFilter`].
    pub fn filter(&self) -> &VddFilter {
        &self.filter
    }

    /// Returns the configured friendly name, if any.
    pub fn friendly_name(&self) -> Option<&str> {
        self.filter.friendly_name.as_deref()
    }

    /// Checks whether the VDD PnP device is installed on this system.
    pub fn is_installed(&self) -> Result<bool, VddError> {
        match self.status() {
            Ok(_) => Ok(true),
            Err(VddError::NotInstalled) => Ok(false),
            Err(err) => Err(err),
        }
    }

    /// Queries the current PnP status of the VDD device.
    pub fn status(&self) -> Result<VddDeviceInfo, VddError> {
        self.backend.status(&self.filter)
    }

    /// Enables (activates) the VDD PnP device and waits until it is attached.
    ///
    /// Requires administrator privileges on Windows.
    pub fn enable(&self) -> Result<(), VddError> {
        self.backend.set_enabled(&self.filter, true)
    }

    /// Disables (deactivates) the VDD PnP device.
    ///
    /// Requires administrator privileges on Windows.
    pub fn disable(&self) -> Result<(), VddError> {
        self.backend.set_enabled(&self.filter, false)
    }

    /// Disables and re-enables the VDD device so updated `vdd_settings.xml` modes take effect.
    pub fn restart(&self) -> Result<(), VddError> {
        self.disable()?;
        self.enable()
    }

    /// Lists unique `(width, height, refresh_rate)` modes currently exposed by the active VDD.
    pub fn supported_modes(&self) -> Result<Vec<VddDisplayMode>, VddError> {
        self.backend.supported_modes(&self.filter)
    }

    /// Installs the VDD PnP device and driver from `inf_path` if not already installed.
    ///
    /// Requires administrator privileges on Windows.
    pub fn install_driver(&self, inf_path: &std::path::Path) -> Result<(), VddError> {
        self.backend.install_driver(&self.filter, inf_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct MockVddBackend {
        device: RefCell<Option<VddDeviceInfo>>,
        modes: Vec<VddDisplayMode>,
        next_error: RefCell<Option<VddError>>,
    }

    impl MockVddBackend {
        fn enabled() -> Self {
            Self {
                device: RefCell::new(Some(VddDeviceInfo {
                    friendly_name: "Virtual Display Driver".to_owned(),
                    instance_id: r"ROOT\DISPLAY\0000".to_owned(),
                    hardware_ids: vec![r"Root\MttVDD".to_owned()],
                    status: VddStatus::Enabled,
                    is_enabled: true,
                    problem_code: None,
                })),
                modes: vec![
                    VddDisplayMode {
                        width: 1920,
                        height: 1080,
                        refresh_rate: 60,
                    },
                    VddDisplayMode {
                        width: 2560,
                        height: 1440,
                        refresh_rate: 120,
                    },
                ],
                next_error: RefCell::new(None),
            }
        }

        fn missing() -> Self {
            Self {
                device: RefCell::new(None),
                modes: Vec::new(),
                next_error: RefCell::new(None),
            }
        }
    }

    impl VddBackend for MockVddBackend {
        fn status(&self, _filter: &VddFilter) -> Result<VddDeviceInfo, VddError> {
            if let Some(err) = self.next_error.borrow_mut().take() {
                return Err(err);
            }
            self.device
                .borrow()
                .clone()
                .ok_or(VddError::NotInstalled)
        }

        fn set_enabled(&self, _filter: &VddFilter, enable: bool) -> Result<(), VddError> {
            if let Some(err) = self.next_error.borrow_mut().take() {
                return Err(err);
            }
            let mut guard = self.device.borrow_mut();
            let dev = guard.as_mut().ok_or(VddError::NotInstalled)?;
            dev.is_enabled = enable;
            dev.status = if enable {
                VddStatus::Enabled
            } else {
                VddStatus::Disabled
            };
            dev.problem_code = if enable { None } else { Some(22) };
            Ok(())
        }

        fn supported_modes(&self, _filter: &VddFilter) -> Result<Vec<VddDisplayMode>, VddError> {
            let info = self.status(&VddFilter::default())?;
            if info.is_enabled {
                Ok(self.modes.clone())
            } else {
                Ok(Vec::new())
            }
        }
    }

    #[test]
    fn filter_matches_hardware_id_and_friendly_name_case_insensitively() {
        let filter = VddFilter::default();
        assert!(filter.matches_pnp_device(&[r"Root\MttVDD".to_owned()], ""));
        assert!(filter.matches_pnp_device(&[], "virtual display driver"));
        assert!(!filter.matches_pnp_device(&[r"PCI\VEN_10DE".to_owned()], "NVIDIA RTX 3070"));

        assert!(filter.matches_display_adapter("Virtual Display Driver", r"ROOT\MTTVDD\0000"));
        assert!(!filter.matches_display_adapter("NVIDIA GeForce", r"PCI\VEN_10DE"));
    }

    #[test]
    fn is_installed_handles_missing_and_error_distinctly() {
        let missing_mgr = VddManager::with_backend(VddFilter::default(), MockVddBackend::missing());
        assert_eq!(missing_mgr.is_installed(), Ok(false));

        let err_backend = MockVddBackend::enabled();
        *err_backend.next_error.borrow_mut() = Some(VddError::PermissionDenied);
        let err_mgr = VddManager::with_backend(VddFilter::default(), err_backend);
        assert_eq!(err_mgr.is_installed(), Err(VddError::PermissionDenied));
    }

    #[test]
    fn enable_disable_restart_transitions_state() {
        let mgr = VddManager::with_backend(VddFilter::default(), MockVddBackend::enabled());
        assert!(mgr.status().unwrap().is_enabled);
        assert_eq!(mgr.supported_modes().unwrap().len(), 2);

        mgr.disable().unwrap();
        let disabled = mgr.status().unwrap();
        assert!(!disabled.is_enabled);
        assert_eq!(disabled.status, VddStatus::Disabled);
        assert_eq!(disabled.problem_code, Some(22));
        assert!(mgr.supported_modes().unwrap().is_empty());

        mgr.restart().unwrap();
        assert!(mgr.status().unwrap().is_enabled);
        assert_eq!(mgr.supported_modes().unwrap().len(), 2);
    }

    #[cfg(windows)]
    #[test]
    fn native_status_and_modes_query_succeeds_without_powershell() {
        let mgr = VddManager::new();
        match mgr.status() {
            Ok(info) => {
                assert!(!info.instance_id.is_empty());
                let modes = mgr.supported_modes().expect("supported_modes should succeed");
                if info.is_enabled {
                    assert!(!modes.is_empty());
                }
            }
            Err(VddError::NotInstalled) => {}
            Err(other) => panic!("unexpected Win32 error: {other}"),
        }
    }
}
