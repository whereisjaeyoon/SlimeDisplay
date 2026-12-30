# SlimeDisplay Cross-Platform Virtual Display Streaming

- **Project:** SlimeDisplay
- **Host:** Windows / macOS (`SlimeDisplay-server` + `SlimeDisplay-starter` GUI launcher)
- **Client:** Windows / macOS / iOS / Android (Browser)
- **Client implementation:** Embedded Web UI (HTML, CSS, JavaScript) served on the same origin (`/client/`, `/client/detailed/`)
- **Video transport:** WebRTC (H.264)
- **Signaling:** WebSocket
- **LAN pairing:** QR Code & Direct LAN URL (`http://<lan_ip>:<port>/client/`)
- **Windows virtual display:** Existing Virtual Display Driver (VDD) + `SlimeDisplay-windows-vdd-manager`
- **macOS virtual display:** `CGVirtualDisplay` (`SlimeDisplay-mac-core`)

---

## 1. Project Overview

**SlimeDisplay** uses a Windows or macOS computer as a Host to create a virtual extended display, then lets another device on the same network view that display in a browser.

The Host creates a virtual display recognized by the OS as a physical monitor. It captures the display, encodes it as H.264, and sends it to the Client over WebRTC. Both the management console (`/`, `/detailed`) and the WebRTC client (`/client/`, `/client/detailed/`) are served directly by `SlimeDisplay-server` over HTTP on the same origin, so mobile and tablet browsers can connect without mixed-content errors or installing a separate app.

### 1.1 Core Goals

1. Create a virtual extended display on the Host OS.
2. Capture the virtual display.
3. Hardware-encode video as H.264.
4. Discover and connect to the Host on the same LAN.
5. Stream video in real time using WebRTC.
6. Display the video in a web app on every Client platform.
7. Separate OS-specific display implementations into independent backends.

### 1.2 Basic Operation

```text
                  SlimeDisplay Host
                      |
             Virtual Display
                      |
                Frame Capture
                      |
                H.264 Encoder
                      |
                   WebRTC
                      |
              LAN / Wi-Fi
                      |
                Web Browser
                      |
                Video Display
```

> **Note:** The browser Client does not create a virtual display. The Host OS creates it, and the Client receives its image as video.

---

## 2. Virtual Display Implementation Strategy

Windows and macOS use different approaches to virtual display implementation.

| Platform | Implementation | Strategy |
|---|---|---|
| **Windows** | IDD / IddCx-based VDD | Reuse an existing VDD |
| **macOS** | `CGVirtualDisplay`-family APIs | Implement a separate backend |

### 2.1 Windows: Use an Existing VDD

On Windows, use an existing Virtual Display Driver (VDD) instead of developing an Indirect Display Driver (IDD) from scratch.

- **Project to evaluate first:** Virtual-Display-Driver
  - **Repository:** https://github.com/VirtualDrivers/Virtual-Display-Driver
  - **Releases:** https://github.com/VirtualDrivers/Virtual-Display-Driver/releases
  - **Wiki:** https://github.com/VirtualDrivers/Virtual-Display-Driver/wiki
- **Key features:**
  - Creates virtual monitors on Windows 10/11.
  - Supports resolution and refresh-rate configuration.
  - Includes SDR/HDR-related features.
  - Appears as a monitor in Windows Display settings.
  - Reuses an existing IDD/IddCx implementation.

#### Why Use an Existing VDD?

Developing an IDD on Windows requires:

- Implementing a driver based on IddCx.
- Building and testing the driver.
- Signing the driver.
- Handling the installer and administrator privileges.
- Verifying compatibility across Windows versions.

Using an existing VDD avoids driver development and lets the project focus on SlimeDisplay's core features: capture, encoding, and streaming.

> **Important:** A VDD is not a technology separate from an IDD. A VDD is itself a virtual display driver implemented using IDD. The strategy is to reuse an existing IDD implementation and its distributed binaries instead of writing an IDD from scratch.

#### Driver Signing and Distribution

Using the existing signed VDD binaries as-is can avoid building and signing a driver. Still, verify:

- The signing status of the Release driver that will actually be used.
- Compatibility with Windows 10/11 and the target architecture.
- The driver certificate chain.
- The license terms for redistributing the driver.
- Installation and removal procedures.
- The policy for future driver updates.

Modifying the VDD source or distributing a self-built driver will not retain the existing signature. SlimeDisplay requires installing the external VDD separately, checks/manages the PnP device (`Root\MttVDD`) via `SlimeDisplay-windows-vdd-manager`, and prompts with the VDD release download link in the console if missing.

### 2.2 Windows VDD Integration

```text
           SlimeDisplay Host
                  |
           Display Manager
                  |
   SlimeDisplay-windows-vdd-manager
                  |
          Existing VDD Driver
                  |
          Windows Display System
                  |
             Virtual Monitor
                  |
    DXGI Desktop Duplication + D3D11 VideoProcessor
                  |
     Media Foundation H.264 (3-tier HW/Safe-HW/SW)
                  |
                WebRTC
```

SlimeDisplay does not modify the VDD's internal driver code.

#### SlimeDisplay Responsibilities

1. Check whether the VDD is installed.
2. Enumerate Windows display devices.
3. Identify the virtual monitor.
4. Select the display to stream.
5. Capture the selected display.
6. Encode and transmit the video.

For the initial version, prefer enumerating and selecting the display created by the VDD through Windows APIs rather than directly editing the VDD settings file.

#### Display Identification

Identifying a display only by monitor index can select a different monitor after a reboot or physical-monitor change. Use information such as:

- Display Device Path
- Device Name
- Monitor Device Information
- Current resolution
- Active state

Store a stable device identifier where possible, and ask the user to select again if identification fails.

### 2.3 Windows Screen Capture

- **Capture technology candidates:**
  - Windows Graphics Capture
  - Desktop Duplication API
- **Recommended data flow:**

```text
Virtual Monitor
      |
Windows Display Composition
      |
Windows Graphics Capture
      |
D3D Texture
      |
Hardware H.264 Encoder
      |
WebRTC Video Track
```

Use GPU surfaces to minimize copies of frames into CPU memory. In the initial implementation, verify that only the selected VDD monitor can be captured and that the capture output can be passed to a GPU encoder.

### 2.4 macOS: CGVirtualDisplay

macOS cannot use the Windows VDD, so implement a separate Virtual Display Backend.

- **APIs to investigate:**
  - `CGVirtualDisplay`
  - `CGVirtualDisplayDescriptor`
  - `CGVirtualDisplaySettings`
  - `CGVirtualDisplayMode`

The `CGVirtualDisplay` family of APIs may not provide the same stability as ordinary public APIs. Account for private API dependencies and compatibility issues after macOS updates.

- **Expected flow:**

```text
CGVirtualDisplay
      |
macOS WindowServer
      |
ScreenCaptureKit
      |
VideoToolbox
      |
WebRTC
```

Verify the following separately on macOS:

- Virtual display creation and removal.
- Compatibility across macOS versions.
- Screen-capture permissions.
- VideoToolbox encoding.
- Distribution restrictions resulting from private API use.
- Recovery after sleep and reboot.

Keep the Windows and macOS implementations independent.

---

## 3. Overall System Architecture

```text
+----------------------------------------------------------+
|                       SlimeDisplay Host                  |
|                                                          |
|  +-------------------+                                   |
|  | Session Manager   |                                   |
|  +-------------------+                                   |
|           |                                              |
|  +-------------------+       +------------------------+  |
|  | Display Manager   |       | Signaling Server       |  |
|  +-------------------+       | WebSocket              |  |
|           |                  +------------------------+  |
|           |                            |                 |
|     +-----+------+                     |                 |
|     |            |                     |                 |
|     v            v                     |                 |
|  Windows       macOS                   |                 |
|  VDD Backend   VirtualDisplay          |                 |
|     |            |                     |                 |
|     +------+-----+                     |                 |
|            |                           |                 |
|       Frame Capture                    |                 |
|            |                           |                 |
|       H.264 Encoder                    |                 |
|            |                           |                 |
|          WebRTC -------------------------+               |
|                                                          |
+----------------------------------------------------------+
                       |
                  LAN / Wi-Fi
                       |
                       v
+----------------------------------------------------------+
|                     Web Client                           |
|                                                          |
|  +-------------------+                                   |
|  | Connection UI     |                                   |
|  +-------------------+                                   |
|           |                                              |
|  +-------------------+                                   |
|  | WebSocket         |                                   |
|  | Signaling         |                                   |
|  +-------------------+                                   |
|           |                                              |
|  +-------------------+                                   |
|  | RTCPeerConnection |                                   |
|  +-------------------+                                   |
|           |                                              |
|       HTML Video                                         |
|                                                          |
+----------------------------------------------------------+
```

### 3.1 Module Responsibilities

| Module | Responsibility |
|---|---|
| **Display Manager** | Creates virtual displays and manages their state |
| **Windows VDD Backend** | Integrates the existing VDD with Windows displays |
| **macOS Virtual Display Backend** | Creates virtual displays on macOS |
| **Capture Backend** | Captures the selected display |
| **Encoder** | Encodes H.264 video |
| **Discovery** | Finds the Host on the LAN |
| **Signaling** | Coordinates connections over WebSocket |
| **WebRTC Transport** | Streams video |
| **Web Client** | Displays video and provides the connection UI |

---

## 4. LAN Pairing & Same-Origin Serving

The Host and Client connect over the same LAN without external discovery services.

### 4.1 QR Code & Same-Origin URL

`SlimeDisplay-server` exposes `/api/device` with `lan_ip` and `http_port` and serves the browser client directly from `/client/` (Simple) and `/client/detailed/` (Detailed) on the same HTTP origin as the REST API and WebSocket signaling.

```text
Host (SlimeDisplay-server)
 |
 +-- Console UI at / & /detailed
 |    +-- Generates QR Code: http://<lan_ip>:<port>/client/?token=<token>
 |
 v
Browser Client (iPad, Phone, Desktop)
 |
 +-- Scans QR Code -> Opens /client/ with auto-filled token -> Connects over WebSocket & WebRTC
```

Because both the client page and signaling/API endpoints share the same HTTP origin, mobile/tablet browsers (including iPadOS Safari) do not hit HTTPS-to-HTTP mixed-content blocks.

### 4.2 Network Considerations

- Wi-Fi AP Isolation
- Guest Network
- VLAN
- Windows Firewall (TCP port `8080` by default)
- macOS Local Network & Screen Recording Permissions
- VPN and other-subnet environments

---

## 5. Signaling and WebRTC

### 5.1 WebSocket Responsibilities

WebSocket is used for session management and WebRTC connection negotiation, not for video transmission.

- Host/Client connection
- Pairing and authentication
- SDP Offer / Answer exchange
- ICE Candidate exchange
- Starting and stopping a stream
- Changing resolution and FPS
- Communicating connection state

### 5.2 WebRTC Responsibilities

WebRTC carries the actual video stream.

- H.264 Video Track
- RTP / SRTP
- ICE
- DTLS
- Future input control through a DataChannel

### 5.3 Connection Flow

```text
Browser Client                 SlimeDisplay Host
      |                            |
      |------ WebSocket ---------->|
      |                            |
      |------ SDP Offer ---------->|
      |<----- SDP Answer ----------|
      |                            |
      |<---- ICE Candidates ------>|
      |                            |
      |======= WebRTC =============|
      |                            |
      |       Video Stream         |
      |                            |
```

Prioritize direct connections in the initial LAN environment. Add STUN/TURN servers if other networks or NAT environments must be supported.

### 5.4 Codec

Use **H.264** as the initial codec.

- **Host:**
  - Windows: Hardware H.264 encoder
  - macOS: VideoToolbox
- **Client:**
  - Browser WebRTC decoder
  - `HTMLVideoElement`

The browser connects the `MediaStream` received through the `RTCPeerConnection` `ontrack` event to a `<video>` element.

---

## 6. Security Design

Do not assume that every device on the same LAN is trusted.

### 6.1 Pairing

1. The Host generates a one-time Pairing Token.
2. The Host creates a QR code.
3. The Client scans the QR code.
4. The Client requests a connection to the Host.
5. The Host approves the connection.
6. The Host issues a Session Token.
7. The WebRTC connection starts.

### 6.2 Security Requirements

- Token-based authentication (`SLIMEDISPLAY_TOKEN`, bearer token / `?token=` query)
- WebRTC DTLS-SRTP media encryption
- Host-side session management and termination
- Same-origin HTTP/WebSocket signaling on LAN

Remote keyboard and mouse control is disabled by default in the initial version.

### 6.3 Certificates

Use HTTPS/WSS to meet browser secure-context requirements. If using a self-signed certificate on a local network, each device may need to be configured to trust it. Design the certificate issuance and installation UX separately.

---

## 7. Web Client

All Clients use the same web application.

- **Technology stack:** HTML, CSS, TypeScript, WebSocket, WebRTC API

### 7.1 Supported Platforms

| Platform | Browser |
|---|---|
| **Windows** | Chrome / Edge |
| **macOS** | Safari / Chrome |
| **iOS** | Safari |
| **Android** | Chrome |

### 7.2 Main Features

- Connect to a Host
- QR-code pairing
- Display connection state
- Play video in real time
- Toggle fullscreen
- Display resolution and FPS
- Disconnect

### 7.3 Video Reception Example

```typescript
const pc = new RTCPeerConnection();

pc.ontrack = (event) => {
    const video = document.querySelector("video");
    if (video) {
        video.srcObject = event.streams[0];
        video.play();
    }
};
```

---

## 8. Performance Design

### Initial Targets

| Item | Target |
|---|---|
| **Resolution** | 1920 × 1080 |
| **FPS** | Up to 60 |
| **Codec** | H.264 |
| **Encoding** | Hardware encoding |
| **Network** | LAN |
| **Client** | Browser |

These are initial test targets. Actual performance depends on hardware, network, and browser.

### 8.1 Performance Measurement

Measure each of the following separately:

1. Capture Latency
2. Encoding Latency
3. Network Latency
4. Decoding Latency
5. Rendering Latency

Measure frame drops, jitter, and long-running stability in addition to average latency.

### 8.2 Optimization

- Use GPU-surface-based processing.
- Minimize CPU-memory copies.
- Use a hardware encoder.
- Limit the frame queue.
- Drop stale frames.
- Adjust bitrate based on network conditions.
- Adjust FPS and resolution when needed.

---

## 9. Repository Layout

```text
SlimeDisplay/
├── include/                          # Shared C ABI headers (slimedisplay.h, slimedisplay_types.h)
├── SlimeDisplay-windows-core/        # Windows C++ DLL (VDD display, DXGI/GDI capture, MF H.264)
├── SlimeDisplay-windows-vdd-manager/ # Windows Rust crate for VDD PnP device control
├── SlimeDisplay-mac-core/            # macOS Swift/ObjC++ framework (CGVirtualDisplay, SCK, VT)
├── SlimeDisplay-server/              # Cross-platform Rust server (HTTP, WS, WebRTC, embedded UI)
├── SlimeDisplay-client/              # Browser WebRTC client (Simple & Detailed UI)
├── SlimeDisplay-starter/             # Cross-platform GUI launcher (eframe/egui)
├── installer/                        # Windows Inno Setup & macOS DMG packaging scripts
├── options/                          # UI design samples (Option 1..10)
├── notes/                            # Architecture notes, analysis, and troubleshooting logs
└── Assets/                           # App icons and logos
```

---

## 10. Current Capabilities & Packaging

- **Windows Host:** VDD auto-enable/restore via `SlimeDisplay-windows-vdd-manager`, DXGI Desktop Duplication (`AcquireNextFrame` timeout) + D3D11 VideoProcessor NV12 conversion, Media Foundation H.264 with 3-tier fallback (`HW MFT` → `Safe HW MFT` → `SW MFT`), and `SlimeDisplay-windows-x64-setup.exe` / Portable ZIP.
- **macOS Host:** `CGVirtualDisplay`, `ScreenCaptureKit` NV12 capture, `VideoToolbox` Constrained Baseline H.264 (`10 Mbps` avg / `15 Mbps` peak), and `SlimeDisplay-macos.dmg` / `.tar.gz`.
- **Console & Client UI:** Simple (`/`, `/client/`) and Detailed (`/detailed`, `/client/detailed/`) modes with Dark (Option 6) / Light (Option 7) themes, KR / ENG localization, and QR code pairing.
- **Launcher (`SlimeDisplay-starter`):** `340x340` GUI launcher for configuring port/token and starting `SlimeDisplay-server` (with UAC admin elevation on Windows).

---

## 11. Key Technical Risks

| Risk | Mitigation |
|---|---|
| **VDD driver signature changes** | Verify the signature of the Release binary used for distribution |
| **VDD update compatibility** | Minimize dependence on internal driver implementation |
| **Display identifier changes** | Rediscover the display using device information |
| **macOS private API changes** | Isolate the implementation in a separate backend |
| **Browser mDNS / mixed-content limits** | Serve client UI on same HTTP origin + QR code pairing |
| **AP Isolation** | Provide network diagnostics |
| **H.264 / GPU driver compatibility** | 3-tier HW → Safe-HW → SW encoder fallback on Windows; Constrained Baseline |
| **GPU encoding latency** | Use hardware encoders, GPU NV12 conversion, and `AcquireNextFrame` timeout |

---

## 12. MVP Scope and Direction

The project delivers both **Windows (external VDD)** and **macOS (`CGVirtualDisplay`)** Hosts with a shared Rust WebRTC server and zero-install browser clients:

- Identify/manage the virtual monitor on Windows (VDD) or create it on macOS (`CGVirtualDisplay`).
- Capture the selected display with low-latency GPU paths.
- Hardware-encode H.264 (`10 Mbps` avg, Constrained Baseline) with safe fallbacks.
- Transmit video over WebRTC to `/client/` or `/client/detailed/`.
- Pair mobile, tablet, or desktop browsers via QR code or LAN URL.

---

## 13. References

- **Windows VDD**
  - Virtual-Display-Driver GitHub
  - Virtual-Display-Driver Releases
  - Microsoft IDD Model Overview
  - Microsoft IDD Sample
- **Windows Capture**
  - Windows Graphics Capture
- **WebRTC**
  - WebRTC Peer Connections
  - MDN RTCPeerConnection
  - W3C WebRTC Specification
- **macOS**
  - Apple ScreenCaptureKit
  - Apple VideoToolbox

> **Design note:** Verify the VDD's signing status, redistribution rights, installation interface, and distribution feasibility of macOS private APIs separately for the versions and distribution environments that will actually be used.
