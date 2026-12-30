# SlimeDisplay Starter

Windows와 macOS에서 동일한 코드와 디자인(Option 6 Broadcast Instrument 스타일)으로 `slime-display-server`를 실행하는 소형 GUI 런처입니다.

## 기능
- **Port 입력** (기본값: `8080`)
- **Token(비밀번호) 입력** (기본값: `local-dev-token`, `SHOW/HIDE` 전환)
- **START / STOP**: 같은 폴더의 `slime-display-server`를 `SLIMEDISPLAY_HTTP_ADDR`, `SLIMEDISPLAY_TOKEN`과 함께 실행/종료
- **OPEN CONSOLE**: 실행 중인 관리 콘솔(`http://127.0.0.1:<port>/`)을 기본 브라우저로 열기

## 빌드 방법

### Windows
```powershell
cd SlimeDisplay-starter
cargo build --release
```
- `build.rs` embeds the UAC `requireAdministrator` manifest (for Windows VDD control) and the application icon (`Assets/images/logo.png` -> `icon.ico`).
- 생성된 `target\release\slime-display-starter.exe`를 `dist\windows\`(`slime-display-server.exe`, `SlimeDisplay-windows-core.dll`이 있는 폴더)에 두고 실행합니다.

### macOS
```bash
cd SlimeDisplay-starter
cargo build --release
```
- 생성된 `target/release/slime-display-starter`를 `slime-display-server`와 같은 폴더에 두고 실행합니다.
