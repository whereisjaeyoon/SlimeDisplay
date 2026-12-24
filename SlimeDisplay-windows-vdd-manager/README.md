# SlimeDisplay-windows-vdd-manager

Windows Virtual Display Driver(VDD) PnP 디바이스의 활성화/비활성화 및 상태 조회를 담당하는 Rust 매니저 모듈(`slime-display-windows-vdd-manager`)입니다.

## 역할 분리

| 모듈 | 담당 역할 |
|---|---|
| `SlimeDisplay-windows-vdd-manager` | VDD PnP 디바이스 설치 여부 확인, 활성화(`Enable-PnpDevice`), 비활성화(`Disable-PnpDevice`), 재시작 및 지원 모드 조회 |
| `SlimeDisplay-windows-core` (`DisplayManager`) | 이미 활성화된 VDD 어댑터에서 요청한 `(width, height, fps)` 모드로 전환(`ChangeDisplaySettingsExW`) 및 복원 |

## 주요 기능

- **VDD 디바이스 활성화 / 비활성화 (`enable`, `disable`, `restart`)**
  - `Get-PnpDevice -Class Display`를 통해 `Virtual Display Driver` 디바이스를 찾아 켜거나 끕니다.
  - `vdd_settings.xml` 변경 사항을 드라이버에 반영할 때 `restart()`로 재시작할 수 있습니다.
- **VDD 상태 조회 (`is_installed`, `status`)**
  - 드라이버 설치 여부, `InstanceId`, 현재 상태(`Enabled`, `Disabled`, `Error`, `Unknown`)를 반환합니다.
- **지원 해상도/주사율 모드 조회 (`supported_modes`)**
  - 활성화된 VDD 어댑터가 OS에 노출하고 있는 `(width, height, refresh_rate)` 목록을 중복 제거 후 정렬해 반환합니다.

## 프로젝트 구조

```text
SlimeDisplay-windows-vdd-manager/
├── Cargo.toml
├── README.md
└── src/
    └── lib.rs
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
        // 관리자 권한 필요
        vdd.enable()?;
    }

    let modes = vdd.supported_modes()?;
    println!("지원 모드 수: {}", modes.len());
    Ok(())
}
```

## 요구 사항

- **OS**: Windows 10 / 11 (비-Windows 환경에서도 크레이트 컴파일은 가능하며, 런타임 호출 시 `VddError::UnsupportedPlatform` 반환)
- **드라이버**: Virtual Display Driver (`FriendlyName = "Virtual Display Driver"`) 설치 필요
- **권한**: `enable()`, `disable()`, `restart()` 호출에는 **관리자 권한(Administrator)** 이 필요합니다. 권한이 부족하면 `VddError::PermissionDenied`를 반환합니다.

## 빌드 및 테스트

```powershell
cd SlimeDisplay-windows-vdd-manager
cargo test
```
