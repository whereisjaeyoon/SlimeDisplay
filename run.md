# SlimeDisplay 실행 방법 (macOS)

Rust 서버와 브라우저 테스트 페이지를 각각 별도 터미널에서 실행합니다.

## 사전 준비

- Rust toolchain 설치
- SlimeDisplay macOS framework 빌드 완료
- 빌드된 framework 위치: `SlimeDisplay-mac-core/build/ServerFramework/SlimeDisplay_mac_core.framework`

## 1. macOS framework 빌드

소스 변경 후 또는 처음 실행할 때 저장소 최상위에서 빌드합니다.

```bash
cd /Users/Patron/Desktop/SlimeDisplay
xcodebuild \
  -project SlimeDisplay-mac-core/SlimeDisplay-mac-core.xcodeproj \
  -scheme SlimeDisplay-mac-core \
  -configuration Debug \
  -derivedDataPath SlimeDisplay-mac-core/build/ServerDerivedData \
  CONFIGURATION_BUILD_DIR=/Users/Patron/Desktop/SlimeDisplay/SlimeDisplay-mac-core/build/ServerFramework \
  build CODE_SIGNING_ALLOWED=NO
```

화면 캡처를 시작하려면 macOS **시스템 설정 → 개인정보 보호 및 보안 → 화면 및 시스템 오디오 녹음**에서 서버를 실행하는 앱(예: Terminal)에 권한을 허용해야 합니다. 권한을 변경한 후에는 서버를 다시 실행합니다.

## 2. Rust 서버 실행

터미널 1에서 저장소 최상위 기준으로 실행합니다.

```bash
cd /Users/Patron/Desktop/SlimeDisplay/SlimeDisplay-server

SLIMEDISPLAY_HTTP_ADDR=0.0.0.0:8080 \
SLIMEDISPLAY_TOKEN=local-dev-token \
SLIMEDISPLAY_LIB_DIR=../SlimeDisplay-mac-core/build/ServerFramework \
SLIMEDISPLAY_FRAMEWORK_NAME=SlimeDisplay_mac_core \
cargo run --features native
```

`0.0.0.0:8080`은 같은 네트워크의 다른 기기에서도 서버에 접근할 수 있도록 바인딩합니다. `local-dev-token`은 테스트용 토큰입니다.

### 렉 진단 로그 수집

프레임 단계별 시간을 수집할 때는 진단용으로 다음 명령을 사용합니다. 일반 실행 시에는 `RUST_LOG`와 `SLIMEDISPLAY_FRAME_TRACE`를 생략합니다.

```bash
cd /Users/Patron/Desktop/SlimeDisplay/SlimeDisplay-server

RUST_LOG=debug \
SLIMEDISPLAY_FRAME_TRACE=1 \
SLIMEDISPLAY_HTTP_ADDR=0.0.0.0:8080 \
SLIMEDISPLAY_TOKEN=local-dev-token \
SLIMEDISPLAY_LIB_DIR=../SlimeDisplay-mac-core/build/ServerFramework \
SLIMEDISPLAY_FRAMEWORK_NAME=SlimeDisplay_mac_core \
cargo run --features native
```

`SLIMEDISPLAY_FRAME_TRACE=1`은 macOS 네이티브 프레임 계측을 켭니다. Rust 로그는 `RUST_LOG=debug`로 활성화합니다. 서버 터미널(필요하면 macOS Console 앱)에서 다음 로그를 확인합니다.

- `stage=capture`: `capture_timestamp_100ns`, 캡처 완료 시각, 프레임 간격
- `stage=encoder`: 같은 PTS의 VideoToolbox 인코딩 시작·완료 시각, 인코딩 시간, 제출 시 in-flight 프레임 수 및 제출 드롭 수
- `WebRTC frame forwarding metrics`: 인코더 콜백 후 WebRTC 트랙 전달 지연, 프레임 도착 간격, `track_write_ms`, Rust ingest 큐 깊이 및 드롭 수

각 로그의 `capture_timestamp_100ns`는 캡처 세션 기준 PTS이며, 단계별 로그를 서로 연결하는 키입니다. `_unix_ms` 시각은 캡처·인코더·Rust 로그 사이의 시간 차이를 비교하는 데 사용할 수 있습니다. `track_write_ms`는 서버 내부에서 WebRTC 트랙으로 넘기는 시간이지, 실제 네트워크 전송 시간은 아닙니다.

## 3. 브라우저 테스트 페이지 실행

터미널 2에서 실행합니다.

```bash
cd /Users/Patron/Desktop/SlimeDisplay/SlimeDisplay-client/web-test
python3 -m http.server 3000 --bind 0.0.0.0
```

## 4. 브라우저에서 연결

같은 컴퓨터의 브라우저에서 [http://localhost:3000](http://localhost:3000)을 엽니다.

테스트 페이지에서 다음을 입력합니다.

| 항목 | 값 |
|---|---|
| 서버 주소 | `http://localhost:8080` |
| 관리 토큰 | `local-dev-token` |

순서대로 **서버 확인**, **생성**, **스트림 시작**, **WebRTC 연결**을 누릅니다.

### 다른 기기에서 접속

서버 컴퓨터에서 LAN IP를 확인합니다.

```bash
ipconfig getifaddr en0
```

브라우저 테스트 페이지는 페이지를 호스팅하는 컴퓨터의 IP로 엽니다.

```text
http://<페이지 호스트 IP>:3000
```

테스트 페이지의 서버 주소에는 Rust 서버 컴퓨터의 IP를 입력합니다.

```text
http://<Rust 서버 IP>:8080
```

두 기기가 같은 네트워크에 있어야 하며, 방화벽에서 TCP 포트 `3000`과 `8080` 접근을 허용해야 합니다.

### 브라우저 수신 통계 확인

Chrome에서는 `chrome://webrtc-internals`, Edge에서는 `edge://webrtc-internals`를 열어 수신 비디오의 jitter, jitter buffer delay, packet loss, decoded FPS 및 dropped frames를 확인합니다. 서버 로그의 PTS·단계별 시각과 함께 비교하면 서버 내부 지연과 네트워크/브라우저 수신 지연을 구분하는 데 도움이 됩니다.

진단 로그는 프레임마다 출력되어 로그량과 실행 부하가 늘 수 있으므로, 문제 재현 시간 동안만 활성화합니다.

## 종료

각 터미널에서 `Ctrl+C`를 눌러 해당 서버를 종료합니다.

## API/UI만 확인하는 모의 서버

실제 네이티브 디스플레이 스트리밍 없이 HTTP API와 UI만 확인할 때는 서버 명령에서 `--features native`와 네이티브 라이브러리 환경 변수를 제외합니다.

```bash
cd /Users/Patron/Desktop/SlimeDisplay/SlimeDisplay-server
SLIMEDISPLAY_HTTP_ADDR=0.0.0.0:8080 \
SLIMEDISPLAY_TOKEN=local-dev-token \
cargo run
```

모의 서버는 실제 화면 캡처 및 영상 스트리밍 테스트에는 사용할 수 없습니다.
