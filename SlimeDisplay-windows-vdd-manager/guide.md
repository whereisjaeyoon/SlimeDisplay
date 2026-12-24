# SlimeDisplay Windows VDD Manager Guide

이 문서는 `SlimeDisplay-windows-vdd-manager` 크레이트가 PowerShell 서브프로세스 없이 Win32 네이티브 API(`SetupAPI`, `CfgMgr32`, `User32` GDI)로 Windows Virtual Display Driver(VDD)를 어떻게 조회하고 제어하는지 설명합니다.

---

## 1. 아키텍처 및 설계 패턴

```text
호출자 (SlimeDisplay-server 등)
      |
      v
  VddManager<B: VddBackend>  (src/lib.rs)
      |
      +--- [Windows] -----> Win32VddBackend (src/win32.rs)
      |                       ├─ DeviceInfoSet (HDEVINFO RAII 가드)
      |                       ├─ SetupDiGetClassDevsW(DIGCF_PRESENT)
      |                       ├─ CM_Get_DevNode_Status (상태/문제 코드)
      |                       ├─ SetupDiCallClassInstaller(DIF_PROPERTYCHANGE)
      |                       └─ EnumDisplayDevicesW / EnumDisplaySettingsExW
      |
      +--- [Non-Windows] -> UnsupportedVddBackend
      |
      +--- [Unit Test] ---> MockVddBackend
```

- **Strategy 패턴 (`VddBackend` trait)**: OS 호출을 `VddBackend` 트레이트로 추상화하고 `VddManager<B = DefaultVddBackend>` 제네릭으로 정적 디스패치합니다. 운영 시에는 오버헤드가 없고, 테스트 시에는 관리자 권한이나 실제 장치 변경 없이 `MockVddBackend`를 주입해 상태 전이 및 에러 분기를 검증할 수 있습니다.
- **RAII 자원 관리 (`DeviceInfoSet`)**: `HDEVINFO` 핸들을 `DeviceInfoSet` 구조체로 감싸 `Drop` 시 `SetupDiDestroyDeviceInfoList`가 항상 호출되도록 보장합니다.
- **로케일 독립적 에러 매핑**: 문자열 파싱 대신 Win32 `GetLastError()`와 `CONFIGRET` 코드를 직접 검사하여 한국어/영어 Windows 환경에 관계없이 일관된 `VddError`를 반환합니다.

---

## 2. 핵심 타입 및 매칭 기준 (`src/lib.rs`)

- **`VddFilter`**: 기본값으로 하드웨어 ID(`"MttVDD"`)와 이름(`"Virtual Display Driver"`)을 대소문자 구분 없이 매칭합니다. 실제 VDD 장치에 `DEVPKEY_Device_FriendlyName`이 비어 있고 `DEVPKEY_Device_DeviceDesc`만 채워지는 경우에도 하드웨어 ID(`Root\MttVDD`)로 정확히 식별합니다.
- **`VddStatus`**:
  - `Enabled`: `DN_STARTED` 플래그가 켜져 있고 문제가 없는 상태
  - `Disabled`: `CM_PROB_DISABLED`(`22`)이거나 미시작 상태
  - `Error(String)`: 그 외 `DN_HAS_PROBLEM` 문제 코드(`CM_PROB_<n>`)가 있는 상태
- **`VddError`**: `NotInstalled`, `PermissionDenied`(`ERROR_ACCESS_DENIED`), `RebootRequired`(`DI_NEEDREBOOT | DI_NEEDRESTART`), `Timeout`, `UnsupportedPlatform`, `OsError { operation, code }`.

---

## 3. Win32 백엔드 동작 방식 (`src/win32.rs`)

### 3.1 `status()` 및 `is_installed()`
1. `DeviceInfoSet::display_present()`가 `SetupDiGetClassDevsW(&GUID_DEVCLASS_DISPLAY, ..., DIGCF_PRESENT)`로 현재 시스템에 존재하는 디스플레이 장치만 열거합니다(고스트 장치 제외).
2. 각 장치의 `SPDRP_HARDWAREID`(`REG_MULTI_SZ`)와 `SPDRP_FRIENDLYNAME` / `SPDRP_DEVICEDESC`를 읽어 `VddFilter::matches_pnp_device()`로 VDD를 찾습니다.
3. `SetupDiGetDeviceInstanceIdW`로 인스턴스 ID를 읽고, `CM_Get_DevNode_Status`로 커널 DevNode 상태 플래그(`DN_STARTED`, `DN_HAS_PROBLEM`)와 문제 번호를 조회합니다.
4. 일치하는 장치가 없으면 `VddError::NotInstalled`를 반환합니다. `is_installed()`는 `NotInstalled`만 `false`로 변환하고 권한/OS 오류는 그대로 전파합니다.

### 3.2 `enable()`, `disable()`, `restart()`
1. `set_enabled()`는 `SP_PROPCHANGE_PARAMS`에 `DIF_PROPERTYCHANGE`와 `DICS_ENABLE` 또는 `DICS_DISABLE`(`DICS_FLAG_GLOBAL`)를 설정한 뒤 `SetupDiSetClassInstallParamsW` → `SetupDiCallClassInstaller`를 호출합니다.
2. `SetupDiGetDeviceInstallParamsW`에서 `DI_NEEDREBOOT` 또는 `DI_NEEDRESTART`가 설정되어 있으면 `VddError::RebootRequired`를 반환합니다.
3. `enable`인 경우 `wait_until_ready()`가 최대 3초 동안 50ms 간격으로 폴링하며, DevNode가 `Enabled`이고 GDI(`EnumDisplayDevicesW`)에 `DISPLAY_DEVICE_ATTACHED_TO_DESKTOP`으로 붙을 때까지 대기합니다. 이 덕분에 `enable()` 직후 `SlimeDisplay-windows-core`의 `sd_create_virtual_display`를 바로 호출해도 안전합니다.
4. `restart()`는 `disable()` 후 `enable()`을 순차 실행해 `vdd_settings.xml` 변경 사항을 반영합니다.

### 3.3 `supported_modes()`
1. `status()`를 확인해 비활성 상태이면 빈 `Vec`를 반환합니다.
2. `EnumDisplayDevicesW`로 `DISPLAY_DEVICE_ATTACHED_TO_DESKTOP`이 켜진 VDD 어댑터를 찾고, `EnumDisplaySettingsExW`로 모든 `DEVMODEW`를 순회합니다.
3. `(width, height, refresh_rate)`를 `BTreeSet<VddDisplayMode>`에 담아 중복을 제거하고 오름차순 정렬된 벡터로 반환합니다.

---

## 4. 검증 범위

- **`cargo test` 통과 항목 (4개 테스트, 0.03초)**:
  - `filter_matches_hardware_id_and_friendly_name_case_insensitively`: 하드웨어 ID 및 이름 매칭 로직
  - `is_installed_handles_missing_and_error_distinctly`: 미설치(`Ok(false)`)와 권한 오류(`Err(PermissionDenied)`) 구분
  - `enable_disable_restart_transitions_state`: `MockVddBackend`를 통한 상태 전이 및 모드 목록 변화
  - `native_status_and_modes_query_succeeds_without_powershell`: 실제 Windows PC에서 Win32 SetupAPI/CfgMgr32/GDI 직접 호출 검증
- **관리자 권한 필요 항목**:
  - `enable()`, `disable()`, `restart()` 실제 장치 토글은 관리자 권한(Elevated) 터미널에서 실행해 최종 확인합니다.
