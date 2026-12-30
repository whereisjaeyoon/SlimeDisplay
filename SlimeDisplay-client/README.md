# SlimeDisplay Client

Browser-based WebRTC receiver client for SlimeDisplay (`SlimeDisplay-client/web-test/`).

## Hosted Routes (Recommended)

When `SlimeDisplay-server` is running, the client is served directly over HTTP on the same origin as the signaling and API endpoints (avoiding mixed-content / HTTPS-to-HTTP issues on iPadOS, iOS, and mobile browsers):

- **Simple Client (`/client/`)** — `web-test/simple.html`
  - Password input + one-click connect at **1920x1080 (FHD) @ 60Hz**
  - Supports `?token=<password>` query parameter (auto-filled when scanning the server console QR code)
  - Minimalist UI without debug logs or telemetry panels
- **Detailed Client (`/client/detailed/`)** — `web-test/index.html`, `app.js`, `styles.css`
  - Custom resolution (`1920x1080`, `1280x720`, `2560x1440`, `3840x2160`) and FPS (`30`, `60`)
  - Manual server URL / port / password configuration
  - Live WebRTC status, `jitterBufferTarget` control, `inbound-rtp` statistics (FPS, bitrate, resolution, packet loss), and event log

Both client modes support:
- **Themes:** Dark mode (Option 6) and Light mode (Option 7)
- **Languages:** Korean (`KR`) and English (`ENG`)

## Standalone Local Development

You can also serve `SlimeDisplay-client/web-test/` with a static HTTP server during UI development:

```bash
cd SlimeDisplay-client/web-test
python3 -m http.server 3000
```

Then open `http://localhost:3000/index.html` (Detailed) or `http://localhost:3000/simple.html` (Simple) and enter the `SlimeDisplay-server` host/port (default `8080`) and password.
