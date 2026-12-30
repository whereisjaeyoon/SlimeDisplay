#include "SDManager.h"

#include <dxgi1_2.h>

namespace {

Microsoft::WRL::ComPtr<ID3D11Device> CreateSharedD3D11Device(
    const std::wstring& deviceName)
{
    Microsoft::WRL::ComPtr<IDXGIFactory1> factory;
    Microsoft::WRL::ComPtr<IDXGIAdapter1> targetAdapter;
    if (!deviceName.empty() &&
        SUCCEEDED(CreateDXGIFactory1(IID_PPV_ARGS(&factory)))) {
        for (UINT adapterIndex = 0; !targetAdapter; ++adapterIndex) {
            Microsoft::WRL::ComPtr<IDXGIAdapter1> adapter;
            if (factory->EnumAdapters1(adapterIndex, &adapter) ==
                DXGI_ERROR_NOT_FOUND) {
                break;
            }
            for (UINT outputIndex = 0;; ++outputIndex) {
                Microsoft::WRL::ComPtr<IDXGIOutput> output;
                if (adapter->EnumOutputs(outputIndex, &output) ==
                    DXGI_ERROR_NOT_FOUND) {
                    break;
                }
                DXGI_OUTPUT_DESC desc{};
                if (SUCCEEDED(output->GetDesc(&desc)) &&
                    _wcsicmp(desc.DeviceName, deviceName.c_str()) == 0) {
                    targetAdapter = adapter;
                    break;
                }
            }
        }
    }

    Microsoft::WRL::ComPtr<ID3D11Device> device;
    const D3D_DRIVER_TYPE driverType =
        targetAdapter ? D3D_DRIVER_TYPE_UNKNOWN : D3D_DRIVER_TYPE_HARDWARE;
    const HRESULT hr = D3D11CreateDevice(
        targetAdapter.Get(),
        driverType,
        nullptr,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT |
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        nullptr,
        0,
        D3D11_SDK_VERSION,
        &device,
        nullptr,
        nullptr);
    if (FAILED(hr)) {
        return nullptr;
    }

    Microsoft::WRL::ComPtr<ID3D10Multithread> multithread;
    if (SUCCEEDED(device.As(&multithread))) {
        multithread->SetMultithreadProtected(TRUE);
    }
    Microsoft::WRL::ComPtr<IDXGIDevice> dxgiDevice;
    if (SUCCEEDED(device.As(&dxgiDevice))) {
        dxgiDevice->SetGPUThreadPriority(1);
    }
    return device;
}

} // namespace

SDManager::~SDManager()
{
    stop_capture();
    stop_encoder();
    destroy_virtual_display();
}

SD_Result SDManager::create_virtual_display(const SD_DisplayConfig& config)
{
    std::lock_guard<std::mutex> lock(mutex_);
    if (config.width < 320 ||
        config.height < 240 ||
        config.width > 7680 ||
        config.height > 4320 ||
        config.fps == 0 ||
        config.fps > 120) {
        return SD_ERROR_INVALID_ARGUMENT;
    }

    return display_.create_virtual_display(config);
}

SD_Result SDManager::destroy_virtual_display()
{
    const SD_Result captureResult = stop_capture();
    const SD_Result encoderResult = stop_encoder();

    std::lock_guard<std::mutex> lock(mutex_);
    d3d_device_.Reset();
    const SD_Result displayResult = display_.destroy_virtual_display();
    if (displayResult != SD_SUCCESS) {
        return displayResult;
    }
    return captureResult != SD_SUCCESS ? captureResult : encoderResult;
}

ID3D11Device* SDManager::ensure_d3d_device_locked()
{
    if (!d3d_device_ && display_.has_virtual_display()) {
        d3d_device_ = CreateSharedD3D11Device(display_.device_name());
    }
    return d3d_device_.Get();
}

SD_Result SDManager::get_virtual_display_info(SD_DisplayInfo& info) const
{
    std::lock_guard<std::mutex> lock(mutex_);
    return display_.get_virtual_display_info(info);
}

SD_Result SDManager::start_capture()
{
    std::wstring deviceName;
    uint32_t width = 0;
    uint32_t height = 0;
    uint32_t fps = 0;
    Microsoft::WRL::ComPtr<ID3D11Device> sharedDevice;
    {
        std::lock_guard<std::mutex> lock(mutex_);
        if (!display_.has_virtual_display()) {
            return SD_ERROR_INVALID_STATE;
        }
        deviceName = display_.device_name();
        width = display_.width();
        height = display_.height();
        fps = display_.fps();
        sharedDevice = ensure_d3d_device_locked();
    }

    return capture_.start(
        deviceName,
        width,
        height,
        fps,
        sharedDevice.Get(),
        [this](const CaptureManager::CapturedFrame& frame) {
            encoder_.enqueue_frame(
                frame.gpu_texture,
                frame.cpu_pixels,
                frame.is_nv12,
                frame.presentation_time);
        });
}

SD_Result SDManager::stop_capture()
{
    return capture_.stop();
}

SD_Result SDManager::start_encoder()
{
    uint32_t width = 0;
    uint32_t height = 0;
    uint32_t fps = 0;
    Microsoft::WRL::ComPtr<ID3D11Device> sharedDevice;
    {
        std::lock_guard<std::mutex> lock(mutex_);
        if (!display_.has_virtual_display()) {
            return SD_ERROR_INVALID_STATE;
        }
        width = display_.width();
        height = display_.height();
        fps = display_.fps();
        sharedDevice = ensure_d3d_device_locked();
    }

    return encoder_.start(width, height, fps, sharedDevice.Get());
}

SD_Result SDManager::stop_encoder()
{
    return encoder_.stop();
}

SD_Result SDManager::set_encoded_frame_callback(
    SD_EncodedFrameCallback callback,
    void* user_data)
{
    std::lock_guard<std::mutex> lock(mutex_);
    encoded_frame_callback_ = callback;
    encoded_frame_user_data_ = callback == nullptr ? nullptr : user_data;
    encoder_.set_callback(encoded_frame_callback_, encoded_frame_user_data_);
    return SD_SUCCESS;
}
