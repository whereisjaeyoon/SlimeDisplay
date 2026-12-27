# SlimeDisplay 실행 방법 (macOS / Windows)

Rust 서버와 브라우저 테스트 페이지를 각각 별도 터미널에서 실행합니다.

## 사전 준비

### macOS
- Rust toolchain 설치
- SlimeDisplay macOS framework 빌드 완료
- 빌드된 framework 위치: `SlimeDisplay-mac-core/build/ServerFramework/SlimeDisplay_mac_core.framework`

### Windows
- Rust toolchain 및 Visual Studio C++ 빌드 도구(MSVC) 설치
- Virtual Display Driver(VDD) 설치 및 `vdd_settings.xml`에 사용할 해상도/FPS 모드 등록
- `SlimeDisplay-windows-core` (`Release | x64`) 빌드 완료
- 빌드된 파일 위치: `SlimeDisplay-windows-core/x64/Release/SlimeDisplay-windows-core.dll`, `.lib`

## 1. 네이티브 코어 빌드

### macOS (framework 빌드)

소스 변경 후 또는 처음 실행할 때 저장소 최상위에서 빌드합니다.

```bash
cd /SlimeDisplay
xcodebuild \
  -project SlimeDisplay-mac-core/SlimeDisplay-mac-core.xcodeproj \
  -scheme SlimeDisplay-mac-core \
  -configuration Debug \
  -derivedDataPath SlimeDisplay-mac-core/build/ServerDerivedData \
  CONFIGURATION_BUILD_DIR=/Users/Patron/Desktop/SlimeDisplay/SlimeDisplay-mac-core/build/ServerFramework \
  build CODE_SIGNING_ALLOWED=NO
```

화면 캡처를 시작하려면 macOS **시스템 설정 → 개인정보 보호 및 보안 → 화면 및 시스템 오디오 녹음**에서 서버를 실행하는 앱(예: Terminal)에 권한을 허용해야 합니다. 권한을 변경한 후에는 서버를 다시 실행합니다.

### Windows (DLL / LIB 빌드 및 준비)

`SlimeDisplay-windows-core\SlimeDisplay.sln`을 Visual Studio 또는 MSBuild로 `Release | x64` 빌드합니다.

```powershell
& "C:\Program Files\Microsoft Visual Studio\18\Community\MSBuild\Current\Bin\MSBuild.exe" SlimeDisplay-windows-core\SlimeDisplay.sln /p:Configuration=Release /p:Platform=x64 /m
```

`SlimeDisplay-server/build.rs`는 `SlimeDisplay.lib` / `SlimeDisplay.dll` 이름을 링크하므로, 빌드 출력 폴더에 복사해 둡니다.

```powershell
Copy-Item SlimeDisplay-windows-core\x64\Release\SlimeDisplay-windows-core.lib SlimeDisplay-windows-core\x64\Release\SlimeDisplay.lib -Force
Copy-Item SlimeDisplay-windows-core\x64\Release\SlimeDisplay-windows-core.dll SlimeDisplay-windows-core\x64\Release\SlimeDisplay.dll -Force
```

## 2. Rust 서버 실행

### macOS

터미널 1에서 저장소 최상위 기준으로 실행합니다.

```bash
cd /SlimeDisplay/SlimeDisplay-server

SLIMEDISPLAY_HTTP_ADDR=0.0.0.0:8080 \
SLIMEDISPLAY_TOKEN=local-dev-token \
SLIMEDISPLAY_LIB_DIR=../SlimeDisplay-mac-core/build/ServerFramework \
SLIMEDISPLAY_FRAMEWORK_NAME=SlimeDisplay_mac_core \
cargo run --features native
```

`0.0.0.0:8080`은 같은 네트워크의 다른 기기에서도 서버에 접근할 수 있도록 바인딩합니다. `local-dev-token`은 테스트용 토큰입니다.

### Windows (PowerShell)

터미널 1에서 저장소 최상위 기준으로 실행합니다. 런타임에 `SlimeDisplay.dll`을 찾을 수 있도록 `PATH`에도 빌드 폴더를 추가합니다.

```powershell
cd SlimeDisplay-server

$env:SLIMEDISPLAY_HTTP_ADDR = "0.0.0.0:8080"
$env:SLIMEDISPLAY_TOKEN = "local-dev-token"
$env:SLIMEDISPLAY_LIB_DIR = "$PWD\..\SlimeDisplay-windows-core\x64\Release"
$env:PATH = "$PWD\..\SlimeDisplay-windows-core\x64\Release;$env:PATH"
cargo run --features native
```

### 렉 진단 로그 수집

프레임 단계별 시간을 수집할 때는 진단용으로 다음 명령을 사용합니다. 일반 실행 시에는 `RUST_LOG`와 `SLIMEDISPLAY_FRAME_TRACE`를 생략합니다.

macOS:

```bash
cd /SlimeDisplay/SlimeDisplay-server

RUST_LOG=debug \
SLIMEDISPLAY_FRAME_TRACE=1 \
SLIMEDISPLAY_HTTP_ADDR=0.0.0.0:8080 \
SLIMEDISPLAY_TOKEN=local-dev-token \
SLIMEDISPLAY_LIB_DIR=../SlimeDisplay-mac-core/build/ServerFramework \
SLIMEDISPLAY_FRAMEWORK_NAME=SlimeDisplay_mac_core \
cargo run --features native
```

Windows (PowerShell):

```powershell
cd SlimeDisplay-server

$env:RUST_LOG = "debug"
$env:SLIMEDISPLAY_FRAME_TRACE = "1"
$env:SLIMEDISPLAY_HTTP_ADDR = "0.0.0.0:8080"
$env:SLIMEDISPLAY_TOKEN = "local-dev-token"
$env:SLIMEDISPLAY_LIB_DIR = "$PWD\..\SlimeDisplay-windows-core\x64\Release"
$env:PATH = "$PWD\..\SlimeDisplay-windows-core\x64\Release;$env:PATH"
cargo run --features native
```

`SLIMEDISPLAY_FRAME_TRACE=1`은 macOS 네이티브 프레임 계측을 켭니다. Rust 로그는 `RUST_LOG=debug`로 활성화합니다. 서버 터미널(필요하면 macOS Console 앱)에서 다음 로그를 확인합니다.

- `stage=capture`: `capture_timestamp_100ns`, 캡처 완료 시각, 프레임 간격
- `stage=encoder`: 같은 PTS의 VideoToolbox 인코딩 시작·완료 시각, 인코딩 시간, 제출 시 in-flight 프레임 수 및 제출 드롭 수
- `WebRTC frame forwarding metrics`: 인코더 콜백 후 WebRTC 트랙 전달 지연, 프레임 도착 간격, `track_write_ms`, Rust ingest 큐 깊이 및 드롭 수

각 로그의 `capture_timestamp_100ns`는 캡처 세션 기준 PTS이며, 단계별 로그를 서로 연결하는 키입니다. `_unix_ms` 시각은 캡처·인코더·Rust 로그 사이의 시간 차이를 비교하는 데 사용할 수 있습니다. `track_write_ms`는 서버 내부에서 WebRTC 트랙으로 넘기는 시간이지, 실제 네트워크 전송 시간은 아닙니다.

## 3. 브라우저 테스트 페이지 실행

터미널 2에서 실행합니다.

macOS:

```bash
cd /SlimeDisplay/SlimeDisplay-client/web-test
python3 -m http.server 3000 --bind 0.0.0.0
```

Windows (PowerShell):

```powershell
cd SlimeDisplay-client\web-test
python -m http.server 3000 --bind 0.0.0.0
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

macOS:

```bash
ipconfig getifaddr en0
```

Windows (PowerShell):

```powershell
ipconfig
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

web-test 페이지의 **브라우저 지터 버퍼 목표**는 지원 브라우저에서 수신 버퍼 지연 목표를 설정합니다. `0 ms`는 가장 낮은 지연을 요청하며, 네트워크 지터가 큰 환경에서는 프레임 손실이나 끊김이 늘 수 있습니다. 지원되지 않는 브라우저는 기본 버퍼 동작을 유지합니다. 이 설정은 브라우저에 대한 힌트이며, 지연된 프레임을 항상 즉시 버리도록 강제하지는 않습니다.

미리보기 하단의 통계에서 최근 1초 평균 jitter buffer delay와 수신 bitrate, jitter buffer target/minimum delay, jitter, packet loss, decoded/dropped frames 및 freezes를 확인합니다. jitter buffer delay가 커지면서 영상이 계속 늦게 보이면 수신 버퍼 누적 가능성이 있습니다. dropped frames가 늘고 버퍼 지연은 낮다면 브라우저가 늦은 프레임을 버리고 있을 가능성이 있습니다. Chrome에서는 `chrome://webrtc-internals`, Edge에서는 `edge://webrtc-internals`의 inbound-rtp 통계와 대조합니다. 서버의 `encoded_frame_bytes`, 인코딩 시간, 큐 깊이/드롭 및 PTS와 함께 보면 화면 변화량에 따른 인코더 부하와 전송량 증가를 구분하는 데 도움이 됩니다.

재현 시 같은 해상도와 FPS에서 정적인 화면과 지속적으로 바뀌는 화면을 각각 측정합니다. 서버 인코더 시간이나 큐 드롭이 먼저 증가하면 캡처/인코딩 경로를, 브라우저 수신 bitrate와 jitter buffer delay가 함께 커지면 네트워크 전송량/수신 버퍼를 우선 확인합니다. bitrate 하나만으로 병목을 단정하지 말고, packet loss와 dropped frames도 같이 비교합니다.

진단 로그는 프레임마다 출력되어 로그량과 실행 부하가 늘 수 있으므로, 문제 재현 시간 동안만 활성화합니다.

### ChatGPT에 로그 분석 요청하기

다음 필드로 각 구간의 지연을 해석합니다.

- `capture_timestamp_100ns`: 캡처 세션 기준 PTS입니다. 캡처, 인코더, Rust 로그의 같은 프레임을 연결할 때 사용합니다.
- `*_unix_ms`: 같은 컴퓨터의 캡처·인코더·Rust 시각을 비교합니다. 시스템 시계가 조정되면 차이가 왜곡될 수 있습니다.
- `*_monotonic_ms`: 단조 시계입니다. 해당 프로세스 안에서 시간 차이를 계산할 때 사용하며, 서로 다른 프로세스의 기준 시각끼리는 직접 빼지 않습니다.
- `capture_interval_ms`: 연속 캡처 프레임의 간격입니다. 요청 FPS가 60이면 이상적인 간격은 약 16.7ms입니다.
- `callback_interval_ms`: 인코더 콜백 도착 시각 사이의 간격입니다. 캡처 PTS 간격이나 네트워크 지연과 같은 값이 아니므로, 큰 값은 동일 프레임의 캡처·인코더 로그 및 앞뒤 프레임과 함께 비교합니다.
- `capture_stream_queue_depth=3`: ScreenCaptureKit에 설정한 큐 용량입니다. 현재 점유량이나 큐에서 프레임이 대기한 시간은 아니므로, 이 값만으로 backpressure나 드롭이 없다고 결론 내릴 수 없습니다.
- `encode_ms`: VideoToolbox에 프레임을 제출한 때부터 인코딩 결과 콜백까지의 시간입니다. GPU의 순수 연산 시간만을 뜻하지 않으며 내부 대기·스케줄링이 포함될 수 있습니다.
- `encoder_inflight_at_submit`: 제출 시 결과 콜백을 기다리는 프레임 수입니다. VideoToolbox의 내부 하드웨어 큐 깊이를 직접 나타내지는 않습니다.
- `callback_to_send_ms`: Rust가 네이티브 인코더의 콜백을 받은 뒤 WebRTC 트랙에 프레임을 넘기기 직전까지의 시간입니다.
- `track_write_ms`: 서버 내부 `write_sample` 호출 시간입니다. 실제 네트워크 패킷 전송 시간은 아닙니다.
- `ingest_queue_depth`, `ingest_queue_drops`, `encoder_submission_drops`: 각각 Rust 입력 큐의 깊이/드롭 수와 VideoToolbox 제출 실패 수입니다. `subscriber fell behind` 경고도 구독자 쪽 프레임 누락을 나타냅니다.

아래 프롬프트에 실제 로그와 브라우저 통계를 붙여 ChatGPT에 전달합니다. 토큰, 비밀번호 등 비밀값은 공유하지 않습니다.

```text
SlimeDisplay WebRTC 영상 끊김을 조사하고 있습니다. 아래 서버 로그와 브라우저 수신 통계를 바탕으로 병목 구간을 분석해 주세요.

데이터 흐름:
화면 캡처 → 네이티브 H.264 인코딩 → Rust 프레임 큐 → WebRTC 트랙 → 네트워크 → 브라우저 jitter buffer → H.264 디코딩/렌더링

로그 해석 기준:
- capture_timestamp_100ns는 캡처 세션 기준 PTS이며, 동일 PTS를 가진 행은 같은 프레임입니다.
- *_unix_ms는 같은 컴퓨터의 단계별 시각 비교에 사용합니다.
- *_monotonic_ms는 각 프로세스 내부 경과 시간 계산용이며, 프로세스 간 값을 직접 빼지 마세요.
- capture_stream_queue_depth=3은 ScreenCaptureKit 설정 용량이지 실제 점유량이 아닙니다.
- track_write_ms는 서버 내부 WebRTC 트랙 전달 시간이지 네트워크 전송 시간이 아닙니다.
- macOS의 encoder_inflight_at_submit은 VideoToolbox 내부 큐 깊이와 동일하지 않습니다.
- 통계가 없는 구간은 추측하지 말고, 추가로 필요한 측정값을 밝혀 주세요.

현재 테스트 환경은 macOS 서버입니다. 아래 관측은 제공된 로그 발췌에 한정하며, 이전 실행의 측정값과 섞지 않습니다.

현재 macOS 서버 로그의 관측 결과:
- 발췌에 보이는 연속 캡처 간격과 PTS 차이는 약 33.333 ms(약 30 FPS)입니다. 이 구간에는 550 ms 캡처 공백이 보이지 않습니다. 요청 FPS가 60이었다면 실제 관측 cadence와 설정 차이를 확인해야 합니다.
- 첫 Rust forwarding 행의 `callback_interval_ms`는 약 448.089 ms이고, 다음은 약 41.970 ms, 이후 행은 대체로 약 31–34 ms입니다. 448 ms는 인코더 콜백 도착 간격이며, 그 자체로 캡처 공백을 입증하지 않습니다.
- 로그 발췌는 인코더 행 중간에서 시작하며 448 ms 측정값보다 앞선 프레임의 PTS와 캡처/인코더 기록이 없습니다. 따라서 해당 지연이 캡처, 인코더 콜백, 또는 그 이전 구간 중 어디서 발생했는지 아직 특정할 수 없습니다.
- 보이는 인코더 샘플은 약 10개이며 `encode_ms` 평균은 약 7.3 ms, 최대는 약 11.175 ms입니다. 인코더 제출 드롭은 없고 in-flight 값은 0입니다.
- `callback_to_send_ms`는 약 0.04–0.16 ms, `ingest_queue_depth`와 `ingest_queue_drops`는 0입니다. `track_write_ms`는 약 1.45–17.08 ms로 변동하지만 네트워크 전송 시간은 아닙니다.
- `capture_stream_queue_depth=3`은 설정된 용량이지 실제 점유량이나 프레임 드롭 측정값이 아닙니다.
- 같은 macOS 서버 세션에서 수집한 브라우저 통계가 제공되지 않아 네트워크, jitter buffer 및 렌더링 지연은 판단할 수 없습니다. 과거 Windows 브라우저 측정값은 별도 실행이므로 이 분석에 합치지 않습니다.

다음 조사 우선순위:
1. 448 ms 간격 직전과 직후의 캡처·인코더·Rust 행을 연속 수집하고, 같은 프레임의 PTS로 비교해 공백이 처음 나타나는 단계를 찾습니다.
2. 요청 FPS를 확인하고 실제 캡처 cadence(현재 발췌에서는 약 30 FPS)와 비교합니다.
3. 같은 macOS 서버 스트리밍 세션의 브라우저 WebRTC 수신 통계를 수집해 서버 전달 이후의 지연을 확인합니다.

현재 로그만으로 캡처가 원인이라고 단정하지 마세요. 특히 이전에 관측한 약 550 ms 캡처 공백이 이번 발췌와 같은 세션의 것인지 확인되지 않았다면 별개의 관측으로 취급합니다.

요청:
1. `callback_interval_ms` 약 448 ms가 나타난 프레임의 직전·직후 PTS를 비교하고, 지연이 처음 나타나는 파이프라인 단계를 찾아 주세요.
2. 캡처 간격 약 33.333 ms가 요청 FPS와 일치하는지 판단해 주세요. 60 FPS가 요청됐다면 실제 캡처가 약 30 FPS인 이유를 확인하기 위한 추가 측정값을 제안해 주세요.
3. 관측된 사실과 가설을 구분해 캡처, 인코더, Rust 전달 각 구간을 분석해 주세요. `track_write_ms`를 네트워크 전송 시간으로 해석하지 마세요.
4. 같은 macOS 서버 세션의 브라우저 통계가 주어지지 않았다면 네트워크나 렌더링 원인을 단정하지 말고, 다음 재현에서 필요한 지표를 제안해 주세요.

실행 환경:
서버 OS: macOS
클라이언트 OS/브라우저:
해상도:
요청 FPS:
네트워크 연결 방식:
```

## 종료

각 터미널에서 `Ctrl+C`를 눌러 해당 서버를 종료합니다.

## API/UI만 확인하는 모의 서버

실제 네이티브 디스플레이 스트리밍 없이 HTTP API와 UI만 확인할 때는 서버 명령에서 `--features native`와 네이티브 라이브러리 환경 변수를 제외합니다.

macOS:

```bash
cd /Users/Patron/Desktop/SlimeDisplay/SlimeDisplay-server
SLIMEDISPLAY_HTTP_ADDR=0.0.0.0:8080 \
SLIMEDISPLAY_TOKEN=local-dev-token \
cargo run
```

Windows (PowerShell):

```powershell
cd SlimeDisplay-server
$env:SLIMEDISPLAY_HTTP_ADDR = "0.0.0.0:8080"
$env:SLIMEDISPLAY_TOKEN = "local-dev-token"
cargo run
```

모의 서버는 실제 화면 캡처 및 영상 스트리밍 테스트에는 사용할 수 없습니다.
