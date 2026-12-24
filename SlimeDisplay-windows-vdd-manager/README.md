# SlimeDisplay-windows-vdd-manager

Windows Virtual Display Driver(VDD) PnP 디바이스의 활성화/비활성화 및 상태 조회를 담당하는 Rust 매니저 모듈(`slime-display-windows-vdd-manager`)입니다.

PowerShell 프로세스 호출 없이 Win32 네이티브 API(`SetupAPI`, `CfgMgr32`, `User32` GDI)를 직접 호출합니다.

## 역할 분리

| 모듈 | 담당 역할 |
|---|---|
| `SlimeDisplay-windows-vdd-manager` | VDD PnP 디바이스 설치 여부 확인, 활성화(`DICS_ENABLE`), 비활성화(`DICS_DISABLE`), 재시작, 준비 대기 및 지원 모드 조회 |
| `SlimeDisplay-windows-core` (`DisplayManager`) | 이미 활성화된 VDD 어댑터에서 요청한 `(width, height, fps)` 모드로 전환(`ChangeDisplaySettingsExW`) 및 복원 |

## 주요 기능

- **네이티브 Win32 PnP 제어 (`enable`, `disable`, `restart`)**
  - `SetupDiSetClassInstallParamsW` + `SetupDiCallClassInstaller(DIF_PROPERTYCHANGE)`로 VDD 디바이스를 켜거나 끕니다.
  - `enable()` / `restart()` 호출 후에는 GDI 데스크톱에 디스플레이가 실제로 연결(`DISPLAY_DEVICE_ATTACHED_TO_DESKTOP`)될 때까지 폴링 대기합니다.
  - OS 로케일과 무관하게 `ERROR_ACCESS_DENIED` → `VddError::PermissionDenied`, 재부팅 필요 시 `VddError::RebootRequired`로 매핑합니다.
- **VDD 상태 조회 (`is_installed`, `status`)**
  - `DIGCF_PRESENT`로 현재 연결된 디스플레이 클래스 장치만 열거하고, 하드웨어 ID(`MttVDD`) 우선 + 이름(`Virtual Display Driver`) 폴백으로 매칭합니다.
  - `CM_Get_DevNode_Status`로 정확한 장치 상태(`Enabled`, `Disabled`, `Error`) 및 문제 코드를 반환합니다.
- **지원 해상도/주사율 모드 조회 (`supported_modes`)**
  - `EnumDisplayDevicesW` + `EnumDisplaySettingsExW`로 활성 VDD 어댑터의 `(width, height, refresh_rate)` 목록을 중복 제거 후 정렬해 반환합니다.
- **테스트 가능한 백엔드 추상화 (`VddBackend`)**
  - 운영 환경에서는 `Win32VddBackend`를 정적 디스패치로 사용하고, 단위 테스트에서는 `VddManager::with_backend(...)`로 모의 백엔드를 주입할 수 있습니다.

## 프로젝트 구조

```text
SlimeDisplay-windows-vdd-manager/
├── Cargo.toml
├── README.md
├── guide.md
└── src/
    ├── lib.rs      # 공개 API, VddFilter, VddBackend trait, 단위 테스트
    └── win32.rs    # Win32 SetupAPI / CfgMgr32 / GDI 백엔드 및 RAII 가드
```

## 사용 방법 (`SlimeDisplay-server` 등에서 모듈로 사용)

`Cargo.toml`에 path dependency로 추가합니다.

```toml
[dependencies]
slime-display-windows-vdd-manager = { path = "../SlimeDisplay-windows-vdd-manager" }
```

### 코드 예시

```rust
use slime_display_windows_vdd_manager::{VddError, VddManager};

fn main() -> Result<(), VddError> {
    let vdd = VddManager::new();

    if !vdd.is_installed()? {
        println!("VDD가 설치되어 있지 않습니다.");
        return Ok(());
    }

    let info = vdd.status()?;
    println!("VDD 상태: {:?} (enabled={})", info.status, info.is_enabled);

    if !info.is_enabled {
        // 관리자 권한 필요, 활성화 후 디스플레이 attach까지 대기
        vdd.enable()?;
    }

    let modes = vdd.supported_modes()?;
    println!("지원 모드 수: {}", modes.len());
    Ok(())
}
```

## 요구 사항

- **OS**: Windows 10 / 11 (비-Windows 환경에서도 크레이트 컴파일은 가능하며, 런타임 호출 시 `VddError::UnsupportedPlatform` 반환)
- **드라이버**: Virtual Display Driver (`Root\MttVDD` / `"Virtual Display Driver"`) 설치 필요
- **권한**: `enable()`, `disable()`, `restart()` 호출에는 **관리자 권한(Administrator)** 이 필요합니다. 권한이 부족하면 `VddError::PermissionDenied`를 반환합니다.

## 빌드 및 테스트

```powershell
cd SlimeDisplay-windows-vdd-manager
cargo test
```
