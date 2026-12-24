//! Windows Virtual Display Driver (VDD) lifecycle and status manager.
//!
//! This crate manages the Windows VDD PnP device separately from
//! `SlimeDisplay-windows-core` (which handles display mode switching, capture,
//! and encoding once a VDD display is active).

use std::collections::BTreeSet;
use std::process::Command;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default PnP friendly name for the Windows Virtual Display Driver.
pub const DEFAULT_VDD_FRIENDLY_NAME: &str = "Virtual Display Driver";

/// Errors returned by [`VddManager`].
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum VddError {
    #[error("virtual display driver device is not installed")]
    NotInstalled,
    #[error("administrator privileges are required to modify the VDD device state")]
    PermissionDenied,
    #[error("this operation is only supported on Windows")]
    UnsupportedPlatform,
    #[error("VDD management command failed: {0}")]
    CommandFailed(String),
    #[error("failed to parse VDD query output: {0}")]
    ParseError(String),
}

/// PnP status of the VDD display device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VddStatus {
    Enabled,
    Disabled,
    Error(String),
    Unknown(String),
}

impl VddStatus {
    fn from_pnp_status(status: &str) -> Self {
        match status.trim().to_ascii_lowercase().as_str() {
            "ok" => Self::Enabled,
            "error" | "degraded" => Self::Error(status.trim().to_owned()),
            "unknown" => Self::Unknown(status.trim().to_owned()),
            other if other.is_empty() => Self::Unknown(String::new()),
            other => Self::Unknown(other.to_owned()),
        }
    }
}

/// Snapshot of the installed VDD PnP device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VddDeviceInfo {
    pub friendly_name: String,
    pub instance_id: String,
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

#[derive(Debug, Deserialize)]
struct RawPnpDevice {
    #[serde(rename = "FriendlyName")]
    friendly_name: Option<String>,
    #[serde(rename = "InstanceId")]
    instance_id: Option<String>,
    #[serde(rename = "Status")]
    status: Option<String>,
    #[serde(rename = "Problem")]
    problem: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawDisplayMode {
    #[serde(rename = "Width")]
    width: u32,
    #[serde(rename = "Height")]
    height: u32,
    #[serde(rename = "RefreshRate")]
    refresh_rate: u32,
}

/// Manager for activating, deactivating, and inspecting the Windows VDD device.
#[derive(Debug, Clone)]
pub struct VddManager {
    friendly_name: String,
}

impl Default for VddManager {
    fn default() -> Self {
        Self::new()
    }
}

impl VddManager {
    /// Creates a manager targeting [`DEFAULT_VDD_FRIENDLY_NAME`].
    pub fn new() -> Self {
        Self {
            friendly_name: DEFAULT_VDD_FRIENDLY_NAME.to_owned(),
        }
    }

    /// Creates a manager targeting a custom PnP friendly name.
    pub fn with_friendly_name(friendly_name: impl Into<String>) -> Self {
        Self {
            friendly_name: friendly_name.into(),
        }
    }

    /// Returns the configured PnP friendly name.
    pub fn friendly_name(&self) -> &str {
        &self.friendly_name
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
        ensure_windows()?;
        let escaped = escape_ps_single_quoted(&self.friendly_name);
        let script = format!(
            "$dev = Get-PnpDevice -Class Display -ErrorAction SilentlyContinue | \
             Where-Object {{ $_.FriendlyName -eq '{escaped}' }} | \
             Select-Object -First 1 FriendlyName, InstanceId, Status, Problem; \
             if ($null -eq $dev) {{ '' }} else {{ $dev | ConvertTo-Json -Compress }}"
        );
        let output = run_powershell(&script)?;
        let trimmed = output.trim();
        if trimmed.is_empty() {
            return Err(VddError::NotInstalled);
        }
        parse_pnp_device_json(trimmed)
    }

    /// Enables (activates) the VDD PnP device. Requires administrator privileges.
    pub fn enable(&self) -> Result<(), VddError> {
        self.set_enabled(true)
    }

    /// Disables (deactivates) the VDD PnP device. Requires administrator privileges.
    pub fn disable(&self) -> Result<(), VddError> {
        self.set_enabled(false)
    }

    /// Disables and re-enables the VDD device so updated `vdd_settings.xml` modes take effect.
    pub fn restart(&self) -> Result<(), VddError> {
        self.disable()?;
        self.enable()
    }

    /// Lists unique `(width, height, refresh_rate)` modes currently exposed by the active VDD.
    pub fn supported_modes(&self) -> Result<Vec<VddDisplayMode>, VddError> {
        ensure_windows()?;
        let info = self.status()?;
        if !info.is_enabled {
            return Ok(Vec::new());
        }

        let script = r#"
Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;

public static class VddModeQuery {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct DISPLAY_DEVICE {
        public int cb;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)]
        public string DeviceName;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)]
        public string DeviceString;
        public int StateFlags;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)]
        public string DeviceID;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)]
        public string DeviceKey;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    public struct DEVMODE {
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)]
        public string dmDeviceName;
        public short dmSpecVersion;
        public short dmDriverVersion;
        public short dmSize;
        public short dmDriverExtra;
        public int dmFields;
        public int dmPositionX;
        public int dmPositionY;
        public int dmDisplayOrientation;
        public int dmDisplayFixedOutput;
        public short dmColor;
        public short dmDuplex;
        public short dmYResolution;
        public short dmTTOption;
        public short dmCollate;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)]
        public string dmFormName;
        public short dmLogPixels;
        public int dmBitsPerPel;
        public int dmPelsWidth;
        public int dmPelsHeight;
        public int dmDisplayFlags;
        public int dmDisplayFrequency;
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern bool EnumDisplayDevices(string lpDevice, uint iDevNum, ref DISPLAY_DEVICE lpDisplayDevice, uint dwFlags);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    private static extern bool EnumDisplaySettingsEx(string lpszDeviceName, int iModeNum, ref DEVMODE lpDevMode, uint dwFlags);

    public static List<object> GetModes() {
        var modes = new List<object>();
        for (uint i = 0; ; i++) {
            var adapter = new DISPLAY_DEVICE();
            adapter.cb = Marshal.SizeOf(typeof(DISPLAY_DEVICE));
            if (!EnumDisplayDevices(null, i, ref adapter, 0)) break;

            bool isVdd =
                (adapter.DeviceString != null && adapter.DeviceString.IndexOf("Virtual Display Driver", StringComparison.OrdinalIgnoreCase) >= 0) ||
                (adapter.DeviceID != null && adapter.DeviceID.IndexOf("MTTVDD", StringComparison.OrdinalIgnoreCase) >= 0);
            if (!isVdd || (adapter.StateFlags & 0x1) == 0) continue;

            for (int m = 0; ; m++) {
                var dm = new DEVMODE();
                dm.dmSize = (short)Marshal.SizeOf(typeof(DEVMODE));
                if (!EnumDisplaySettingsEx(adapter.DeviceName, m, ref dm, 0)) break;
                modes.Add(new { Width = dm.dmPelsWidth, Height = dm.dmPelsHeight, RefreshRate = dm.dmDisplayFrequency });
            }
            break;
        }
        return modes;
    }
}
"@
[VddModeQuery]::GetModes() | ConvertTo-Json -Compress
"#;

        let output = run_powershell(script)?;
        parse_display_modes_json(output.trim())
    }

    fn set_enabled(&self, enable: bool) -> Result<(), VddError> {
        ensure_windows()?;
        // Verify the device exists before attempting Enable/Disable.
        let _ = self.status()?;
        let escaped = escape_ps_single_quoted(&self.friendly_name);
        let cmdlet = if enable {
            "Enable-PnpDevice"
        } else {
            "Disable-PnpDevice"
        };
        let script = format!(
            "$dev = Get-PnpDevice -Class Display -ErrorAction SilentlyContinue | \
             Where-Object {{ $_.FriendlyName -eq '{escaped}' }} | \
             Select-Object -First 1; \
             if ($null -eq $dev) {{ throw 'VDD_NOT_FOUND' }}; \
             $dev | {cmdlet} -Confirm:$false -ErrorAction Stop"
        );
        run_powershell(&script).map(|_| ())
    }
}

fn ensure_windows() -> Result<(), VddError> {
    if cfg!(windows) {
        Ok(())
    } else {
        Err(VddError::UnsupportedPlatform)
    }
}

fn escape_ps_single_quoted(value: &str) -> String {
    value.replace('\'', "''")
}

fn run_powershell(script: &str) -> Result<String, VddError> {
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .output()
        .map_err(|err| VddError::CommandFailed(err.to_string()))?;

    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }

    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    let lower = stderr.to_ascii_lowercase();
    if stderr.contains("VDD_NOT_FOUND") {
        return Err(VddError::NotInstalled);
    }
    if lower.contains("access is denied")
        || lower.contains("permission")
        || lower.contains("0x80070005")
    {
        return Err(VddError::PermissionDenied);
    }
    Err(VddError::CommandFailed(if stderr.is_empty() {
        format!("exit status {}", output.status)
    } else {
        stderr
    }))
}

fn parse_pnp_device_json(json: &str) -> Result<VddDeviceInfo, VddError> {
    let raw: RawPnpDevice =
        serde_json::from_str(json).map_err(|err| VddError::ParseError(err.to_string()))?;

    let status_text = raw.status.as_deref().unwrap_or("Unknown");
    let problem_code = raw
        .problem
        .as_deref()
        .and_then(|p| p.trim().strip_prefix("CM_PROB_").or(Some(p.trim())))
        .and_then(|_| None::<u32>);
    // `Problem` is typically "CM_PROB_NONE" when enabled or "CM_PROB_DISABLED" when disabled.
    let is_disabled_problem = raw
        .problem
        .as_deref()
        .map(|p| p.eq_ignore_ascii_case("CM_PROB_DISABLED"))
        .unwrap_or(false);

    let status = if is_disabled_problem {
        VddStatus::Disabled
    } else {
        VddStatus::from_pnp_status(status_text)
    };
    let is_enabled = matches!(status, VddStatus::Enabled);

    Ok(VddDeviceInfo {
        friendly_name: raw.friendly_name.unwrap_or_default(),
        instance_id: raw.instance_id.unwrap_or_default(),
        status,
        is_enabled,
        problem_code,
    })
}

fn parse_display_modes_json(json: &str) -> Result<Vec<VddDisplayMode>, VddError> {
    if json.is_empty() || json == "null" {
        return Ok(Vec::new());
    }

    let raw_modes: Vec<RawDisplayMode> = if json.starts_with('[') {
        serde_json::from_str(json).map_err(|err| VddError::ParseError(err.to_string()))?
    } else {
        let single: RawDisplayMode =
            serde_json::from_str(json).map_err(|err| VddError::ParseError(err.to_string()))?;
        vec![single]
    };

    let unique: BTreeSet<VddDisplayMode> = raw_modes
        .into_iter()
        .filter(|m| m.width > 0 && m.height > 0 && m.refresh_rate > 0)
        .map(|m| VddDisplayMode {
            width: m.width,
            height: m.height,
            refresh_rate: m.refresh_rate,
        })
        .collect();

    Ok(unique.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_enabled_pnp_device() {
        let json = r#"{"FriendlyName":"Virtual Display Driver","InstanceId":"ROOT\\DISPLAY\\0000","Status":"OK","Problem":"CM_PROB_NONE"}"#;
        let info = parse_pnp_device_json(json).expect("should parse enabled device");
        assert_eq!(info.friendly_name, "Virtual Display Driver");
        assert_eq!(info.instance_id, "ROOT\\DISPLAY\\0000");
        assert_eq!(info.status, VddStatus::Enabled);
        assert!(info.is_enabled);
    }

    #[test]
    fn parses_disabled_pnp_device() {
        let json = r#"{"FriendlyName":"Virtual Display Driver","InstanceId":"ROOT\\DISPLAY\\0000","Status":"Error","Problem":"CM_PROB_DISABLED"}"#;
        let info = parse_pnp_device_json(json).expect("should parse disabled device");
        assert_eq!(info.status, VddStatus::Disabled);
        assert!(!info.is_enabled);
    }

    #[test]
    fn parses_and_deduplicates_display_modes() {
        let json = r#"[
            {"Width":1920,"Height":1080,"RefreshRate":60},
            {"Width":1920,"Height":1080,"RefreshRate":60},
            {"Width":2560,"Height":1440,"RefreshRate":120}
        ]"#;
        let modes = parse_display_modes_json(json).expect("should parse modes");
        assert_eq!(
            modes,
            vec![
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
            ]
        );
    }

    #[test]
    fn parses_single_display_mode_object() {
        let json = r#"{"Width":800,"Height":600,"RefreshRate":30}"#;
        let modes = parse_display_modes_json(json).expect("should parse single mode");
        assert_eq!(
            modes,
            vec![VddDisplayMode {
                width: 800,
                height: 600,
                refresh_rate: 30,
            }]
        );
    }

    #[test]
    fn escapes_single_quotes_for_powershell() {
        assert_eq!(escape_ps_single_quoted("O'Reilly"), "O''Reilly");
    }
}
