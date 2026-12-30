# SlimeDisplay 배포 및 인스톨러 가이드

GitHub Releases 기반 배포를 기준으로 Windows 및 macOS 패키징 전략과 런타임 요구 사항을 정리한 문서입니다.

---

## 1. 배포 전략 요약

현재 구조에서는 **1단계 Portable ZIP 배포**로 시작하고, 비개발자 대상 설치 편의성이 필요해지는 시점에 **2단계 인스톨러(Inno Setup / WiX)** 를 추가하는 것을 권장합니다.

| 단계 | 방식 | 장점 | 적용 시점 |
|---|---|---|---|
| **1단계 (권장 시작점)** | Portable ZIP (`GitHub Releases`) | 코드 서명 부담이 적고 패키징/디버깅이 단순함 | 초기 테스트 및 개발자/얼리어답터 배포 |
| **2단계** | Windows 인스톨러 (Inno Setup `.exe` / WiX `.msi`) | VDD·VC++ 런타임·방화벽·관리자 바로가기 원클릭 설치 | 일반 사용자 대상 정식 배포 |

---

## 2. Windows 배포 시 필요한 파일 및 런타임

### 2.1 실행 파일과 함께 포함할 프로젝트 파일 (`--features native` Release 빌드)

```text
SlimeDisplay-windows-x64/
├── slime-display-server.exe        # cargo build --release --features native
├── SlimeDisplay-windows-core.dll   # Release | x64 빌드 산출물
├── run.ps1 (또는 run.bat)           # 실행 스크립트 (관리자 권한 안내 및 기본 환경변수)
└── vdd_settings.xml                # 권장 해상도/주사율 프리셋 예시
```

- `slime-display-server.exe`는 정적 관리 콘솔(`frontend/test.html`)을 내장하고 있으며, 런타임에는 **`SlimeDisplay-windows-core.dll`** 1개만 같은 폴더(또는 `PATH`)에 있으면 동작합니다.
- `SlimeDisplay.lib`는 빌드 링크 시에만 필요하므로 배포 패키지에 포함하지 않습니다.
- `Debug` 빌드된 `SlimeDisplay-windows-core.dll`은 재배포가 불가한 디버그 CRT(`VCRUNTIME140D.dll` 등)에 의존하므로 배포에는 반드시 **`Release | x64`** 빌드를 사용합니다.

### 2.2 대상 PC 선행 요구 사항 (또는 인스톨러 자동 설치 항목)

1. **Virtual Display Driver (VDD)**
   - Windows에서 가상 모니터를 노출하는 커널/PnP 드라이버 (`Root\MttVDD`).
   - `SlimeDisplay-windows-vdd-manager`가 관리자 권한으로 이 장치의 활성화/비활성화를 제어합니다.
2. **Microsoft Visual C++ Redistributable (x64)**
   - `SlimeDisplay-windows-core.dll`(`/MD`)과 `slime-display-server.exe`가 동적 CRT에 의존하므로 `VCRUNTIME140.dll`, `VCRUNTIME140_1.dll`, `MSVCP140.dll`이 필요합니다.
   - *(옵션)* `SlimeDisplay-windows-core`를 `/MT`(정적 CRT 링크)로 전환하면 VC++ Redistributable 의존성을 줄일 수 있습니다.
3. **Windows 기본 시스템 DLL (OS 내장)**
   - `d3d11.dll`, `dxgi.dll`: DXGI Desktop Duplication 캡처 및 D3D11 Video Processor (BGRA → NV12)
   - `MFPlat.DLL`, `ole32.dll`: Media Foundation H.264 인코딩 및 COM 초기화
   - `USER32.dll`, `GDI32.dll`: 디스플레이 열거·해상도 전환 및 GDI 폴백 캡처
   - `setupapi.dll`, `cfgmgr32.dll`: VDD PnP 장치 상태 조회 및 활성화/비활성화
   - `ws2_32.dll`, `IPHLPAPI.DLL`, `bcrypt.dll`: HTTP/WebSocket/WebRTC 네트워크 및 암호화

---

## 3. macOS 배포 구성

- **아티팩트 (`SlimeDisplay-macos-arm64.tar.gz`)**
  - `slime-display-server` (`cargo build --release --features native`)
  - `SlimeDisplay_mac_core.framework` (`Release` 빌드, 실행 파일과 같은 디렉터리 기준 rpath 설정)
- **주의 사항**: 실행하는 터미널/앱에 macOS **화면 및 시스템 오디오 녹음** 권한이 필요합니다.

---

## 4. 인스톨러 빌드 방법

### Windows (`installer/windows/`)
- [SlimeDisplay.iss](file:///c:/Users/roh51/Desktop/projects/SlimeDisplay/installer/windows/SlimeDisplay.iss): Inno Setup 6 스크립트 (`SlimeDisplay-windows-x64-setup.exe` 생성)
  - `slime-display-starter.exe` (UAC 관리자 권한 + 앱 아이콘 포함), `slime-display-server.exe`, `SlimeDisplay-windows-core.dll`, `vdd_settings.xml` 설치
  - TCP `8080` 방화벽 인바운드 규칙 추가 및 제거 시 삭제
  - VC++ Redistributable (x64) 미설치 시 다운로드 안내
- [build-installer.ps1](file:///c:/Users/roh51/Desktop/projects/SlimeDisplay/installer/windows/build-installer.ps1): Release 빌드 + Portable ZIP(`dist/installer/SlimeDisplay-windows-x64.zip`) + Inno Setup 설치 파일(`dist/installer/SlimeDisplay-windows-x64-setup.exe`) 생성

```powershell
.\installer\windows\build-installer.ps1
```

### macOS (`installer/macos/`)
- [build-dmg.sh](file:///c:/Users/roh51/Desktop/projects/SlimeDisplay/installer/macos/build-dmg.sh) & [Info.plist](file:///c:/Users/roh51/Desktop/projects/SlimeDisplay/installer/macos/Info.plist): `SlimeDisplay_mac_core.framework` + `slime-display-server` + `slime-display-starter`를 `SlimeDisplay.app`으로 번들링해 `dist/installer/SlimeDisplay-macos.dmg` 및 `.tar.gz` 생성

```bash
chmod +x installer/macos/build-dmg.sh
./installer/macos/build-dmg.sh
```

---

## 5. GUI 런처 — Windows / macOS (구현 완료)

터미널에서 환경 변수를 직접 입력하지 않고 바로 서버를 실행할 수 있는 크로스플랫폼 실행기(`SlimeDisplay-starter`)가 포함되어 있습니다.

- **공통 입력 항목**: 포트 번호(기본 `8080`), 관리 토큰/비밀번호(`SLIMEDISPLAY_TOKEN`)
- **공통 동작**:
  - 입력값으로 `SLIMEDISPLAY_HTTP_ADDR`, `SLIMEDISPLAY_TOKEN`을 설정해 `slime-display-server` 실행/중지
  - 실행 중인 관리 콘솔(`http://localhost:<port>/`) 바로 열기 버튼 제공
- **플랫폼별 고려 사항**:
  - **Windows**: 필요 시 관리자 권한(UAC) 상승 실행 (VDD 활성화/비활성화 제어용)
  - **macOS**: `.app` 번들 형태로 패키징 시 화면 및 시스템 오디오 녹음 권한 요청이 런처 앱 단위로 깔끔하게 동작하도록 구성

---

## 6. GitHub Releases 자동화 권장 흐름

- `v*` 태그(예: `v0.1.0`) 푸시 시 GitHub Actions(`windows-latest`, `macos-latest`)에서 각각 Release 빌드를 수행합니다.
- 플랫폼별 아카이브(`SlimeDisplay-windows-x64.zip`, `SlimeDisplay-macos-arm64.tar.gz`)를 생성해 GitHub Release 에셋으로 자동 업로드합니다.
