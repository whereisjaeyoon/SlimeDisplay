# Sojung's Checklist

My parts: **SlimeDisplay-server** (Rust, running on macOS) + **iOS client** (web app in Safari, hosted by the server from `SlimeDisplay-server/frontend/`).

Detailed server tasks: [SlimeDisplay-server/TODO.md](SlimeDisplay-server/TODO.md) · Design issues: [issue.md](issue.md)

Dev setup:
- I write code on Windows; the code runs on the Mac through VS Code Remote-SSH (Step 2).
- Run the server: `SLIMEDISPLAY_TOKEN=devtoken cargo run` on the Mac (zsh) · `$env:SLIMEDISPLAY_TOKEN="devtoken"; cargo run` on Windows
- Server address on Wi-Fi: Windows PC `192.168.4.24:8080` · Mac `<mac IP>:8080` (check with `ipconfig` / `ipconfig getifaddr en0`)
- Without `--features native` the server uses the mock backend, so Windows is fine for everything except real capture.
- Debugging Safari on iPad (Web Inspector) needs the Mac: plug in the iPad, then Safari → Develop menu.

---

## ✅ Step 1: Server running (server)

- [x] `cargo build` and `cargo test` pass (14 tests)
- [x] `cargo run` works; all HTTP endpoints respond (mock backend)
- [x] Windows Firewall allows port 8080
- [x] iPad opens `http://192.168.4.24:8080/api/health` and sees `ok`

## ✅ Step 2: Mac dev setup with Remote-SSH

- [x] Mac: System Settings → General → Sharing → turn on **Remote Login**
- [x] Mac: note the user name (`Patron`) and IP (`ipconfig getifaddr en0`)
  - Mac, PC and iPad must all be on the same Wi-Fi (a `10.x` Mac address meant a different network)
- [x] Windows: check `ssh Patron@<mac IP>` works in PowerShell
- [ ] Windows: (optional) SSH key so it stops asking for the password: `ssh-keygen`, then add `~/.ssh/id_ed25519.pub` to the Mac's `~/.ssh/authorized_keys`
- [x] Windows: install the VS Code **Remote - SSH** extension → `Ctrl+Shift+P` → "Remote-SSH: Connect to Host…" → `Patron@<mac IP>`
- [x] Mac (through the remote terminal): install Xcode Command Line Tools (`xcode-select --install`) and Rust (`curl https://sh.rustup.rs -sSf | sh`)
  - If `cargo` isn't found: `source "$HOME/.cargo/env"`
- [x] Mac: set up Git (name, email, GitHub access) and clone the repo
  - Save the SSH key passphrase: `ssh-add --apple-use-keychain ~/.ssh/id_ed25519`
- [x] Mac: `cargo test` passes in `SlimeDisplay-server/`
- [x] Mac: `cargo run`, then iPad opens `http://<mac IP>:8080/api/health` and sees `ok`
  - The `unused dependency webrtc` warning is expected until Step 5
  - If it fails: System Settings → Network → Firewall → allow `slime-display-server`

## Step 3: Client skeleton, hosted by the server (both)

- [x] Create React + Vite + TypeScript app in `SlimeDisplay-server/frontend/`
- [x] Server serves the built files (`tower-http` `ServeDir`, unknown paths → `index.html`)
- [ ] iPad opens `http://<server IP>:8080/` and it shows the device info
- [ ] Same check on the Mac: `git pull`, then `npm install && npm run build` in `frontend/`, then `cargo run`
- How to work on it: see [frontend/README.md](SlimeDisplay-server/frontend/README.md)
  - After changing the page: `npm run build`, then refresh (no server restart needed)
  - For hot reload: `npm run dev` (proxies the API to the server on :8080)

## Step 4: Signaling end to end (both)

- [ ] Client opens `/ws/signaling?token=...`
- [ ] Client sends `session-create` and shows the returned session ID

## Step 5: Video with fake frames (both). Riskiest step, do early

- [ ] Server: implement `handle_offer` (TODO.md §3), fed by a pre-recorded `.h264` test file
- [ ] Client: iOS Safari fixes (issue #2)
  - [ ] receive-only video transceiver before creating the offer
  - [ ] `<video autoplay playsinline muted>`
  - [ ] fall back to `new MediaStream([e.track])` if `e.streams[0]` is missing
  - [ ] play button if `play()` is rejected
- [ ] **Goal:** test video plays on the iPad

## Step 6: HTTPS/WSS on the iPad (both, issue #3)

- [ ] Serve over HTTPS with a self-signed certificate
- [ ] On the real iPad: page + WebSocket + WebRTC all work after accepting the warning once
- [ ] If it fails → the connection design must change; raise it with the team

## Step 7: Real capture on macOS (server, on the Mac)

- [ ] Give the server permission in System Settings → Privacy & Security → **Screen Recording** when macOS asks (approve on the Mac's own screen)
- [ ] Build `SlimeDisplay.framework` from `SlimeDisplay-mac-core` in Xcode
- [ ] Run the server with `--features native` and `SLIMEDISPLAY_LIB_DIR=<folder containing SlimeDisplay.framework>`
- [ ] Send real encoded frames instead of the test file
- [ ] H.264 for Safari (issue #1), agree with the mac-core team:
  - [ ] Level 4.2 or higher
  - [ ] no B-frames
  - [ ] SPS/PPS with every keyframe
  - [ ] `level-asymmetry-allowed=1` in the SDP
- [ ] **Milestone:** one client, Full HD, 60 FPS

## Step 8: Connect with a QR code (both)

- [ ] Server: print a QR code with `https://<ip>:<port>/?token=...` at startup
- [ ] Client: read the token from the URL
- (Safari can't browse mDNS, so QR is how the iPad finds the server)

## Step 9: Match the iPad's resolution (both, issue #4)

- [ ] Client: send `screen.width × devicePixelRatio` (and height) when connecting
- [ ] Server: create the virtual display at that size instead of fixed 1920×1080

## Step 10: Make it solid (both)

- [ ] Proper pairing instead of one shared token
- [ ] Reconnect after iPad sleep / Wi-Fi drop
- [ ] Measure latency in the browser (issue #13)
- [ ] Later: touch and pen input (issue #7)
