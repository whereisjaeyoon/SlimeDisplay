# SlimeDisplay Windows VDD Manager Guide

이 문서는 `SlimeDisplay-windows-vdd-manager` 크레이트가 Windows Virtual Display Driver(VDD) PnP 디바이스를 어떻게 조회하고 제어하는지, 내부 코드 작동 방식과 검증 범위를 설명합니다.

이 모듈은 `SlimeDisplay-windows-core`의 `DisplayManager`와 역할을 분리하여, **VDD 디바이스 자체의 전원/활성 상태 및 지원 모드 목록**만 전담합니다.

---

## 1. 한눈에 보는 처리 흐름

```text
호출자 (SlimeDisplay-server 등)
      |
      v
  VddManager (src/lib.rs)
      |
      +---> status() / is_installed()
      |       └─ PowerShell: Get-PnpDevice -Class Display
      |          -> JSON 파싱 -> VddDeviceInfo (Enabled / Disabled / Error)
      |
      +---> enable() / disable() / restart()
      |       └─ status() 선확인 -> Enable-PnpDevice / Disable-PnpDevice
      |          (관리자 권한 필요, 실패 시 VddError::PermissionDenied)
      |
      +---> supported_modes()
              └─ status() 활성 확인 -> PowerShell (C# P/Invoke user32.dll)
                 -> EnumDisplayDevices + EnumDisplaySettingsEx
                 -> BTreeSet<VddDisplayMode> 중복 제거 및 정렬
```

### `SlimeDisplay-windows-core`와의 경계
- **`SlimeDisplay-windows-vdd-manager`**: VDD PnP 디바이스를 켜고(`enable`) 끄며(`disable`), `vdd_settings.xml` 반영을 위해 재시작(`restart`)하거나 현재 노출된 해상도 목록(`supported_modes`)을 확인합니다.
- **`SlimeDisplay-windows-core` (`DisplayManager`)**: 이미 활성화된 VDD 어댑터에 대해 `sd_create_virtual_display(width, height, fps)` 시점에 `ChangeDisplaySettingsExW`로 해상도/주사율을 전환하고, 종료 시 복원합니다.

---

## 2. 핵심 타입 및 에러 모델 (`src/lib.rs`)

- **`VddManager`**: 대상 PnP 디바이스의 `FriendlyName`(기본값: `"Virtual Display Driver"`)을 보관합니다. `VddManager::with_friendly_name(...)`로 다른 이름을 지정할 수도 있습니다.
- **`VddStatus`**:
  - `Enabled`: PnP `Status`가 `"OK"`이고 비활성 문제 코드가 아닌 상태
  - `Disabled`: `Problem` 필드가 `"CM_PROB_DISABLED"`인 상태
  - `Error(String)`: PnP `Status`가 `"Error"` 또는 `"Degraded"`인 상태
  - `Unknown(String)`: 그 외 상태 문자열
- **`VddDeviceInfo`**: `friendly_name`, `instance_id`, `status`, `is_enabled`, `problem_code`를 담습니다.
- **`VddDisplayMode`**: `(width, height, refresh_rate)` 구조체로, `Ord`/`PartialOrd`를 구현해 정렬 및 중복 제거(`BTreeSet`)가 가능합니다.
- **`VddError`**:
  - `NotInstalled`: 일치하는 VDD PnP 디바이스가 없음
  - `PermissionDenied`: 관리자 권한 부족으로 `Enable-PnpDevice` / `Disable-PnpDevice` 거부
  - `UnsupportedPlatform`: Windows가 아닌 OS에서 런타임 호출
  - `CommandFailed(String)` / `ParseError(String)`: PowerShell 실행 또는 JSON 파싱 실패

---

## 3. 메서드별 내부 작동 방식

### 3.1 `status()` 및 `is_installed()`
1. `ensure_windows()`로 실행 환경이 Windows인지 확인합니다(`cfg!(windows)`가 `false`이면 `VddError::UnsupportedPlatform` 반환).
2. `escape_ps_single_quoted()`로 `friendly_name`의 작은따옴표(`'`)를 `''`로 이스케이프합니다.
3. `run_powershell()`로 `powershell -NoProfile -NonInteractive -Command ...`를 실행해 `Get-PnpDevice -Class Display` 중 `FriendlyName`이 일치하는 첫 번째 항목을 `ConvertTo-Json -Compress`로 출력합니다.
4. 출력이 비어 있으면 `VddError::NotInstalled`를 반환하고, JSON이 있으면 `parse_pnp_device_json()`에서 `RawPnpDevice`로 역직렬화한 뒤 `VddDeviceInfo`로 변환합니다.
5. `is_installed()`는 `status()`를 호출해 `Ok(_)`면 `true`, `Err(VddError::NotInstalled)`면 `false`를 반환합니다.

### 3.2 `enable()`, `disable()`, `restart()`
1. 내부 공통 메서드 `set_enabled(bool)`은 먼저 `self.status()?`를 호출해 VDD 디바이스가 실제로 설치되어 있는지 확인합니다.
2. 설치되어 있으면 `Enable-PnpDevice` 또는 `Disable-PnpDevice`(`-Confirm:$false -ErrorAction Stop`)를 실행합니다.
3. `run_powershell()`은 stderr에 `"VDD_NOT_FOUND"`가 포함되면 `VddError::NotInstalled`, `"access is denied"` / `"permission"` / `"0x80070005"`가 포함되면 `VddError::PermissionDenied`로 매핑합니다.
4. `restart()`는 `disable()` 후 `enable()`을 순차 호출하여 `vdd_settings.xml` 수정 사항이 드라이버에 다시 로드되도록 합니다.

### 3.3 `supported_modes()`
1. `self.status()?`를 조회해 `info.is_enabled`가 `false`이면 빈 `Vec`를 즉시 반환합니다.
2. 활성화 상태라면 PowerShell 스크립트 안에서 `Add-Type`으로 인라인 C# 클래스(`VddModeQuery`)를 컴파일해 Win32 `user32.dll`의 `EnumDisplayDevices`와 `EnumDisplaySettingsEx`를 직접 호출합니다.
3. `DeviceString`에 `"Virtual Display Driver"`가 포함되거나 `DeviceID`에 `"MTTVDD"`가 포함되고, `StateFlags & 0x1`(`DISPLAY_DEVICE_ATTACHED_TO_DESKTOP`)이 켜진 어댑터를 찾습니다.
4. 해당 어댑터의 모든 `DEVMODE`를 순회하며 `(Width, Height, RefreshRate)`를 JSON으로 출력합니다.
5. `parse_display_modes_json()`이 단일 JSON 객체 또는 JSON 배열을 모두 처리한 뒤, `0` 이하 값을 걸러내고 `BTreeSet<VddDisplayMode>`로 중복을 제거해 오름차순 정렬된 목록을 반환합니다.

---

## 4. 검증 범위

- **단위 테스트로 검증된 항목 (`cargo test`)**:
  - 활성/비활성 PnP JSON 파싱 (`parses_enabled_pnp_device`, `parses_disabled_pnp_device`)
  - 디스플레이 모드 배열/단일 객체 파싱 및 중복 제거·정렬 (`parses_and_deduplicates_display_modes`, `parses_single_display_mode_object`)
  - PowerShell 작은따옴표 이스케이프 (`escapes_single_quotes_for_powershell`)
- **실제 Windows 환경 통합 확인이 필요한 항목**:
  - 실제 VDD 드라이버가 설치된 PC에서의 `status()`, `supported_modes()` 호출
  - 관리자 권한 터미널에서의 `enable()`, `disable()`, `restart()` 동작
