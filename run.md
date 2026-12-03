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
