//! Safe adapter over the SlimeDisplay C ABI.
//!
//! [`DisplayBackend`] is the boundary between the server and the native library.
//! No raw pointers cross it. [`NativeAdapter`] implements it over FFI (feature
//! `native`); [`MockAdapter`] implements it in-process for tests and development.

use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::mpsc;

use super::{DisplayConfig, DisplayInfo};
use crate::{ffi::SdError, streaming::EncodedFrame};

/// Channel that receives encoded frames copied out of the native callback.
pub type FrameSink = mpsc::Sender<EncodedFrame>;

pub trait DisplayBackend: Send {
    fn create_virtual_display(&mut self, config: DisplayConfig) -> Result<(), SdError>;
    fn destroy_virtual_display(&mut self) -> Result<(), SdError>;
    fn display_info(&mut self) -> Result<DisplayInfo, SdError>;

    fn start_capture(&mut self) -> Result<(), SdError>;
    fn stop_capture(&mut self) -> Result<(), SdError>;

    fn start_encoder(&mut self) -> Result<(), SdError>;
    fn stop_encoder(&mut self) -> Result<(), SdError>;

    /// Registers (`Some`) or unregisters (`None`) the encoded-frame sink.
    fn set_frame_sink(&mut self, sink: Option<FrameSink>) -> Result<(), SdError>;

    fn version(&self) -> u32;
}

/// Returns the native backend when built with `native`, otherwise the mock.
pub fn default_backend() -> Result<Box<dyn DisplayBackend>, SdError> {
    #[cfg(feature = "native")]
    {
        Ok(Box::new(NativeAdapter::new()?))
    }
    #[cfg(not(feature = "native"))]
    {
        tracing::warn!("built without the `native` feature; using the mock display backend");
        Ok(Box::new(MockAdapter::default()))
    }
}

#[cfg(feature = "native")]
pub use native::NativeAdapter;

#[cfg(feature = "native")]
mod native {
    use std::{
        ffi::c_void,
        ptr::{self, NonNull},
        slice,
        sync::atomic::{AtomicBool, AtomicU64, Ordering},
        time::Instant,
    };

    use bytes::Bytes;
    #[cfg(windows)]
    use slime_display_windows_vdd_manager::{VddError, VddManager};
    use tracing::warn;

    use super::{DisplayBackend, FrameSink};
    use crate::{
        display::{DisplayConfig, DisplayInfo},
        ffi::{check, slimedisplay as sys, SdError},
        streaming::EncodedFrame,
    };

    /// Passed to the native library as `user_data`. Boxed so its address stays stable.
    struct CallbackContext {
        sink: FrameSink,
        queue_drops: AtomicU64,
        awaiting_keyframe: AtomicBool,
    }

    /// Owns the native `SD_Handle` and the callback context.
    pub struct NativeAdapter {
        handle: NonNull<sys::SD_Handle>,
        callback_ctx: Option<Box<CallbackContext>>,
        #[cfg(windows)]
        vdd_manager: VddManager,
        #[cfg(windows)]
        vdd_enabled_by_us: bool,
    }

    // SAFETY: the handle is only used through `&mut self` (DisplayService sits behind
    // a mutex), and the C ABI does not require calls to come from the creating thread.
    unsafe impl Send for NativeAdapter {}

    impl NativeAdapter {
        pub fn new() -> Result<Self, SdError> {
            let mut raw: *mut sys::SD_Handle = ptr::null_mut();
            check(unsafe { sys::sd_create(&mut raw) })?;
            let handle = NonNull::new(raw).ok_or(SdError::Initialization)?;
            Ok(Self {
                handle,
                callback_ctx: None,
                #[cfg(windows)]
                vdd_manager: VddManager::new(),
                #[cfg(windows)]
                vdd_enabled_by_us: false,
            })
        }

        fn raw(&self) -> *mut sys::SD_Handle {
            self.handle.as_ptr()
        }
    }

    impl DisplayBackend for NativeAdapter {
        fn create_virtual_display(&mut self, config: DisplayConfig) -> Result<(), SdError> {
            #[cfg(windows)]
            self.ensure_windows_vdd_enabled()?;

            let config = sys::SD_DisplayConfig {
                width: config.width,
                height: config.height,
                fps: config.fps,
            };
            let result = check(unsafe { sys::sd_create_virtual_display(self.raw(), &config) });
            #[cfg(windows)]
            if result.is_err() {
                self.restore_windows_vdd();
            }
            result
        }

        fn destroy_virtual_display(&mut self) -> Result<(), SdError> {
            let result = check(unsafe { sys::sd_destroy_virtual_display(self.raw()) });
            #[cfg(windows)]
            self.restore_windows_vdd();
            result
        }

        fn display_info(&mut self) -> Result<DisplayInfo, SdError> {
            let mut info = sys::SD_DisplayInfo {
                id: 0,
                width: 0,
                height: 0,
                refresh_rate: 0,
            };
            check(unsafe { sys::sd_get_virtual_display_info(self.raw(), &mut info) })?;
            Ok(DisplayInfo {
                id: info.id,
                width: info.width,
                height: info.height,
                refresh_rate: info.refresh_rate,
            })
        }

        fn start_capture(&mut self) -> Result<(), SdError> {
            check(unsafe { sys::sd_start_capture(self.raw()) })
        }

        fn stop_capture(&mut self) -> Result<(), SdError> {
            check(unsafe { sys::sd_stop_capture(self.raw()) })
        }

        fn start_encoder(&mut self) -> Result<(), SdError> {
            check(unsafe { sys::sd_start_encoder(self.raw()) })
        }

        fn stop_encoder(&mut self) -> Result<(), SdError> {
            check(unsafe { sys::sd_stop_encoder(self.raw()) })
        }

        fn set_frame_sink(&mut self, sink: Option<FrameSink>) -> Result<(), SdError> {
            // Both branches rely on the native library guaranteeing that, once
            // sd_set_encoded_frame_callback returns, no callback is still using the
            // previous user_data, and that NULL unregisters (README §4.7, §9.3).
            let Some(sink) = sink else {
                check(unsafe {
                    sys::sd_set_encoded_frame_callback(self.raw(), None, ptr::null_mut())
                })?;
                self.callback_ctx = None;
                return Ok(());
            };

            let ctx = Box::new(CallbackContext {
                sink,
                queue_drops: AtomicU64::new(0),
                awaiting_keyframe: AtomicBool::new(false),
            });
            let user_data = &*ctx as *const CallbackContext as *mut c_void;
            check(unsafe {
                sys::sd_set_encoded_frame_callback(self.raw(), Some(on_encoded_frame), user_data)
            })?;
            self.callback_ctx = Some(ctx);
            Ok(())
        }

        fn version(&self) -> u32 {
            unsafe { sys::sd_get_version() }
        }
    }

    #[cfg(windows)]
    impl NativeAdapter {
        fn ensure_vdd_hardware_cursor_disabled() {
            const VDD_SETTINGS_PATH: &str = r"C:\VirtualDisplayDriver\vdd_settings.xml";
            let Ok(contents) = std::fs::read_to_string(VDD_SETTINGS_PATH) else {
                return;
            };
            let lower = contents.to_ascii_lowercase();
            let Some(start) = lower.find("<hardwarecursor>") else {
                return;
            };
            let after_open = start + "<hardwarecursor>".len();
            let Some(end_rel) = lower[after_open..].find("</hardwarecursor>") else {
                return;
            };
            let value_end = after_open + end_rel;
            let current_value = contents[after_open..value_end].trim();
            if current_value.eq_ignore_ascii_case("false")
                && &contents[start..value_end + "</hardwarecursor>".len()]
                    == "<HardwareCursor>false</HardwareCursor>"
            {
                return;
            }
            let close_end = value_end + "</hardwarecursor>".len();
            let mut updated = String::with_capacity(contents.len() + 8);
            updated.push_str(&contents[..start]);
            updated.push_str("<HardwareCursor>false</HardwareCursor>");
            updated.push_str(&contents[close_end..]);
            match std::fs::write(VDD_SETTINGS_PATH, updated) {
                Ok(()) => {
                    tracing::info!("updated C:\\VirtualDisplayDriver\\vdd_settings.xml: HardwareCursor=false");
                }
                Err(err) => {
                    warn!(error = %err, "failed to update HardwareCursor in vdd_settings.xml");
                }
            }
        }

        fn ensure_windows_vdd_enabled(&mut self) -> Result<(), SdError> {
            Self::ensure_vdd_hardware_cursor_disabled();
            match self.vdd_manager.status() {
                Ok(info) if info.is_enabled => Ok(()),
                Ok(_) => match self.vdd_manager.enable() {
                    Ok(()) => {
                        self.vdd_enabled_by_us = true;
                        Ok(())
                    }
                    Err(VddError::PermissionDenied) => {
                        warn!("administrator privileges are required to enable the Windows VDD device");
                        Err(SdError::PermissionDenied)
                    }
                    Err(err) => {
                        warn!(error = %err, "failed to enable Windows VDD device");
                        Err(SdError::Initialization)
                    }
                },
                Err(VddError::NotInstalled) => {
                    warn!("Windows Virtual Display Driver is not installed");
                    Err(SdError::NotSupported)
                }
                Err(VddError::PermissionDenied) => Err(SdError::PermissionDenied),
                Err(err) => {
                    warn!(error = %err, "failed to query Windows VDD status");
                    Err(SdError::Initialization)
                }
            }
        }

        fn restore_windows_vdd(&mut self) {
            if self.vdd_enabled_by_us {
                if let Err(err) = self.vdd_manager.disable() {
                    warn!(error = %err, "failed to disable Windows VDD device on cleanup");
                }
                self.vdd_enabled_by_us = false;
            }
        }
    }

    impl Drop for NativeAdapter {
        fn drop(&mut self) {
            if self.callback_ctx.is_some() {
                let _ = self.set_frame_sink(None);
            }
            unsafe { sys::sd_destroy(self.raw()) };
            #[cfg(windows)]
            self.restore_windows_vdd();
            // Any remaining callback_ctx is dropped after sd_destroy, so it outlives the handle.
        }
    }

    /// Runs on the native encoder thread: copy, forward, return. Never block here.
    unsafe extern "C" fn on_encoded_frame(
        data: *const u8,
        size: u32,
        presentation_time: i64,
        is_keyframe: i32,
        user_data: *mut c_void,
    ) {
        if data.is_null() || user_data.is_null() {
            return;
        }
        // SAFETY: user_data is the CallbackContext owned by NativeAdapter, which stays
        // alive until the callback is unregistered.
        let ctx = unsafe { &*(user_data as *const CallbackContext) };
        let is_keyframe = is_keyframe != 0;

        if ctx.awaiting_keyframe.load(Ordering::Acquire) {
            if !is_keyframe {
                let drops = ctx.queue_drops.fetch_add(1, Ordering::Relaxed) + 1;
                if drops == 1 || drops % 60 == 0 {
                    warn!(
                        ingest_queue_drops = drops,
                        "dropping delta frame while waiting for a keyframe after queue overflow"
                    );
                }
                return;
            }
            ctx.awaiting_keyframe.store(false, Ordering::Release);
        }

        // SAFETY: data is borrowed for `size` bytes only for this call; copy it out.
        let data = Bytes::copy_from_slice(unsafe { slice::from_raw_parts(data, size as usize) });

        // Drop the frame rather than block when the pipeline is full (low latency).
        let queue_depth = ctx.sink.max_capacity().saturating_sub(ctx.sink.capacity());
        let frame = EncodedFrame {
            data,
            pts: presentation_time,
            is_keyframe,
            callback_received_at: Instant::now(),
            ingest_queue_depth: queue_depth,
            ingest_queue_drops: ctx.queue_drops.load(Ordering::Relaxed),
        };
        match ctx.sink.try_send(frame) {
            Ok(()) => {}
            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                ctx.awaiting_keyframe.store(true, Ordering::Release);
                let drops = ctx.queue_drops.fetch_add(1, Ordering::Relaxed) + 1;
                if drops == 1 || drops % 60 == 0 {
                    warn!(
                        ingest_queue_drops = drops,
                        ingest_queue_capacity = ctx.sink.max_capacity(),
                        "dropping encoded frame because the ingest queue is full"
                    );
                }
            }
            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                warn!("discarding encoded frame because the ingest queue is closed");
            }
        }
    }
}

#[derive(Debug, Default)]
struct MockState {
    calls: Vec<&'static str>,
    config: Option<DisplayConfig>,
    sink: Option<FrameSink>,
}

/// In-process backend that records calls. Clones share state, so tests can keep
/// a handle after boxing one into a `DisplayService`.
#[derive(Debug, Clone, Default)]
pub struct MockAdapter {
    state: Arc<Mutex<MockState>>,
}

impl MockAdapter {
    /// Backend calls made so far, in order.
    pub fn calls(&self) -> Vec<&'static str> {
        self.state.lock().unwrap().calls.clone()
    }

    /// Simulates the native encoder producing a frame. Returns false if no sink
    /// is registered or the sink is full.
    pub fn emit(&self, frame: EncodedFrame) -> bool {
        self.state
            .lock()
            .unwrap()
            .sink
            .as_ref()
            .is_some_and(|sink| sink.try_send(frame).is_ok())
    }

    fn record(&self, call: &'static str) -> MutexGuard<'_, MockState> {
        let mut state = self.state.lock().unwrap();
        state.calls.push(call);
        state
    }
}

impl DisplayBackend for MockAdapter {
    fn create_virtual_display(&mut self, config: DisplayConfig) -> Result<(), SdError> {
        self.record("create_virtual_display").config = Some(config);
        Ok(())
    }

    fn destroy_virtual_display(&mut self) -> Result<(), SdError> {
        self.record("destroy_virtual_display").config = None;
        Ok(())
    }

    fn display_info(&mut self) -> Result<DisplayInfo, SdError> {
        let config = self.record("display_info").config.ok_or(SdError::InvalidState)?;
        Ok(DisplayInfo {
            id: 1,
            width: config.width,
            height: config.height,
            refresh_rate: config.fps,
        })
    }

    fn start_capture(&mut self) -> Result<(), SdError> {
        drop(self.record("start_capture"));
        Ok(())
    }

    fn stop_capture(&mut self) -> Result<(), SdError> {
        drop(self.record("stop_capture"));
        Ok(())
    }

    fn start_encoder(&mut self) -> Result<(), SdError> {
        drop(self.record("start_encoder"));
        Ok(())
    }

    fn stop_encoder(&mut self) -> Result<(), SdError> {
        drop(self.record("stop_encoder"));
        Ok(())
    }

    fn set_frame_sink(&mut self, sink: Option<FrameSink>) -> Result<(), SdError> {
        let call = if sink.is_some() { "set_frame_sink" } else { "clear_frame_sink" };
        self.record(call).sink = sink;
        Ok(())
    }

    fn version(&self) -> u32 {
        0
    }
}
