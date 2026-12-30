# SlimeDisplay-mac-core

Virtual display creation, hardware-accelerated screen capture, and H.264 video encoding framework for macOS.

## Overview

`SlimeDisplay-mac-core` is a macOS framework written in **Swift** and **Objective-C++** that exposes a **C ABI** (`include/SDAPI.h`). It is designed to be linked by `SlimeDisplay-server` (Rust) or standalone C/Swift hosts.

### Core Features

1. **Virtual Display (`CGVirtualDisplay`)**
   - Dynamically creates and manages virtual displays using macOS private `CoreGraphics` APIs (`CGVirtualDisplayDescriptor`, `CGVirtualDisplaySettings`, `CGVirtualDisplayMode`).
   - Supports configurable resolutions, refresh rates, and HiDPI settings.

2. **Hardware Screen Capture (`ScreenCaptureKit`)**
   - Captures the virtual display via `SCStream` and `SCStreamOutput` at low latency.
   - Outputs `CVPixelBuffer` frames in `kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange` (NV12) directly in GPU/IOSurface memory.

3. **Hardware H.264 Encoding (`VideoToolbox`)**
   - Encodes `CVPixelBuffer` frames via `VTCompressionSession` using hardware H.264 encoding (`kCMVideoCodecType_H264`).
   - Profile: `kVTProfileLevel_H264_ConstrainedBaseline_AutoLevel` (WebRTC compatible).
   - Low-latency tuning: `RealTime = true`, `AllowFrameReordering = false`, `MaxFrameDelayCount = 0`.
   - Bitrate & keyframes: `10 Mbps` average (`AverageBitRate`), `15 Mbps` peak (`DataRateLimits`, 1.5x), `MaxKeyFrameInterval = max(fps * 2, 1)`.
   - Outputs Annex-B format (`0x00 00 00 01` start codes with inline SPS/PPS on keyframes).

4. **C ABI Interface (`SDAPI.h`)**
   - Pure C API (`sd_create_virtual_display`, `sd_destroy_virtual_display`, `sd_start_capture`, `sd_stop_capture`, `sd_start_encoder`, `sd_stop_encoder`, etc.) for FFI integration with `SlimeDisplay-server`.

---

## Requirements

- **OS:** macOS 12.3+ (ScreenCaptureKit)
- **Tools:** Xcode / Command Line Tools (`xcrun swiftc`, `xcrun clang++`)
- **Permissions:** Screen Recording permission (for the host app / terminal running `SlimeDisplay-server` or `SlimeDisplay-starter`)

---

## Project Structure

```
SlimeDisplay-mac-core/
├── SlimeDisplay-mac-core.xcodeproj/
│   └── project.xcproj
├── SlimeDisplay-mac-core/
│   ├── include/
│   │   ├── SDAPI.h                        # Public C ABI header
│   │   ├── SlimeDisplay-Bridging-Header.h # Swift-to-ObjC++ bridging
│   │   └── CGVirtualDisplayPrivate.h      # Private CGVirtualDisplay declarations
│   ├── SDAPI.mm                           # C ABI implementation
│   ├── DisplayManager.swift               # CGVirtualDisplay management
│   ├── CaptureManager.swift               # ScreenCaptureKit capture
│   ├── EncoderManager.swift               # VideoToolbox H.264 encoder
│   └── Info.plist
└── README.md
```

---

## Building

### Via macOS Installer / DMG Script

`installer/macos/build-dmg.sh` builds `SlimeDisplay_mac_core.framework` (using `xcodebuild` when `project.pbxproj` is present, or directly via `xcrun swiftc` and `xcrun clang++` when using `project.xcproj`), then builds `SlimeDisplay-server`, `SlimeDisplay-starter`, and packages `SlimeDisplay.app` and `SlimeDisplay-macos.dmg`.

### Direct Framework Build (CLI)

If building the framework standalone without `project.pbxproj`, refer to `installer/macos/build-dmg.sh` for the `xcrun swiftc` + `xcrun clang++` compilation and framework bundling steps.

---

## Integration with SlimeDisplay-server

`SlimeDisplay-server` links `SlimeDisplay_mac_core.framework` via `SlimeDisplay-server/build.rs` on macOS (`#[cfg(target_os = "macos")]`) and streams the Annex-B H.264 NAL units over WebRTC with WebSocket signaling and browser clients served from `/client/`.

## License

MIT License
