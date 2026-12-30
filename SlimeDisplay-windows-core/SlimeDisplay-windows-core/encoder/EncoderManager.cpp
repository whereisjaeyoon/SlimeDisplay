#include "EncoderManager.h"

#include <windows.h>
#include <mmsystem.h>

#include <d3d11.h>
#include <mfapi.h>
#include <mferror.h>
#include <mfidl.h>
#include <mftransform.h>
#include <codecapi.h>
#include <icodecapi.h>
#include <wrl/client.h>

#include <algorithm>
#include <cstdio>
#include <cstring>
#include <cwchar>
#include <limits>
#include <map>
#include <memory>
#include <system_error>
#include <utility>

using Microsoft::WRL::ComPtr;

struct EncoderManager::MftBridge {
    std::mutex lock;
    EncoderManager* owner = nullptr;
};

namespace {

class MftEventCallback final : public IMFAsyncCallback {
public:
    MftEventCallback(
        ComPtr<IMFMediaEventGenerator> generator,
        std::shared_ptr<EncoderManager::MftBridge> bridge)
        : generator_(std::move(generator)), bridge_(std::move(bridge)) {}

    void deactivate()
    {
        active_.store(false, std::memory_order_release);
    }

    STDMETHODIMP QueryInterface(REFIID riid, void** object) override
    {
        if (object == nullptr) {
            return E_POINTER;
        }
        if (riid == __uuidof(IUnknown) || riid == __uuidof(IMFAsyncCallback)) {
            *object = static_cast<IMFAsyncCallback*>(this);
            AddRef();
            return S_OK;
        }
        *object = nullptr;
        return E_NOINTERFACE;
    }

    STDMETHODIMP_(ULONG) AddRef() override
    {
        return ++ref_count_;
    }

    STDMETHODIMP_(ULONG) Release() override
    {
        const ULONG count = --ref_count_;
        if (count == 0) {
            delete this;
        }
        return count;
    }

    STDMETHODIMP GetParameters(DWORD* flags, DWORD* queue) override
    {
        if (flags != nullptr) {
            *flags = MFASYNC_FAST_IO_PROCESSING_CALLBACK;
        }
        if (queue != nullptr) {
            *queue = MFASYNC_CALLBACK_QUEUE_MULTITHREADED;
        }
        return S_OK;
    }

    STDMETHODIMP Invoke(IMFAsyncResult* result) override
    {
        if (!active_.load(std::memory_order_acquire)) {
            return S_OK;
        }

        ComPtr<IMFMediaEvent> event;
        const HRESULT hr = generator_->EndGetEvent(result, &event);
        {
            std::lock_guard<std::mutex> lock(bridge_->lock);
            if (bridge_->owner != nullptr && active_.load(std::memory_order_acquire)) {
                bridge_->owner->on_mft_event(generator_.Get(), event.Get(), hr);
            }
        }
        if (SUCCEEDED(hr) && active_.load(std::memory_order_acquire)) {
            const HRESULT nextHr = generator_->BeginGetEvent(this, nullptr);
            if (FAILED(nextHr) && active_.load(std::memory_order_acquire)) {
                std::lock_guard<std::mutex> lock(bridge_->lock);
                if (bridge_->owner != nullptr && active_.load(std::memory_order_acquire)) {
                    bridge_->owner->on_mft_event(generator_.Get(), nullptr, nextHr);
                }
            }
        }
        return S_OK;
    }

private:
    std::atomic<ULONG> ref_count_{1};
    std::atomic<bool> active_{true};
    ComPtr<IMFMediaEventGenerator> generator_;
    std::shared_ptr<EncoderManager::MftBridge> bridge_;
};

bool FrameTraceEnabled()
{
    static const bool enabled = [] {
        wchar_t value[8]{};
        const DWORD length = GetEnvironmentVariableW(
            L"SLIMEDISPLAY_FRAME_TRACE",
            value,
            static_cast<DWORD>(sizeof(value) / sizeof(value[0])));
        return length > 0 && value[0] != L'0';
    }();
    return enabled;
}

bool ForceSoftwareEncoderEnabled()
{
    static const bool enabled = [] {
        wchar_t value[8]{};
        const DWORD length = GetEnvironmentVariableW(
            L"SLIMEDISPLAY_FORCE_SW_ENCODER",
            value,
            static_cast<DWORD>(sizeof(value) / sizeof(value[0])));
        return length > 0 && value[0] != L'0';
    }();
    return enabled;
}

bool ForceSafeHardwareEncoderEnabled()
{
    static const bool enabled = [] {
        wchar_t value[8]{};
        const DWORD length = GetEnvironmentVariableW(
            L"SLIMEDISPLAY_FORCE_SAFE_HW_ENCODER",
            value,
            static_cast<DWORD>(sizeof(value) / sizeof(value[0])));
        return length > 0 && value[0] != L'0';
    }();
    return enabled;
}

void LogHResult(const wchar_t* prefix, HRESULT hr)
{
    wchar_t message[256]{};
    swprintf_s(
        message,
        L"%ls (hr=0x%08lX)\n",
        prefix,
        static_cast<unsigned long>(hr));
    OutputDebugStringW(message);
}

HRESULT SubmitInput(
    IMFTransform* transform,
    IMFSample* inputSample,
    int64_t presentationTime)
{
    const bool frameTraceEnabled = FrameTraceEnabled();
    const auto submitStartedAt = frameTraceEnabled
        ? std::chrono::steady_clock::now()
        : std::chrono::steady_clock::time_point{};
    const HRESULT result = transform->ProcessInput(
        0,
        inputSample,
        0);
    if (frameTraceEnabled) {
        const double submitMilliseconds =
            std::chrono::duration<double, std::milli>(
                std::chrono::steady_clock::now() - submitStartedAt).count();
        wchar_t trace[256]{};
        swprintf_s(
            trace,
            L"SlimeDisplayFrame stage=encoder_submit capture_timestamp_100ns=%lld encode_submit_ms=%.3f status=0x%08lX\n",
            presentationTime,
            submitMilliseconds,
            static_cast<unsigned long>(result));
        OutputDebugStringW(trace);
    }
    return result;
}

constexpr GUID kLowLatencyCodecProperty{
    0x9d3ecd55, 0x89e8, 0x490a,
    {0x97, 0x0a, 0x0c, 0x95, 0x48, 0xd5, 0xa5, 0x6e}};
constexpr GUID kBFrameCountCodecProperty{
    0x8d390aac, 0xdc5c, 0x4200,
    {0xb5, 0x7f, 0x81, 0x4d, 0x04, 0xba, 0xba, 0xb2}};
constexpr GUID kQualityVsSpeedCodecProperty{
    0x98332df8, 0x03cd, 0x476b,
    {0x89, 0xfa, 0x3f, 0x9e, 0x44, 0x2d, 0xec, 0x9f}};
constexpr GUID kRateControlModeCodecProperty{
    0x1c0608e9, 0x370c, 0x4710,
    {0x8a, 0x58, 0xcb, 0x61, 0x81, 0xc4, 0x24, 0x23}};

HRESULT CreateVideoType(
    REFGUID subtype,
    uint32_t width,
    uint32_t height,
    uint32_t fps,
    ComPtr<IMFMediaType>& mediaType)
{
    HRESULT hr = MFCreateMediaType(&mediaType);
    if (SUCCEEDED(hr)) {
        hr = mediaType->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video);
    }
    if (SUCCEEDED(hr)) {
        hr = mediaType->SetGUID(MF_MT_SUBTYPE, subtype);
    }
    if (SUCCEEDED(hr)) {
        hr = mediaType->SetUINT64(
            MF_MT_FRAME_SIZE,
            Pack2UINT32AsUINT64(width, height));
    }
    if (SUCCEEDED(hr)) {
        hr = mediaType->SetUINT64(
            MF_MT_FRAME_RATE,
            Pack2UINT32AsUINT64(fps, 1));
    }
    if (SUCCEEDED(hr)) {
        hr = mediaType->SetUINT64(
            MF_MT_PIXEL_ASPECT_RATIO,
            Pack2UINT32AsUINT64(1, 1));
    }
    if (SUCCEEDED(hr)) {
        hr = mediaType->SetUINT32(
            MF_MT_INTERLACE_MODE,
            MFVideoInterlace_Progressive);
    }
    if (SUCCEEDED(hr)) {
        hr = mediaType->SetUINT32(MF_LOW_LATENCY, TRUE);
    }
    return hr;
}

void ApplyCodecSettings(
    IMFTransform* transform,
    uint32_t fps,
    UINT32 averageBitRate,
    UINT32 maxBitRate,
    bool safeMode,
    bool logSettings)
{
    ComPtr<ICodecAPI> codecApi;
    if (FAILED(transform->QueryInterface(
            __uuidof(ICodecAPI),
            reinterpret_cast<void**>(codecApi.GetAddressOf())))) {
        OutputDebugStringW(
            L"SlimeDisplay: encoder does not expose ICodecAPI; keyframe interval is unchanged.\n");
        if (logSettings) {
            fwprintf(stderr, L"EncoderManager: ICodecAPI not exposed\n");
            fflush(stderr);
        }
        return;
    }

    VARIANT value{};
    value.vt = VT_BOOL;
    value.boolVal = VARIANT_TRUE;
    const HRESULT lowLatHr = codecApi->SetValue(&kLowLatencyCodecProperty, &value);

    value.boolVal = VARIANT_FALSE;
    const HRESULT cabacHr = codecApi->SetValue(&CODECAPI_AVEncH264CABACEnable, &value);

    value.vt = VT_UI4;
    value.ulVal = 0;
    const HRESULT bFrameHr = codecApi->SetValue(&kBFrameCountCodecProperty, &value);

    // 0 optimizes for encoding speed / low latency (100 favors quality).
    value.ulVal = 0;
    const HRESULT speedHr = codecApi->SetValue(&kQualityVsSpeedCodecProperty, &value);

    bool usingCbr = false;
    HRESULT rcHr = E_FAIL;
    if (!safeMode) {
        value.ulVal = eAVEncCommonRateControlMode_LowDelayVBR;
        rcHr = codecApi->SetValue(&kRateControlModeCodecProperty, &value);
        if (FAILED(rcHr)) {
            value.ulVal = eAVEncCommonRateControlMode_CBR;
            rcHr = codecApi->SetValue(&kRateControlModeCodecProperty, &value);
            if (SUCCEEDED(rcHr)) {
                usingCbr = true;
            }
        }
    } else {
        value.ulVal = eAVEncCommonRateControlMode_CBR;
        rcHr = codecApi->SetValue(&kRateControlModeCodecProperty, &value);
        if (SUCCEEDED(rcHr)) {
            usingCbr = true;
        }
    }

    if (usingCbr) {
        value.ulVal = averageBitRate;
        codecApi->SetValue(&CODECAPI_AVEncCommonMeanBitRate, &value);
        value.ulVal = averageBitRate / 4;
        codecApi->SetValue(&CODECAPI_AVEncCommonBufferSize, &value);
    }
    value.ulVal = maxBitRate;
    const HRESULT maxBrHr = codecApi->SetValue(&CODECAPI_AVEncCommonMaxBitRate, &value);

    value.ulVal = (std::max)(fps * 5, 1u);
    const HRESULT keyframeIntervalResult = codecApi->SetValue(
        &CODECAPI_AVEncVideoMaxKeyframeDistance,
        &value);
    if (FAILED(keyframeIntervalResult)) {
        OutputDebugStringW(
            L"SlimeDisplay: encoder did not accept the maximum keyframe interval.\n");
    }
    if (logSettings) {
        fwprintf(
            stderr,
            L"EncoderManager: codec settings hr lowLat=0x%08lX bFrame=0x%08lX speed=0x%08lX rc=0x%08lX(cbr=%ls) cabac=0x%08lX maxBr=0x%08lX keyInt=0x%08lX\n",
            static_cast<unsigned long>(lowLatHr),
            static_cast<unsigned long>(bFrameHr),
            static_cast<unsigned long>(speedHr),
            static_cast<unsigned long>(rcHr),
            usingCbr ? L"true" : L"false",
            static_cast<unsigned long>(cabacHr),
            static_cast<unsigned long>(maxBrHr),
            static_cast<unsigned long>(keyframeIntervalResult));
        fflush(stderr);
    }
}

HRESULT ConfigureTransform(
    IMFTransform* transform,
    IMFDXGIDeviceManager* deviceManager,
    uint32_t width,
    uint32_t height,
    uint32_t fps,
    bool safeMode,
    bool& isAsync)
{
    ComPtr<IMFAttributes> attributes;
    HRESULT hr = transform->GetAttributes(&attributes);
    if (SUCCEEDED(hr)) {
        UINT32 asyncValue = FALSE;
        if (SUCCEEDED(attributes->GetUINT32(
                MF_TRANSFORM_ASYNC,
                &asyncValue))) {
            isAsync = asyncValue != FALSE;
        }
        if (isAsync) {
            hr = attributes->SetUINT32(MF_TRANSFORM_ASYNC_UNLOCK, TRUE);
        }
        if (SUCCEEDED(hr)) {
            attributes->SetUINT32(MF_LOW_LATENCY, TRUE);
        }
    } else {
        hr = S_OK;
    }

    if (SUCCEEDED(hr) && deviceManager != nullptr) {
        hr = transform->ProcessMessage(
            MFT_MESSAGE_SET_D3D_MANAGER,
            reinterpret_cast<ULONG_PTR>(deviceManager));
    }

    constexpr UINT32 kAverageBitRate = 8000000;
    constexpr UINT32 kMaxBitRate = kAverageBitRate * 3 / 2;

    // Set low-latency and B-frame properties before SetOutputType/SetInputType
    // so software MFTs (like MSH264EncoderMFT) disable internal frame buffering.
    if (SUCCEEDED(hr)) {
        ApplyCodecSettings(transform, fps, kAverageBitRate, kMaxBitRate, safeMode, false);
    }

    ComPtr<IMFMediaType> outputType;
    if (SUCCEEDED(hr)) {
        hr = CreateVideoType(
            MFVideoFormat_H264,
            width,
            height,
            fps,
            outputType);
    }
    if (SUCCEEDED(hr)) {
        hr = outputType->SetUINT32(MF_MT_AVG_BITRATE, kAverageBitRate);
    }
    if (SUCCEEDED(hr)) {
        // Match mac-core's Constrained Baseline profile when supported by the MFT.
        hr = outputType->SetUINT32(
            MF_MT_MPEG2_PROFILE,
            eAVEncH264VProfile_ConstrainedBase);
        if (SUCCEEDED(hr)) {
            hr = transform->SetOutputType(0, outputType.Get(), 0);
            if (FAILED(hr)) {
                outputType->SetUINT32(
                    MF_MT_MPEG2_PROFILE,
                    eAVEncH264VProfile_Base);
                hr = transform->SetOutputType(0, outputType.Get(), 0);
                if (FAILED(hr)) {
                    outputType->DeleteItem(MF_MT_MPEG2_PROFILE);
                    hr = transform->SetOutputType(0, outputType.Get(), 0);
                }
            }
        }
    }

    ComPtr<IMFMediaType> inputType;
    if (SUCCEEDED(hr)) {
        hr = CreateVideoType(
            MFVideoFormat_NV12,
            width,
            height,
            fps,
            inputType);
    }
    if (SUCCEEDED(hr)) {
        hr = transform->SetInputType(0, inputType.Get(), 0);
    }
    if (SUCCEEDED(hr)) {
        ApplyCodecSettings(transform, fps, kAverageBitRate, kMaxBitRate, safeMode, true);
    }
    return hr;
}

HRESULT CreateEncoder(
    uint32_t width,
    uint32_t height,
    uint32_t fps,
    bool allowHardware,
    bool safeHardwareMode,
    IMFDXGIDeviceManager* deviceManager,
    ComPtr<IMFTransform>& transform,
    bool& isAsync,
    bool& usedHardware)
{
    usedHardware = false;
    MFT_REGISTER_TYPE_INFO inputInfo{MFMediaType_Video, MFVideoFormat_NV12};
    MFT_REGISTER_TYPE_INFO outputInfo{MFMediaType_Video, MFVideoFormat_H264};
    const UINT32 flags[] = {
        MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
        MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT |
            MFT_ENUM_FLAG_SORTANDFILTER
    };

    for (UINT32 enumerationFlags : flags) {
        const bool isHardwarePass =
            (enumerationFlags & MFT_ENUM_FLAG_HARDWARE) != 0;
        if (isHardwarePass && !allowHardware) {
            continue;
        }
        if (isHardwarePass && !safeHardwareMode && deviceManager == nullptr) {
            continue;
        }
        IMFActivate** activations = nullptr;
        UINT32 activationCount = 0;
        HRESULT hr = MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            enumerationFlags,
            &inputInfo,
            &outputInfo,
            &activations,
            &activationCount);
        if (FAILED(hr)) {
            continue;
        }

        for (UINT32 index = 0; index < activationCount; ++index) {
            ComPtr<IMFTransform> candidate;
            bool candidateIsAsync = false;
            hr = activations[index]->ActivateObject(
                IID_PPV_ARGS(&candidate));
            if (SUCCEEDED(hr)) {
                hr = ConfigureTransform(
                    candidate.Get(),
                    (isHardwarePass && !safeHardwareMode)
                        ? deviceManager
                        : nullptr,
                    width,
                    height,
                    fps,
                    isHardwarePass && safeHardwareMode,
                    candidateIsAsync);
            }
            if (SUCCEEDED(hr)) {
                transform = std::move(candidate);
                isAsync = candidateIsAsync;
                usedHardware = isHardwarePass;
                wchar_t friendlyName[128] = L"unknown";
                UINT32 nameLength = 0;
                activations[index]->GetString(
                    MFT_FRIENDLY_NAME_Attribute,
                    friendlyName,
                    static_cast<UINT32>(sizeof(friendlyName) / sizeof(friendlyName[0])),
                    &nameLength);
                wchar_t message[256]{};
                swprintf_s(
                    message,
                    L"EncoderManager: selected %ls H.264 MFT (name=%ls, async=%ls, dxgi=%ls, safe=%ls)\n",
                    usedHardware ? L"hardware" : L"software",
                    friendlyName,
                    isAsync ? L"true" : L"false",
                    (isHardwarePass && !safeHardwareMode && deviceManager != nullptr) ? L"true" : L"false",
                    (isHardwarePass && safeHardwareMode) ? L"true" : L"false");
                OutputDebugStringW(message);
                fwprintf(stderr, L"%ls", message);
                fflush(stderr);
                for (UINT32 remaining = index; remaining < activationCount;
                     ++remaining) {
                    activations[remaining]->Release();
                }
                for (UINT32 previous = 0; previous < index; ++previous) {
                    activations[previous]->Release();
                }
                CoTaskMemFree(activations);
                return S_OK;
            }
        }

        for (UINT32 index = 0; index < activationCount; ++index) {
            activations[index]->Release();
        }
        CoTaskMemFree(activations);
    }

    return MF_E_TOPO_CODEC_NOT_FOUND;
}

HRESULT CreateDxgiDeviceManager(
    ID3D11Device* sharedDevice,
    ComPtr<IMFDXGIDeviceManager>& deviceManager)
{
    ComPtr<ID3D11Device> device = sharedDevice;
    if (!device) {
        HRESULT hr = D3D11CreateDevice(
            nullptr,
            D3D_DRIVER_TYPE_HARDWARE,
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
            return hr;
        }
    }

    ComPtr<ID3D10Multithread> multithread;
    if (SUCCEEDED(device.As(&multithread))) {
        multithread->SetMultithreadProtected(TRUE);
    }

    UINT resetToken = 0;
    HRESULT hr = MFCreateDXGIDeviceManager(&resetToken, &deviceManager);
    if (SUCCEEDED(hr)) {
        hr = deviceManager->ResetDevice(device.Get(), resetToken);
    }
    return hr;
}

void ConvertBgraToNv12(
    const std::vector<uint8_t>& bgra,
    uint32_t width,
    uint32_t height,
    uint8_t* nv12)
{
    const size_t ySize = static_cast<size_t>(width) * height;
    uint8_t* yPlane = nv12;
    uint8_t* uvPlane = nv12 + ySize;

    for (uint32_t row = 0; row < height; ++row) {
        for (uint32_t column = 0; column < width; ++column) {
            const size_t source = (static_cast<size_t>(row) * width + column) * 4;
            const int blue = bgra[source];
            const int green = bgra[source + 1];
            const int red = bgra[source + 2];
            const int value =
                ((66 * red + 129 * green + 25 * blue + 128) >> 8) + 16;
            yPlane[static_cast<size_t>(row) * width + column] =
                static_cast<uint8_t>(std::clamp(value, 16, 235));
        }
    }

    for (uint32_t row = 0; row < height; row += 2) {
        for (uint32_t column = 0; column < width; column += 2) {
            int red = 0;
            int green = 0;
            int blue = 0;
            for (uint32_t y = 0; y < 2; ++y) {
                for (uint32_t x = 0; x < 2; ++x) {
                    const size_t source =
                        (static_cast<size_t>(row + y) * width + column + x) * 4;
                    blue += bgra[source];
                    green += bgra[source + 1];
                    red += bgra[source + 2];
                }
            }
            red /= 4;
            green /= 4;
            blue /= 4;
            const int u = ((-38 * red - 74 * green + 112 * blue + 128) >> 8) + 128;
            const int v = ((112 * red - 94 * green - 18 * blue + 128) >> 8) + 128;
            const size_t chroma =
                static_cast<size_t>(row / 2) * width + column;
            uvPlane[chroma] =
                static_cast<uint8_t>(std::clamp(u, 16, 240));
            uvPlane[chroma + 1] =
                static_cast<uint8_t>(std::clamp(v, 16, 240));
        }
    }
}

HRESULT CopyGpuNv12ToMemoryBuffer(
    ID3D11Texture2D* gpuTexture,
    uint32_t width,
    uint32_t height,
    ComPtr<ID3D11Texture2D>& stagingTexture,
    BYTE* destination)
{
    ComPtr<ID3D11Device> device;
    gpuTexture->GetDevice(&device);
    ComPtr<ID3D11DeviceContext> context;
    device->GetImmediateContext(&context);

    if (!stagingTexture) {
        D3D11_TEXTURE2D_DESC desc{};
        gpuTexture->GetDesc(&desc);
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
        desc.MiscFlags = 0;
        const HRESULT hr = device->CreateTexture2D(&desc, nullptr, &stagingTexture);
        if (FAILED(hr)) {
            return hr;
        }
    }

    context->CopyResource(stagingTexture.Get(), gpuTexture);
    D3D11_MAPPED_SUBRESOURCE mapped{};
    const HRESULT hr = context->Map(stagingTexture.Get(), 0, D3D11_MAP_READ, 0, &mapped);
    if (FAILED(hr)) {
        return hr;
    }

    const size_t rowBytes = width;
    const size_t ySize = static_cast<size_t>(width) * height;
    const auto* source = static_cast<const uint8_t*>(mapped.pData);
    for (uint32_t row = 0; row < height; ++row) {
        std::memcpy(
            destination + static_cast<size_t>(row) * rowBytes,
            source + static_cast<size_t>(row) * mapped.RowPitch,
            rowBytes);
    }
    const uint8_t* sourceUv = source + static_cast<size_t>(mapped.RowPitch) * height;
    uint8_t* destinationUv = destination + ySize;
    for (uint32_t row = 0; row < height / 2; ++row) {
        std::memcpy(
            destinationUv + static_cast<size_t>(row) * rowBytes,
            sourceUv + static_cast<size_t>(row) * mapped.RowPitch,
            rowBytes);
    }
    context->Unmap(stagingTexture.Get(), 0);
    return S_OK;
}

HRESULT CreateInputSample(
    const ComPtr<ID3D11Texture2D>& gpuTexture,
    const std::vector<uint8_t>& pixels,
    bool isNv12,
    bool usingDxgiManager,
    uint32_t width,
    uint32_t height,
    int64_t presentationTime,
    uint32_t fps,
    ComPtr<ID3D11Texture2D>& fallbackStagingTexture,
    ComPtr<IMFSample>& sample)
{
    if (gpuTexture && usingDxgiManager) {
        ComPtr<IMFMediaBuffer> buffer;
        HRESULT hr = MFCreateDXGISurfaceBuffer(
            __uuidof(ID3D11Texture2D),
            gpuTexture.Get(),
            0,
            FALSE,
            &buffer);
        if (SUCCEEDED(hr)) {
            ComPtr<IMF2DBuffer> buffer2d;
            if (SUCCEEDED(buffer.As(&buffer2d))) {
                DWORD contiguousLength = 0;
                if (SUCCEEDED(buffer2d->GetContiguousLength(&contiguousLength))) {
                    buffer->SetCurrentLength(contiguousLength);
                }
            }
            hr = MFCreateSample(&sample);
        }
        if (SUCCEEDED(hr)) {
            hr = sample->AddBuffer(buffer.Get());
        }
        if (SUCCEEDED(hr)) {
            hr = sample->SetSampleTime(presentationTime);
        }
        if (SUCCEEDED(hr)) {
            hr = sample->SetSampleDuration(10000000LL / fps);
        }
        return hr;
    }

    const size_t ySize = static_cast<size_t>(width) * height;
    const size_t nv12Size = ySize + ySize / 2;
    if (nv12Size > std::numeric_limits<DWORD>::max()) {
        return E_INVALIDARG;
    }

    ComPtr<IMFMediaBuffer> buffer;
    HRESULT hr = MFCreateMemoryBuffer(
        static_cast<DWORD>(nv12Size),
        &buffer);
    BYTE* destination = nullptr;
    DWORD maximumLength = 0;
    bool bufferLocked = false;
    if (SUCCEEDED(hr)) {
        hr = buffer->Lock(&destination, nullptr, &maximumLength);
        bufferLocked = SUCCEEDED(hr);
    }
    if (SUCCEEDED(hr)) {
        if (gpuTexture) {
            hr = CopyGpuNv12ToMemoryBuffer(
                gpuTexture.Get(),
                width,
                height,
                fallbackStagingTexture,
                destination);
        } else if (isNv12) {
            if (pixels.size() != nv12Size) {
                hr = E_INVALIDARG;
            } else {
                std::memcpy(destination, pixels.data(), nv12Size);
            }
        } else {
            ConvertBgraToNv12(
                pixels,
                width,
                height,
                destination);
        }
    }
    if (bufferLocked) {
        const HRESULT unlockResult = buffer->Unlock();
        if (SUCCEEDED(hr)) {
            hr = unlockResult;
        }
    }
    if (SUCCEEDED(hr)) {
        hr = buffer->SetCurrentLength(static_cast<DWORD>(nv12Size));
    }
    if (SUCCEEDED(hr)) {
        hr = MFCreateSample(&sample);
    }
    if (SUCCEEDED(hr)) {
        hr = sample->AddBuffer(buffer.Get());
    }
    if (SUCCEEDED(hr)) {
        hr = sample->SetSampleTime(presentationTime);
    }
    if (SUCCEEDED(hr)) {
        hr = sample->SetSampleDuration(10000000LL / fps);
    }
    return hr;
}

SD_Result ToResult(HRESULT hr)
{
    if (hr == MF_E_TOPO_CODEC_NOT_FOUND ||
        hr == MF_E_INVALIDMEDIATYPE ||
        hr == MF_E_INVALIDSTREAMNUMBER) {
        return SD_ERROR_NOT_SUPPORTED;
    }
    return SD_ERROR_ENCODING;
}

} // namespace

EncoderManager::~EncoderManager()
{
    stop();
}

SD_Result EncoderManager::start(
    uint32_t width,
    uint32_t height,
    uint32_t fps,
    ID3D11Device* sharedDevice)
{
    if (width == 0 || height == 0 || fps == 0 ||
        (width & 1) != 0 || (height & 1) != 0) {
        return SD_ERROR_INVALID_ARGUMENT;
    }
    if (running_) {
        return SD_ERROR_INVALID_STATE;
    }

    std::shared_ptr<MftBridge> bridge;
    {
        std::lock_guard<std::mutex> mftLock(mft_mutex_);
        const HRESULT comResult = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        uninitialize_com_ = SUCCEEDED(comResult);
        if (FAILED(comResult) && comResult != RPC_E_CHANGED_MODE) {
            last_result_ = SD_ERROR_INITIALIZATION;
            return SD_ERROR_INITIALIZATION;
        }

        const HRESULT mfResult = MFStartup(MF_VERSION, MFSTARTUP_FULL);
        mf_started_ = SUCCEEDED(mfResult);
        if (!mf_started_) {
            if (uninitialize_com_) {
                CoUninitialize();
                uninitialize_com_ = false;
            }
            last_result_ = SD_ERROR_INITIALIZATION;
            return SD_ERROR_INITIALIZATION;
        }

        timer_period_active_ = (timeBeginPeriod(1) == TIMERR_NOERROR);
        width_ = width;
        height_ = height;
        fps_ = fps;
        shared_device_ = sharedDevice;
        allow_hardware_ = !ForceSoftwareEncoderEnabled();
        force_safe_hardware_ = ForceSafeHardwareEncoderEnabled();
        fallback_stage_ = force_safe_hardware_
            ? FallbackStage::SafeHardware
            : (allow_hardware_ ? FallbackStage::Primary : FallbackStage::Software);
        encoded_frame_count_ = 0;

        {
            std::lock_guard<std::mutex> lock(mutex_);
            pending_frame_.reset();
            encode_timings_.clear();
            need_input_count_ = 0;
            dropped_frames_ = 0;
        }

        bridge = std::make_shared<MftBridge>();
        bridge->owner = this;
        bridge_ = bridge;

        const HRESULT hr = initialize_encoder_locked();
        if (FAILED(hr)) {
            LogHResult(L"EncoderManager: failed to initialize MFT", hr);
            teardown_encoder_locked();
            if (timer_period_active_) {
                timeEndPeriod(1);
                timer_period_active_ = false;
            }
            if (mf_started_) {
                MFShutdown();
                mf_started_ = false;
            }
            if (uninitialize_com_) {
                CoUninitialize();
                uninitialize_com_ = false;
            }
            bridge_.reset();
            last_result_ = ToResult(hr);
            return last_result_;
        }

        last_result_ = SD_SUCCESS;
        running_ = true;
    }

    return SD_SUCCESS;
}

SD_Result EncoderManager::stop()
{
    running_ = false;
    std::shared_ptr<MftBridge> bridge;
    {
        std::lock_guard<std::mutex> mftLock(mft_mutex_);
        bridge = std::move(bridge_);
        if (transform_) {
            transform_->ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            if (!is_async_) {
                transform_->ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
                drain_output_locked();
            }
        }
        teardown_encoder_locked();
        shared_device_.Reset();
        if (timer_period_active_) {
            timeEndPeriod(1);
            timer_period_active_ = false;
        }
        if (mf_started_) {
            MFShutdown();
            mf_started_ = false;
        }
        if (uninitialize_com_) {
            CoUninitialize();
            uninitialize_com_ = false;
        }
        std::lock_guard<std::mutex> lock(mutex_);
        pending_frame_.reset();
        encode_timings_.clear();
        need_input_count_ = 0;
    }
    if (bridge) {
        std::lock_guard<std::mutex> bridgeLock(bridge->lock);
        bridge->owner = nullptr;
    }
    return last_result_;
}

SD_Result EncoderManager::enqueue_frame(
    ComPtr<ID3D11Texture2D> gpuTexture,
    const std::vector<uint8_t>* pixels,
    bool isNv12,
    int64_t presentationTime)
{
    if (!running_) {
        return SD_SUCCESS;
    }
    if (!gpuTexture && pixels == nullptr) {
        return SD_ERROR_INVALID_ARGUMENT;
    }

    Frame frame;
    frame.gpu_texture = std::move(gpuTexture);
    if (!frame.gpu_texture && pixels != nullptr) {
        frame.pixels = *pixels;
    }
    frame.is_nv12 = isNv12;
    frame.presentation_time = presentationTime;
    frame.enqueued_at = std::chrono::steady_clock::now();

    std::lock_guard<std::mutex> mftLock(mft_mutex_);
    if (!running_ || !transform_) {
        return SD_SUCCESS;
    }

    if (is_async_) {
        bool submitImmediately = false;
        {
            std::lock_guard<std::mutex> lock(mutex_);
            if (need_input_count_ > 0) {
                --need_input_count_;
                frame.queue_depth = 0;
                frame.queue_drop_count = dropped_frames_;
                submitImmediately = true;
            } else {
                if (pending_frame_.has_value()) {
                    ++dropped_frames_;
                }
                frame.queue_depth = 1;
                frame.queue_drop_count = dropped_frames_;
                pending_frame_ = std::move(frame);
            }
        }
        if (!submitImmediately) {
            return SD_SUCCESS;
        }
    } else {
        frame.queue_depth = 0;
        frame.queue_drop_count = dropped_frames_;
    }

    HRESULT hr = submit_frame_locked(std::move(frame));
    if (FAILED(hr) && used_hardware_ && encoded_frame_count_ == 0 && running_) {
        hr = try_fallback_encoder_locked();
    }
    if (FAILED(hr)) {
        LogHResult(L"EncoderManager: frame submission failed", hr);
        last_result_ = SD_ERROR_ENCODING;
        running_ = false;
        return SD_ERROR_ENCODING;
    }
    return SD_SUCCESS;
}

void EncoderManager::set_callback(
    SD_EncodedFrameCallback callback,
    void* userData)
{
    std::lock_guard<std::mutex> lock(mutex_);
    callback_ = callback;
    callback_user_data_ = callback == nullptr ? nullptr : userData;
}

void EncoderManager::on_mft_event(
    void* generatorPtr,
    void* eventPtr,
    long eventHr)
{
    if (!running_) {
        return;
    }

    std::lock_guard<std::mutex> mftLock(mft_mutex_);
    if (!running_ || !transform_ || generatorPtr != event_generator_.Get()) {
        return;
    }

    HRESULT hr = static_cast<HRESULT>(eventHr);
    if (SUCCEEDED(hr) && eventPtr != nullptr) {
        auto* event = static_cast<IMFMediaEvent*>(eventPtr);
        MediaEventType eventType = MEUnknown;
        hr = event->GetType(&eventType);
        if (SUCCEEDED(hr)) {
            if (eventType == METransformNeedInput) {
                std::optional<Frame> pending;
                {
                    std::lock_guard<std::mutex> lock(mutex_);
                    if (pending_frame_.has_value()) {
                        pending = std::move(pending_frame_);
                        pending_frame_.reset();
                    } else {
                        ++need_input_count_;
                    }
                }
                if (pending.has_value()) {
                    hr = submit_frame_locked(std::move(*pending));
                }
            } else if (eventType == METransformHaveOutput) {
                hr = drain_output_locked();
                if (FAILED(hr)) {
                    LogHResult(L"EncoderManager: async DrainOutput failed", hr);
                }
            } else if (eventType == MEError) {
                HRESULT eventStatus = S_OK;
                hr = event->GetStatus(&eventStatus);
                if (SUCCEEDED(hr)) {
                    hr = eventStatus;
                }
                LogHResult(L"EncoderManager: async MFT MEError", hr);
            }
        }
    }

    if (FAILED(hr) && used_hardware_ && encoded_frame_count_ == 0 && running_) {
        hr = try_fallback_encoder_locked();
    }
    if (FAILED(hr)) {
        LogHResult(L"EncoderManager: async event processing failed", hr);
        last_result_ = SD_ERROR_ENCODING;
        running_ = false;
    }
}

long EncoderManager::initialize_encoder_locked()
{
    const bool useSafeHardware =
        (fallback_stage_ == FallbackStage::SafeHardware);
    const bool tryHardware =
        (fallback_stage_ == FallbackStage::Primary ||
         fallback_stage_ == FallbackStage::SafeHardware);

    device_manager_.Reset();
    if (tryHardware && !useSafeHardware) {
        if (FAILED(CreateDxgiDeviceManager(shared_device_.Get(), device_manager_))) {
            device_manager_.Reset();
        }
    }

    is_async_ = false;
    used_hardware_ = false;
    HRESULT hr = CreateEncoder(
        width_,
        height_,
        fps_,
        tryHardware,
        useSafeHardware,
        useSafeHardware ? nullptr : device_manager_.Get(),
        transform_,
        is_async_,
        used_hardware_);
    using_dxgi_manager_ =
        used_hardware_ && !useSafeHardware && device_manager_ != nullptr;

    if (SUCCEEDED(hr)) {
        hr = transform_->ProcessMessage(
            MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
            0);
    }
    if (SUCCEEDED(hr)) {
        hr = transform_->ProcessMessage(
            MFT_MESSAGE_NOTIFY_START_OF_STREAM,
            0);
    }
    if (SUCCEEDED(hr) && is_async_) {
        hr = transform_->QueryInterface(IID_PPV_ARGS(&event_generator_));
        if (SUCCEEDED(hr) && bridge_) {
            ComPtr<MftEventCallback> callback;
            callback.Attach(new MftEventCallback(event_generator_, bridge_));
            event_callback_ = callback;
            hr = event_generator_->BeginGetEvent(event_callback_.Get(), nullptr);
        }
    }
    return hr;
}

void EncoderManager::teardown_encoder_locked()
{
    if (event_callback_) {
        static_cast<MftEventCallback*>(event_callback_.Get())->deactivate();
        event_callback_.Reset();
    }
    event_generator_.Reset();
    if (transform_) {
        transform_->ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
        transform_.Reset();
    }
    reusable_output_sample_.Reset();
    reusable_output_buffer_.Reset();
    fallback_staging_texture_.Reset();
    device_manager_.Reset();
    is_async_ = false;
    used_hardware_ = false;
    using_dxgi_manager_ = false;
}

long EncoderManager::try_fallback_encoder_locked()
{
    if (fallback_stage_ == FallbackStage::Primary) {
        fwprintf(
            stderr,
            L"EncoderManager: hardware MFT failed before output; retrying in safe mode\n");
        fflush(stderr);
        fallback_stage_ = FallbackStage::SafeHardware;
    } else if (fallback_stage_ == FallbackStage::SafeHardware) {
        fwprintf(
            stderr,
            L"EncoderManager: safe hardware MFT failed before output; falling back to software MFT\n");
        fflush(stderr);
        fallback_stage_ = FallbackStage::Software;
    } else {
        fallback_stage_ = FallbackStage::Exhausted;
        return E_FAIL;
    }

    teardown_encoder_locked();
    {
        std::lock_guard<std::mutex> lock(mutex_);
        need_input_count_ = 0;
        pending_frame_.reset();
        encode_timings_.clear();
    }

    HRESULT hr = initialize_encoder_locked();
    if (FAILED(hr) && fallback_stage_ == FallbackStage::SafeHardware) {
        fallback_stage_ = FallbackStage::Software;
        teardown_encoder_locked();
        hr = initialize_encoder_locked();
    }
    return hr;
}

long EncoderManager::submit_frame_locked(Frame&& frame)
{
    frame.dequeued_at = std::chrono::steady_clock::now();
    ComPtr<IMFSample> inputSample;
    HRESULT hr = CreateInputSample(
        frame.gpu_texture,
        frame.pixels,
        frame.is_nv12,
        using_dxgi_manager_,
        width_,
        height_,
        frame.presentation_time,
        fps_,
        fallback_staging_texture_,
        inputSample);
    if (FAILED(hr)) {
        return hr;
    }

    const auto encodeStartedAt = std::chrono::steady_clock::now();
    const auto encodeStartedWallClock = std::chrono::system_clock::now();
    hr = SubmitInput(
        transform_.Get(),
        inputSample.Get(),
        frame.presentation_time);
    if (hr == MF_E_NOTACCEPTING && !is_async_) {
        hr = drain_output_locked();
        if (SUCCEEDED(hr)) {
            hr = SubmitInput(
                transform_.Get(),
                inputSample.Get(),
                frame.presentation_time);
        }
    }
    if (hr == MF_E_NOTACCEPTING && is_async_) {
        return S_OK;
    }
    if (SUCCEEDED(hr)) {
        std::lock_guard<std::mutex> lock(mutex_);
        encode_timings_[frame.presentation_time] = {
            frame.enqueued_at,
            frame.dequeued_at,
            encodeStartedAt,
            encodeStartedWallClock,
            frame.queue_depth,
            frame.queue_drop_count};
    }
    if (SUCCEEDED(hr) && !is_async_) {
        hr = drain_output_locked();
    }
    return hr;
}

long EncoderManager::drain_output_locked()
{
    MFT_OUTPUT_STREAM_INFO streamInfo{};
    HRESULT hr = transform_->GetOutputStreamInfo(0, &streamInfo);
    if (FAILED(hr)) {
        return hr;
    }

    SD_EncodedFrameCallback callback = nullptr;
    void* userData = nullptr;
    {
        std::lock_guard<std::mutex> lock(mutex_);
        callback = callback_;
        userData = callback_user_data_;
    }

    for (;;) {
        ComPtr<IMFSample> outputSample;
        if ((streamInfo.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES) == 0) {
            if (!reusable_output_sample_ || !reusable_output_buffer_) {
                const DWORD sampleSize = std::max<DWORD>(
                    streamInfo.cbSize,
                    static_cast<DWORD>(std::max<uint64_t>(
                        1024 * 1024,
                        static_cast<uint64_t>(width_) * height_)));
                hr = MFCreateMemoryBuffer(sampleSize, &reusable_output_buffer_);
                if (SUCCEEDED(hr)) {
                    hr = MFCreateSample(&reusable_output_sample_);
                }
                if (SUCCEEDED(hr)) {
                    hr = reusable_output_sample_->AddBuffer(reusable_output_buffer_.Get());
                }
                if (FAILED(hr)) {
                    return hr;
                }
            } else {
                hr = reusable_output_buffer_->SetCurrentLength(0);
                if (FAILED(hr)) {
                    return hr;
                }
            }
            outputSample = reusable_output_sample_;
        }

        MFT_OUTPUT_DATA_BUFFER output{};
        output.dwStreamID = 0;
        output.pSample = outputSample.Get();
        DWORD status = 0;
        hr = transform_->ProcessOutput(0, 1, &output, &status);
        if (output.pEvents != nullptr) {
            output.pEvents->Release();
        }
        if (hr == MF_E_TRANSFORM_NEED_MORE_INPUT) {
            return S_OK;
        }
        if (hr == MF_E_TRANSFORM_STREAM_CHANGE) {
            bool updatedOutputType = false;
            for (DWORD typeIndex = 0;; ++typeIndex) {
                ComPtr<IMFMediaType> availableType;
                hr = transform_->GetOutputAvailableType(
                    0,
                    typeIndex,
                    &availableType);
                if (FAILED(hr)) {
                    break;
                }
                GUID subtype{};
                if (SUCCEEDED(availableType->GetGUID(MF_MT_SUBTYPE, &subtype)) &&
                    subtype == MFVideoFormat_H264) {
                    UINT64 frameSize = 0;
                    if (FAILED(availableType->GetUINT64(MF_MT_FRAME_SIZE, &frameSize))) {
                        availableType->SetUINT64(
                            MF_MT_FRAME_SIZE,
                            Pack2UINT32AsUINT64(width_, height_));
                    }
                    UINT64 frameRate = 0;
                    if (FAILED(availableType->GetUINT64(MF_MT_FRAME_RATE, &frameRate))) {
                        availableType->SetUINT64(
                            MF_MT_FRAME_RATE,
                            Pack2UINT32AsUINT64(fps_, 1));
                    }
                    if (SUCCEEDED(transform_->SetOutputType(0, availableType.Get(), 0))) {
                        updatedOutputType = true;
                        break;
                    }
                }
            }
            if (!updatedOutputType) {
                return FAILED(hr) ? hr : MF_E_INVALIDMEDIATYPE;
            }
            hr = transform_->GetOutputStreamInfo(0, &streamInfo);
            if (FAILED(hr)) {
                return hr;
            }
            reusable_output_sample_.Reset();
            reusable_output_buffer_.Reset();
            continue;
        }
        if (FAILED(hr)) {
            return hr;
        }

        if (output.pSample != nullptr &&
            output.pSample != outputSample.Get()) {
            outputSample.Reset();
            outputSample.Attach(output.pSample);
        } else if (!outputSample && output.pSample != nullptr) {
            outputSample.Attach(output.pSample);
        }
        if (outputSample && callback != nullptr) {
            ComPtr<IMFMediaBuffer> encodedBuffer;
            hr = outputSample->ConvertToContiguousBuffer(&encodedBuffer);
            if (FAILED(hr)) {
                return hr;
            }

            BYTE* bytes = nullptr;
            DWORD length = 0;
            hr = encodedBuffer->Lock(&bytes, nullptr, &length);
            if (FAILED(hr)) {
                return hr;
            }

            LONGLONG sampleTime = 0;
            outputSample->GetSampleTime(&sampleTime);
            UINT32 cleanPoint = FALSE;
            outputSample->GetUINT32(MFSampleExtension_CleanPoint, &cleanPoint);
            std::optional<EncodeTiming> timing;
            {
                std::lock_guard<std::mutex> lock(mutex_);
                const auto it = encode_timings_.find(sampleTime);
                if (it != encode_timings_.end()) {
                    timing = it->second;
                    encode_timings_.erase(it);
                }
            }
            if (timing.has_value() && FrameTraceEnabled()) {
                const auto encodeEndedAt = std::chrono::steady_clock::now();
                const auto encodeEndedWallClock =
                    std::chrono::system_clock::now();
                const auto monotonicMilliseconds = [](auto time) {
                    return std::chrono::duration<double, std::milli>(
                        time.time_since_epoch()).count();
                };
                const double queueWaitMilliseconds =
                    std::chrono::duration<double, std::milli>(
                        timing->dequeued_at -
                        timing->enqueued_at).count();
                const double prepareMilliseconds =
                    std::chrono::duration<double, std::milli>(
                        timing->encode_started_at -
                        timing->dequeued_at).count();
                const double encodeMilliseconds =
                    std::chrono::duration<double, std::milli>(
                        encodeEndedAt - timing->encode_started_at).count();
                const double encodeStartedUnixMilliseconds =
                    std::chrono::duration<double, std::milli>(
                        timing->encode_started_wall_clock.time_since_epoch()).count();
                const double encodeEndedUnixMilliseconds =
                    std::chrono::duration<double, std::milli>(
                        encodeEndedWallClock.time_since_epoch()).count();
                wchar_t trace[448]{};
                swprintf_s(
                    trace,
                    L"SlimeDisplayFrame stage=encoder capture_timestamp_100ns=%lld encode_start_monotonic_ms=%.3f encode_end_monotonic_ms=%.3f encode_start_unix_ms=%.3f encode_end_unix_ms=%.3f encoder_queue_wait_ms=%.3f input_prepare_ms=%.3f encode_ms=%.3f encoder_queue_depth_at_enqueue=%llu encoder_queue_drops=%llu\n",
                    sampleTime,
                    monotonicMilliseconds(timing->encode_started_at),
                    monotonicMilliseconds(encodeEndedAt),
                    encodeStartedUnixMilliseconds,
                    encodeEndedUnixMilliseconds,
                    queueWaitMilliseconds,
                    prepareMilliseconds,
                    encodeMilliseconds,
                    static_cast<unsigned long long>(timing->queue_depth),
                    static_cast<unsigned long long>(timing->queue_drop_count));
                OutputDebugStringW(trace);
            }
            try {
                callback(
                    bytes,
                    length,
                    sampleTime,
                    cleanPoint ? 1 : 0,
                    userData);
                ++encoded_frame_count_;
            } catch (...) {
                OutputDebugStringW(
                    L"EncoderManager: encoded-frame callback threw an exception.\n");
                encodedBuffer->Unlock();
                return E_FAIL;
            }

            const HRESULT unlockResult = encodedBuffer->Unlock();
            if (FAILED(unlockResult)) {
                return unlockResult;
            }
        }

        if ((output.dwStatus & MFT_OUTPUT_DATA_BUFFER_INCOMPLETE) == 0) {
            return S_OK;
        }
    }
}
