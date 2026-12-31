//! Native Win32 SetupAPI / CfgMgr32 / GDI backend for VDD management.

use std::collections::BTreeSet;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_Status, SetupDiCallClassInstaller, SetupDiCreateDeviceInfoList,
    SetupDiCreateDeviceInfoW, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo,
    SetupDiGetClassDevsW, SetupDiGetDeviceInstallParamsW, SetupDiGetDeviceInstanceIdW,
    SetupDiGetDeviceRegistryPropertyW, SetupDiGetINFClassW, SetupDiSetClassInstallParamsW,
    SetupDiSetDeviceRegistryPropertyW, UpdateDriverForPlugAndPlayDevicesW, CM_PROB_DISABLED,
    CR_SUCCESS, DICD_GENERATE_ID, DICS_DISABLE, DICS_ENABLE, DICS_FLAG_GLOBAL,
    DIF_PROPERTYCHANGE, DIF_REGISTERDEVICE, DIF_REMOVE, DIGCF_PRESENT, DI_NEEDREBOOT,
    DI_NEEDRESTART, DN_HAS_PROBLEM, DN_STARTED, GUID_DEVCLASS_DISPLAY, HDEVINFO,
    INSTALLFLAG_FORCE, MAX_CLASS_NAME_LEN, SPDRP_DEVICEDESC, SPDRP_FRIENDLYNAME,
    SPDRP_HARDWAREID, SP_CLASSINSTALL_HEADER, SP_DEVINFO_DATA, SP_DEVINSTALL_PARAMS_W,
    SP_PROPCHANGE_PARAMS,
};
use windows_sys::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig, SetDisplayConfig,
    DISPLAYCONFIG_ADAPTER_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME,
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ALL_PATHS, SDC_ALLOW_CHANGES, SDC_APPLY,
    SDC_SAVE_TO_DATABASE, SDC_TOPOLOGY_EXTEND, SDC_USE_SUPPLIED_DISPLAY_CONFIG,
};
use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_ITEMS,
    ERROR_SUCCESS, INVALID_HANDLE_VALUE, LUID, WIN32_ERROR,
};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayDevicesW, EnumDisplaySettingsExW, DEVMODEW, DISPLAY_DEVICEW,
    DISPLAY_DEVICE_ATTACHED_TO_DESKTOP,
};

use crate::{VddBackend, VddDeviceInfo, VddDisplayMode, VddError, VddFilter, VddStatus};

const ENABLE_READY_TIMEOUT: Duration = Duration::from_secs(3);
const ENABLE_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Native Win32 implementation of [`VddBackend`] using SetupAPI, CfgMgr32, and User32 GDI.
#[derive(Debug, Default, Clone, Copy)]
pub struct Win32VddBackend;

impl VddBackend for Win32VddBackend {
    fn status(&self, filter: &VddFilter) -> Result<VddDeviceInfo, VddError> {
        let dev_set = DeviceInfoSet::display_present()?;
        let found = find_matching_device(&dev_set, filter)?;
        Ok(found.info)
    }

    fn set_enabled(&self, filter: &VddFilter, enable: bool) -> Result<(), VddError> {
        let dev_set = DeviceInfoSet::display_present()?;
        let found = find_matching_device(&dev_set, filter)?;

        let mut params = SP_PROPCHANGE_PARAMS {
            ClassInstallHeader: SP_CLASSINSTALL_HEADER {
                cbSize: size_of::<SP_CLASSINSTALL_HEADER>() as u32,
                InstallFunction: DIF_PROPERTYCHANGE,
            },
            StateChange: if enable { DICS_ENABLE } else { DICS_DISABLE },
            Scope: DICS_FLAG_GLOBAL,
            HwProfile: 0,
        };

        // SAFETY: `dev_set.handle()` and `found.dev_info` are valid, and `params`
        // starts with `SP_CLASSINSTALL_HEADER` whose `cbSize` is set accurately.
        let set_ok = unsafe {
            SetupDiSetClassInstallParamsW(
                dev_set.handle(),
                &found.dev_info,
                &mut params.ClassInstallHeader,
                size_of::<SP_PROPCHANGE_PARAMS>() as u32,
            )
        };
        if set_ok == 0 {
            return Err(map_win32_error("SetupDiSetClassInstallParamsW", last_error()));
        }

        // SAFETY: Class install params were just configured for `DIF_PROPERTYCHANGE`.
        let call_ok = unsafe {
            SetupDiCallClassInstaller(DIF_PROPERTYCHANGE, dev_set.handle(), &found.dev_info)
        };
        if call_ok == 0 {
            return Err(map_win32_error("SetupDiCallClassInstaller", last_error()));
        }

        let mut install_params: SP_DEVINSTALL_PARAMS_W = unsafe { std::mem::zeroed() };
        install_params.cbSize = size_of::<SP_DEVINSTALL_PARAMS_W>() as u32;
        if unsafe {
            SetupDiGetDeviceInstallParamsW(
                dev_set.handle(),
                &found.dev_info,
                &mut install_params,
            )
        } != 0
            && (install_params.Flags & (DI_NEEDREBOOT | DI_NEEDRESTART)) != 0
        {
            return Err(VddError::RebootRequired);
        }

        if enable {
            wait_until_ready(filter, ENABLE_READY_TIMEOUT)?;
        }

        Ok(())
    }

    fn supported_modes(&self, filter: &VddFilter) -> Result<Vec<VddDisplayMode>, VddError> {
        let info = self.status(filter)?;
        if !info.is_enabled {
            return Ok(Vec::new());
        }

        let mut modes = BTreeSet::new();
        for adapter_index in 0.. {
            let mut adapter: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
            adapter.cb = size_of::<DISPLAY_DEVICEW>() as u32;
            // SAFETY: `adapter.cb` is initialized to the struct size.
            if unsafe { EnumDisplayDevicesW(null(), adapter_index, &mut adapter, 0) } == 0 {
                break;
            }

            if (adapter.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP) == 0 {
                continue;
            }

            let device_string = utf16_slice_to_string(&adapter.DeviceString);
            let device_id = utf16_slice_to_string(&adapter.DeviceID);
            if !filter.matches_display_adapter(&device_string, &device_id) {
                continue;
            }

            for mode_index in 0.. {
                let mut dm: DEVMODEW = unsafe { std::mem::zeroed() };
                dm.dmSize = size_of::<DEVMODEW>() as u16;
                // SAFETY: `adapter.DeviceName` is null-terminated and `dm.dmSize` is set.
                let ok = unsafe {
                    EnumDisplaySettingsExW(adapter.DeviceName.as_ptr(), mode_index, &mut dm, 0)
                };
                if ok == 0 {
                    break;
                }
                if dm.dmPelsWidth > 0 && dm.dmPelsHeight > 0 && dm.dmDisplayFrequency > 0 {
                    modes.insert(VddDisplayMode {
                        width: dm.dmPelsWidth,
                        height: dm.dmPelsHeight,
                        refresh_rate: dm.dmDisplayFrequency,
                    });
                }
            }
            break;
        }

        Ok(modes.into_iter().collect())
    }

    fn install_driver(&self, filter: &VddFilter, inf_path: &Path) -> Result<(), VddError> {
        match self.status(filter) {
            Ok(_) => return Ok(()),
            Err(VddError::NotInstalled) => {}
            Err(err) => return Err(err),
        }

        if !inf_path.is_file() {
            return Err(VddError::NotInstalled);
        }

        let inf_wide: Vec<u16> = inf_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let hw_id_wide: Vec<u16> = "Root\\MttVDD\0".encode_utf16().collect();
        let mut hw_id_multi_sz: Vec<u16> = "Root\\MttVDD\0\0".encode_utf16().collect();

        let mut class_guid = unsafe { std::mem::zeroed() };
        let mut class_name = vec![0u16; MAX_CLASS_NAME_LEN as usize];
        let inf_ok = unsafe {
            SetupDiGetINFClassW(
                inf_wide.as_ptr(),
                &mut class_guid,
                class_name.as_mut_ptr(),
                class_name.len() as u32,
                null_mut(),
            )
        };
        if inf_ok == 0 {
            return Err(map_win32_error("SetupDiGetINFClassW", last_error()));
        }

        let handle = unsafe { SetupDiCreateDeviceInfoList(&class_guid, null_mut()) };
        if handle == INVALID_HANDLE_VALUE as isize {
            return Err(map_win32_error("SetupDiCreateDeviceInfoList", last_error()));
        }
        let dev_set = DeviceInfoSet(handle);

        let mut dev_info: SP_DEVINFO_DATA = unsafe { std::mem::zeroed() };
        dev_info.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
        let create_ok = unsafe {
            SetupDiCreateDeviceInfoW(
                dev_set.handle(),
                class_name.as_ptr(),
                &class_guid,
                null(),
                null_mut(),
                DICD_GENERATE_ID,
                &mut dev_info,
            )
        };
        if create_ok == 0 {
            return Err(map_win32_error("SetupDiCreateDeviceInfoW", last_error()));
        }

        let prop_bytes_len = hw_id_multi_sz.len() * size_of::<u16>();
        let prop_ok = unsafe {
            SetupDiSetDeviceRegistryPropertyW(
                dev_set.handle(),
                &mut dev_info,
                SPDRP_HARDWAREID,
                hw_id_multi_sz.as_mut_ptr() as *const u8,
                prop_bytes_len as u32,
            )
        };
        if prop_ok == 0 {
            return Err(map_win32_error(
                "SetupDiSetDeviceRegistryPropertyW",
                last_error(),
            ));
        }

        let reg_ok = unsafe {
            SetupDiCallClassInstaller(DIF_REGISTERDEVICE, dev_set.handle(), &dev_info)
        };
        if reg_ok == 0 {
            return Err(map_win32_error("SetupDiCallClassInstaller", last_error()));
        }

        let mut reboot_required = 0i32;
        let update_ok = unsafe {
            UpdateDriverForPlugAndPlayDevicesW(
                null_mut(),
                hw_id_wide.as_ptr(),
                inf_wide.as_ptr(),
                INSTALLFLAG_FORCE,
                &mut reboot_required,
            )
        };
        if update_ok == 0 {
            let err = last_error();
            unsafe {
                SetupDiCallClassInstaller(DIF_REMOVE, dev_set.handle(), &dev_info);
            }
            return Err(map_win32_error("UpdateDriverForPlugAndPlayDevicesW", err));
        }

        if reboot_required != 0 {
            return Err(VddError::RebootRequired);
        }

        Ok(())
    }
}

/// RAII wrapper around `HDEVINFO` that guarantees `SetupDiDestroyDeviceInfoList` on drop.
struct DeviceInfoSet(HDEVINFO);

impl DeviceInfoSet {
    fn display_present() -> Result<Self, VddError> {
        // SAFETY: `GUID_DEVCLASS_DISPLAY` is a valid static GUID pointer.
        let handle = unsafe {
            SetupDiGetClassDevsW(&GUID_DEVCLASS_DISPLAY, null(), null_mut(), DIGCF_PRESENT)
        };
        if handle == INVALID_HANDLE_VALUE as isize {
            return Err(map_win32_error("SetupDiGetClassDevsW", last_error()));
        }
        Ok(Self(handle))
    }

    fn handle(&self) -> HDEVINFO {
        self.0
    }
}

impl Drop for DeviceInfoSet {
    fn drop(&mut self) {
        // SAFETY: `self.0` was validated against `INVALID_HANDLE_VALUE` on construction.
        unsafe {
            SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}

struct MatchedDevice {
    dev_info: SP_DEVINFO_DATA,
    info: VddDeviceInfo,
}

fn find_matching_device(
    dev_set: &DeviceInfoSet,
    filter: &VddFilter,
) -> Result<MatchedDevice, VddError> {
    for index in 0.. {
        let mut dev_info: SP_DEVINFO_DATA = unsafe { std::mem::zeroed() };
        dev_info.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;

        // SAFETY: `dev_info.cbSize` is initialized and `dev_set` is valid.
        let ok = unsafe { SetupDiEnumDeviceInfo(dev_set.handle(), index, &mut dev_info) };
        if ok == 0 {
            let err = last_error();
            if err == ERROR_NO_MORE_ITEMS {
                break;
            }
            return Err(map_win32_error("SetupDiEnumDeviceInfo", err));
        }

        let hardware_ids = get_multi_sz_property(dev_set.handle(), &dev_info, SPDRP_HARDWAREID);
        let friendly_name = get_sz_property(dev_set.handle(), &dev_info, SPDRP_FRIENDLYNAME)
            .or_else(|| get_sz_property(dev_set.handle(), &dev_info, SPDRP_DEVICEDESC))
            .unwrap_or_default();

        if !filter.matches_pnp_device(&hardware_ids, &friendly_name) {
            continue;
        }

        let instance_id = get_instance_id(dev_set.handle(), &dev_info)?;
        let (status, problem_code) = query_devnode_status(dev_info.DevInst)?;
        let is_enabled = matches!(status, VddStatus::Enabled);

        return Ok(MatchedDevice {
            dev_info,
            info: VddDeviceInfo {
                friendly_name,
                instance_id,
                hardware_ids,
                status,
                is_enabled,
                problem_code,
            },
        });
    }

    Err(VddError::NotInstalled)
}

fn wait_until_ready(filter: &VddFilter, timeout: Duration) -> Result<(), VddError> {
    let deadline = Instant::now() + timeout;
    loop {
        let dev_set = DeviceInfoSet::display_present()?;
        if let Ok(found) = find_matching_device(&dev_set, filter) {
            if found.info.is_enabled {
                ensure_vdd_extended(filter);
                if is_display_attached(filter) {
                    return Ok(());
                }
            }
        }
        if Instant::now() >= deadline {
            return Err(VddError::Timeout);
        }
        thread::sleep(ENABLE_POLL_INTERVAL);
    }
}

const DISPLAYCONFIG_PATH_ACTIVE: u32 = 0x0000_0001;
const DISPLAYCONFIG_PATH_MODE_IDX_INVALID: u32 = 0xFFFF_FFFF;

fn same_luid(left: LUID, right: LUID) -> bool {
    left.LowPart == right.LowPart && left.HighPart == right.HighPart
}

fn matches_vdd_text(filter: &VddFilter, text: &str) -> bool {
    let hw_match = filter
        .hardware_id_pattern
        .as_deref()
        .is_some_and(|p| contains_ascii_case_insensitive(text, p));
    let name_match = filter
        .friendly_name
        .as_deref()
        .is_some_and(|n| contains_ascii_case_insensitive(text, n));

    hw_match
        || name_match
        || contains_ascii_case_insensitive(text, "MTT1337")
        || contains_ascii_case_insensitive(text, "VDD by MTT")
}

fn is_vdd_display_path(path: &DISPLAYCONFIG_PATH_INFO, filter: &VddFilter) -> bool {
    let mut target_name: DISPLAYCONFIG_TARGET_DEVICE_NAME = unsafe { std::mem::zeroed() };
    target_name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
    target_name.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
    target_name.header.adapterId = path.targetInfo.adapterId;
    target_name.header.id = path.targetInfo.id;
    if unsafe { DisplayConfigGetDeviceInfo(&mut target_name.header) } == ERROR_SUCCESS as i32 {
        let friendly = utf16_slice_to_string(&target_name.monitorFriendlyDeviceName);
        let device_path = utf16_slice_to_string(&target_name.monitorDevicePath);
        if matches_vdd_text(filter, &friendly) || matches_vdd_text(filter, &device_path) {
            return true;
        }
    }

    let mut adapter_name: DISPLAYCONFIG_ADAPTER_NAME = unsafe { std::mem::zeroed() };
    adapter_name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME;
    adapter_name.header.size = size_of::<DISPLAYCONFIG_ADAPTER_NAME>() as u32;
    adapter_name.header.adapterId = path.targetInfo.adapterId;
    if unsafe { DisplayConfigGetDeviceInfo(&mut adapter_name.header) } == ERROR_SUCCESS as i32 {
        let adapter_path = utf16_slice_to_string(&adapter_name.adapterDevicePath);
        if matches_vdd_text(filter, &adapter_path) {
            return true;
        }
    }

    false
}

fn ensure_vdd_extended(filter: &VddFilter) {
    let mut path_count: u32 = 0;
    let mut mode_count: u32 = 0;
    if unsafe { GetDisplayConfigBufferSizes(QDC_ALL_PATHS, &mut path_count, &mut mode_count) }
        != ERROR_SUCCESS
        || path_count == 0
    {
        return;
    }

    let mut all_paths: Vec<DISPLAYCONFIG_PATH_INFO> =
        vec![unsafe { std::mem::zeroed() }; path_count as usize];
    let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> =
        vec![unsafe { std::mem::zeroed() }; mode_count as usize];
    if unsafe {
        QueryDisplayConfig(
            QDC_ALL_PATHS,
            &mut path_count,
            all_paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            null_mut(),
        )
    } != ERROR_SUCCESS
    {
        return;
    }
    all_paths.truncate(path_count as usize);
    modes.truncate(mode_count as usize);

    let mut active_paths: Vec<DISPLAYCONFIG_PATH_INFO> = all_paths
        .iter()
        .copied()
        .filter(|p| (p.flags & DISPLAYCONFIG_PATH_ACTIVE) != 0)
        .collect();

    let vdd_active_idx = active_paths
        .iter()
        .position(|p| is_vdd_display_path(p, filter));

    let vdd_idx = match vdd_active_idx {
        Some(idx) => idx,
        None => {
            let Some(candidate) = all_paths
                .iter()
                .copied()
                .find(|p| p.targetInfo.targetAvailable != 0 && is_vdd_display_path(p, filter))
            else {
                return;
            };
            active_paths.push(candidate);
            active_paths.len() - 1
        }
    };

    let was_inactive = (active_paths[vdd_idx].flags & DISPLAYCONFIG_PATH_ACTIVE) == 0;
    let vdd_source = active_paths[vdd_idx].sourceInfo;
    let is_cloned = active_paths.iter().enumerate().any(|(i, p)| {
        i != vdd_idx
            && same_luid(p.sourceInfo.adapterId, vdd_source.adapterId)
            && p.sourceInfo.id == vdd_source.id
    });

    if !was_inactive && !is_cloned {
        return;
    }

    if is_cloned {
        let mut new_source_id: u32 = 0;
        while active_paths.iter().enumerate().any(|(i, p)| {
            i != vdd_idx
                && same_luid(p.sourceInfo.adapterId, vdd_source.adapterId)
                && p.sourceInfo.id == new_source_id
        }) {
            new_source_id += 1;
        }
        active_paths[vdd_idx].sourceInfo.id = new_source_id;
    }

    active_paths[vdd_idx].sourceInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
    active_paths[vdd_idx].flags |= DISPLAYCONFIG_PATH_ACTIVE;

    let result = unsafe {
        SetDisplayConfig(
            active_paths.len() as u32,
            active_paths.as_mut_ptr(),
            modes.len() as u32,
            modes.as_mut_ptr(),
            SDC_APPLY
                | SDC_USE_SUPPLIED_DISPLAY_CONFIG
                | SDC_ALLOW_CHANGES
                | SDC_SAVE_TO_DATABASE,
        )
    };
    if result != ERROR_SUCCESS as i32 {
        unsafe {
            SetDisplayConfig(0, null_mut(), 0, null_mut(), SDC_APPLY | SDC_TOPOLOGY_EXTEND);
        }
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

fn is_display_attached(filter: &VddFilter) -> bool {
    for adapter_index in 0.. {
        let mut adapter: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
        adapter.cb = size_of::<DISPLAY_DEVICEW>() as u32;
        if unsafe { EnumDisplayDevicesW(null(), adapter_index, &mut adapter, 0) } == 0 {
            break;
        }
        if (adapter.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP) == 0 {
            continue;
        }
        let device_string = utf16_slice_to_string(&adapter.DeviceString);
        let device_id = utf16_slice_to_string(&adapter.DeviceID);
        if filter.matches_display_adapter(&device_string, &device_id) {
            return true;
        }
    }
    false
}

fn query_devnode_status(dev_inst: u32) -> Result<(VddStatus, Option<u32>), VddError> {
    let mut status_flags = 0u32;
    let mut problem_number = 0u32;
    // SAFETY: `status_flags` and `problem_number` are valid out-pointers.
    let cr = unsafe { CM_Get_DevNode_Status(&mut status_flags, &mut problem_number, dev_inst, 0) };
    if cr != CR_SUCCESS {
        return Err(VddError::OsError {
            operation: "CM_Get_DevNode_Status",
            code: cr,
        });
    }

    let status = if (status_flags & DN_HAS_PROBLEM) != 0 {
        if problem_number == CM_PROB_DISABLED {
            VddStatus::Disabled
        } else {
            VddStatus::Error(format!("CM_PROB_{problem_number}"))
        }
    } else if (status_flags & DN_STARTED) != 0 {
        VddStatus::Enabled
    } else {
        VddStatus::Disabled
    };

    let problem_code = if (status_flags & DN_HAS_PROBLEM) != 0 {
        Some(problem_number)
    } else {
        None
    };

    Ok((status, problem_code))
}

fn get_instance_id(dev_set: HDEVINFO, dev_info: &SP_DEVINFO_DATA) -> Result<String, VddError> {
    let mut required_chars = 0u32;
    unsafe {
        SetupDiGetDeviceInstanceIdW(dev_set, dev_info, null_mut(), 0, &mut required_chars);
    }
    if required_chars == 0 {
        return Err(map_win32_error("SetupDiGetDeviceInstanceIdW", last_error()));
    }

    let mut buffer = vec![0u16; required_chars as usize];
    let ok = unsafe {
        SetupDiGetDeviceInstanceIdW(
            dev_set,
            dev_info,
            buffer.as_mut_ptr(),
            required_chars,
            &mut required_chars,
        )
    };
    if ok == 0 {
        return Err(map_win32_error("SetupDiGetDeviceInstanceIdW", last_error()));
    }
    Ok(utf16_slice_to_string(&buffer))
}

fn get_raw_registry_property(
    dev_set: HDEVINFO,
    dev_info: &SP_DEVINFO_DATA,
    property: u32,
) -> Option<Vec<u8>> {
    let mut required_bytes = 0u32;
    unsafe {
        SetupDiGetDeviceRegistryPropertyW(
            dev_set,
            dev_info,
            property,
            null_mut(),
            null_mut(),
            0,
            &mut required_bytes,
        );
    }
    let err = last_error();
    if err != ERROR_INSUFFICIENT_BUFFER || required_bytes == 0 {
        return None;
    }

    let mut buffer = vec![0u8; required_bytes as usize];
    let ok = unsafe {
        SetupDiGetDeviceRegistryPropertyW(
            dev_set,
            dev_info,
            property,
            null_mut(),
            buffer.as_mut_ptr(),
            required_bytes,
            &mut required_bytes,
        )
    };
    if ok == 0 {
        return None;
    }
    Some(buffer)
}

fn get_sz_property(
    dev_set: HDEVINFO,
    dev_info: &SP_DEVINFO_DATA,
    property: u32,
) -> Option<String> {
    let bytes = get_raw_registry_property(dev_set, dev_info, property)?;
    let words = bytes_to_u16_vec(&bytes);
    let text = utf16_slice_to_string(&words);
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn get_multi_sz_property(
    dev_set: HDEVINFO,
    dev_info: &SP_DEVINFO_DATA,
    property: u32,
) -> Vec<String> {
    let Some(bytes) = get_raw_registry_property(dev_set, dev_info, property) else {
        return Vec::new();
    };
    let words = bytes_to_u16_vec(&bytes);
    words
        .split(|&c| c == 0)
        .filter(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

fn bytes_to_u16_vec(bytes: &[u8]) -> Vec<u16> {
    bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect()
}

fn utf16_slice_to_string(words: &[u16]) -> String {
    let len = words.iter().position(|&c| c == 0).unwrap_or(words.len());
    String::from_utf16_lossy(&words[..len])
}

fn last_error() -> WIN32_ERROR {
    // SAFETY: `GetLastError` is always safe to call.
    unsafe { GetLastError() }
}

fn map_win32_error(operation: &'static str, code: WIN32_ERROR) -> VddError {
    if code == ERROR_ACCESS_DENIED {
        VddError::PermissionDenied
    } else {
        VddError::OsError { operation, code }
    }
}
