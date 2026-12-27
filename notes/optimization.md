# SlimeDisplay 성능 개선 및 지연 진단 현황

## 목적

이 문서는 SlimeDisplay의 macOS/Windows 네이티브 코어, 공통 Rust 서버, 브라우저 테스트 클라이언트에 적용된 지연 완화 및 진단 변경을 정리합니다. 화면 변화가 많거나 수신 FPS가 높을 때 지연이 생기는 현상을 조사하는 데 초점을 둡니다.

데이터 흐름:

```text
화면 캡처 → H.264 인코딩 → 네이티브/Rust 프레임 큐 → WebRTC 트랙 → 네트워크
→ 브라우저 jitter buffer → 디코딩/렌더링
```

## 적용된 개선

### 1. 캡처·인코딩·송신 단계 계측

`SLIMEDISPLAY_FRAME_TRACE=1`로 네이티브 프레임 계측을 켤 수 있습니다. Rust의 프레임별 디버그 로그는 `RUST_LOG=debug`가 필요합니다. 실행 방법과 로그 해석은 [run.md](./run.md)를 참고하세요.

#### macOS 코어

- [ScreenCaptureManager.swift](./SlimeDisplay-mac-core/SlimeDisplay-mac-core/Capture/ScreenCaptureManager.swift)는 요청 FPS와 ScreenCaptureKit 큐 설정, 캡처 PTS 간격, 콜백 진입 간격·실행 시간을 기록합니다.
- ScreenCaptureKit 콜백의 프레임 상태도 기록해 `.complete`와 화면 변화가 없어 새 프레임이 없는 상태를 구분할 수 있습니다.
- [VideoEncoder.swift](./SlimeDisplay-mac-core/SlimeDisplay-mac-core/Encoder/VideoEncoder.swift)는 인코더 제출 시간, PTS별 인코딩 시간, 제출 시 in-flight 프레임 수 및 제출 실패 수를 기록합니다.
- `capture_stream_queue_depth=3`은 설정된 큐 용량이며 현재 점유량이나 큐 대기 시간을 뜻하지 않습니다.

#### Windows 코어

- [CaptureManager.cpp](./SlimeDisplay-windows-core/SlimeDisplay-windows-core/capture/CaptureManager.cpp)는 캡처 설정, 캡처 작업 시간·프레임 간격, 캡처 콜백 진입 간격·실행 시간을 기록합니다.
- [EncoderManager.cpp](./SlimeDisplay-windows-core/SlimeDisplay-windows-core/encoder/EncoderManager.cpp)는 Media Foundation 인코더 입력 큐 대기, 입력 준비, 인코딩 시간, 큐 깊이·드롭 수와 `ProcessInput` 제출 상태를 기록합니다.
- Windows 캡처는 변경이 없는 프레임을 생략할 수 있으므로 macOS의 ScreenCaptureKit 상태 로그와 행 단위로 동일한 의미를 갖지는 않습니다.

#### 공통 Rust 서버

- [peer_connection.rs](./SlimeDisplay-server/src/webrtc/peer_connection.rs)의 `WebRTC frame forwarding metrics`에는 캡처 PTS, 콜백 간격, 콜백부터 송신까지의 시간, `track_write_ms`, ingest 큐 깊이·드롭 수, `encoded_frame_bytes`가 포함됩니다.
- `track_write_ms`는 서버 내부 WebRTC 트랙 쓰기 시간입니다. 실제 네트워크 전송 시간으로 해석하면 안 됩니다.
- `encoded_frame_bytes`와 브라우저 수신 bitrate를 함께 보면 화면 변화량에 따른 인코딩 데이터량과 수신 전송량의 변화를 비교할 수 있습니다.

### 2. PTS 기반 WebRTC 샘플 간격

- C ABI의 `presentation_time` 단위를 100ns로 명시했습니다.
- Rust 서버는 WebRTC 샘플 간격을 콜백 도착 시각 대신 연속 프레임의 native PTS 차이에서 계산합니다.
- PTS가 증가하지 않는 경우에는 약 16.667ms 기본 간격을 사용합니다. 첫 프레임은 타임스탬프를 올리지 않습니다.
- **타임스탬프 한 프레임 밀림 수정:** `webrtc-rs`(`rtp` 0.11.0)는 패킷에 타임스탬프를 먼저 기록한 뒤 샘플 `duration`만큼 올립니다. 이전에는 각 프레임에 한 프레임 전의 간격이 반영됐습니다. 이제 빈 샘플(패킷 없음)로 타임스탬프를 먼저 올리고 실제 프레임은 `duration` 0으로 보냅니다.
- 간격의 최대 1초 제한을 제거했습니다. 화면이 오래 멈춘 뒤에도 RTP 시각이 실제 캡처 시각을 따라갑니다.
- 간격은 절대 PTS를 RTP tick(90kHz)으로 변환한 차이로 계산해 반올림 오차가 누적되지 않게 했습니다.
- RTP tick 변환, 반올림 오차 누적, 비증가 PTS에 대한 Rust 단위 테스트가 있습니다.

### 3. 큐 과부하 시 낮은 지연과 H.264 복구

- 네이티브 인코더 콜백은 동기적으로 네트워크 송신을 기다리지 않고 bounded Rust ingest 큐에 프레임을 전달합니다.
- 기본 프레임 큐 용량은 `SLIMEDISPLAY_FRAME_QUEUE`로 설정하며 기본값은 8입니다.
- ingest 큐가 가득 차면 새 프레임을 버리고, 이후 델타 프레임은 다음 키프레임이 올 때까지 건너뜁니다. H.264 참조 체인이 손상된 상태로 계속 전송되는 것을 방지합니다.
- 느린 구독자는 broadcast 큐에서 뒤처지면 다음 키프레임까지 기다립니다. 새 구독자는 캐시된 키프레임부터 시작합니다.
- Windows 인코더 입력 큐는 최대 3프레임이며 과부하 시 오래된 입력 프레임을 버립니다. macOS ScreenCaptureKit 큐 깊이는 3으로 설정됩니다.
- macOS VideoToolbox와 Windows Media Foundation에 최대 키프레임 간격을 요청합니다. 간격은 요청 FPS의 약 2배 프레임이며, 지원되지 않는 경우 로그를 남깁니다.
- 키프레임 요청 API/RTCP PLI 처리는 아직 없어, 과부하 후 복구 시점은 인코더의 다음 키프레임에 의존합니다.

### 4. 인코더 저지연 설정

- macOS VideoToolbox는 실시간 인코딩, 프레임 재정렬 비활성화, Constrained Baseline 프로파일, 요청 FPS 설정을 사용합니다.
- Windows Media Foundation 경로는 하드웨어 인코더를 우선 탐색하고, 저지연 모드·B-frame 0·LowDelayVBR 설정을 요청합니다. 출력 미디어 타입의 평균 비트레이트는 6 Mbps로 설정되어 있습니다.
- macOS는 다음 설정을 추가로 요청합니다([VideoEncoder.swift](./SlimeDisplay-mac-core/SlimeDisplay-mac-core/Encoder/VideoEncoder.swift)).

| 설정 | 값 | 목적 |
|---|---|---|
| 저지연 rate control | 사용(세션 생성 실패 시 기존 방식) | 인코더 지연 감소 |
| `AverageBitRate` | 10 Mbps | 전송량 제한 |
| `DataRateLimits` | 1초당 15 Mbit | 순간적인 데이터 폭증 억제 |
| `MaxFrameDelayCount` | 0 | 인코더가 프레임을 보류하지 않도록 요청 |

- 속성 설정이 거부되면 `VideoToolbox`로 시작하는 로그가 남습니다. 요청한 값이 모두 적용됐는지는 이 로그로 확인해야 합니다.
- 인코더별 설정은 플랫폼 API와 지원 여부에 따라 차이가 있습니다.

### 5. 브라우저 저지연 설정 및 수신 통계

[web-test](./SlimeDisplay-client/web-test/index.html)는 지원 브라우저에서 `RTCRtpReceiver.jitterBufferTarget`을 `0`, `50`, `100 ms`로 설정할 수 있습니다. 기본값은 `0 ms`입니다.

- 이 값은 브라우저에 요청하는 목표이지 강제 상한이나 지연 프레임 즉시 폐기 명령이 아닙니다. 브라우저가 지원하지 않으면 기본 동작을 사용합니다.
- 목표 지연을 낮추면 체감 지연이 줄 수 있지만, 네트워크 지터가 큰 환경에서는 프레임 드롭이나 끊김이 늘 수 있습니다.
- [app.js](./SlimeDisplay-client/web-test/app.js)는 수신 FPS, 최근 약 1초의 평균 jitter buffer delay, 세션 평균 target/minimum delay, 네트워크 jitter, 수신 bitrate, 패킷 손실, 디코드/드롭 프레임 및 freeze 수를 표시합니다.
- 통계는 원인 구분을 위한 브라우저 테스트 클라이언트 기능입니다. 브라우저 내부 버퍼를 직접 비우거나 임의의 H.264 프레임을 안전하게 제거하지는 않습니다.

## 화면 변화가 많을 때의 진단 순서

같은 해상도, 요청 FPS, 네트워크 조건에서 정적인 화면과 지속적으로 바뀌는 화면을 비교합니다. 렉이 시작되기 전후의 값을 함께 봅니다.

| 관측 변화 | 우선 확인할 구간 |
|---|---|
| 캡처 간격이 불규칙해지거나 캡처 작업 시간이 증가 | 화면 캡처/스케줄링 |
| `encode_ms`, encoder queue wait 또는 encoder drop이 증가 | 인코더 처리량 |
| `ingest_queue_depth`/`ingest_queue_drops`가 증가 | native callback에서 Rust로 넘어오는 큐 |
| `encoded_frame_bytes`와 브라우저 수신 bitrate가 증가하고 jitter buffer delay도 증가 | 전송량, 네트워크 대기열, 브라우저 수신 버퍼 |
| jitter buffer delay는 낮지만 `framesDropped`나 `freezeCount`가 증가 | 브라우저 디코딩/렌더링 또는 너무 낮은 버퍼 목표 |
| `track_write_ms`만 증가 | 서버 내부 트랙 쓰기 경로를 추가 확인하되 네트워크 지연으로 단정하지 않음 |

브라우저 수신 통계는 `chrome://webrtc-internals` 또는 `edge://webrtc-internals`의 inbound-rtp 통계와 대조할 수 있습니다. FPS만으로는 병목을 판단할 수 없으며 프레임 크기, 수신 bitrate, 패킷 손실, 버퍼 지연 및 서버 큐 지표를 함께 비교해야 합니다.

## 아직 적용되지 않은 항목과 한계

- 적응형 비트레이트·FPS·해상도 조절은 구현되지 않았습니다. RTCP NACK 협상은 패킷 재전송에 도움을 줄 수 있지만 혼잡 제어나 비트레이트 적응 그 자체는 아닙니다.
- RTCP PLI/FIR을 받아 인코더에 즉시 키프레임을 요청하는 경로는 없습니다.
- 브라우저의 jitter buffer 목표는 힌트이므로 네트워크나 서버 송신 큐에 이미 쌓인 데이터를 제거하지 않습니다.
- 비트레이트는 macOS 평균 10 Mbps, Windows 6 Mbps로 고정되어 있습니다. 화면 변화량이 큰 세션에서 적절한 품질/대역폭 균형은 실제 측정으로 정해야 합니다.
- 서버 통계만으로 브라우저가 실제 프레임을 화면에 표시한 시각을 직접 알 수는 없습니다. 클라이언트 통계 및 동일 세션의 로그가 필요합니다.

- macOS 캡처 포맷은 아직 `32BGRA`입니다. NV12 전환은 검토 대상입니다.

## 검증 현황

- Rust 서버 테스트: RTP 타임스탬프 수정 후 Windows에서 `cargo test` 통과(mock 백엔드).
- Rust native feature 타입 검사: 통과.
- Windows core Debug x64 빌드: 성공, 경고 0개.
- macOS 저지연 인코더 설정: 사용자 체감상 지연이 조금 줄었습니다. 수치로 측정하지는 않았습니다.
- RTP 타임스탬프 수정: 실제 기기에서의 지연 변화는 아직 확인하지 않았습니다.
- 정적 화면과 고변화 화면의 동일 조건 실측, 브라우저/서버 로그를 결합한 종단 간 지연 비교는 아직 필요합니다. 현재 적용 내용만으로 실제 사용자 환경에서의 성능 향상을 보장하지 않습니다.
