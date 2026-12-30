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
#include <system_error>
#include <utility>

using Microsoft::WRL::ComPtr;

namespace {

constexpr size_t kMaximumQueuedFrames = 1;

struct TimerResolutionGuard {
    explicit TimerResolutionGuard(UINT periodMs = 1) noexcept
        : period_ms_(periodMs), active_(timeBeginPeriod(periodMs) == TIMERR_NOERROR) {}
    ~TimerResolutionGuard() {
        if (active_) {
            timeEndPeriod(period_ms_);
        }
    }
    TimerResolutionGuard(const TimerResolutionGuard&) = delete;
    TimerResolutionGuard& operator=(const TimerResolutionGuard&) = delete;

private:
    UINT period_ms_;
    bool active_;
};
struct EncodeTiming {
    std::chrono::steady_clock::time_point enqueued_at;
    std::chrono::steady_clock::time_point dequeued_at;
    std::chrono::steady_clock::time_point encode_started_at;
    std::chrono::system_clock::time_point encode_started_wall_clock;
    size_t queue_depth;
    uint64_t queue_drop_count;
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
    bool safeMode)
{
    ComPtr<ICodecAPI> codecApi;
    if (FAILED(transform->QueryInterface(
            __uuidof(ICodecAPI),
            reinterpret_cast<void**>(codecApi.GetAddressOf())))) {
        OutputDebugStringW(
            L"SlimeDisplay: encoder does not expose ICodecAPI; keyframe interval is unchanged.\n");
        return;
    }

    VARIANT value{};
    value.vt = VT_BOOL;
    value.boolVal = VARIANT_TRUE;
    codecApi->SetValue(&kLowLatencyCodecProperty, &value);

    value.boolVal = VARIANT_FALSE;
    codecApi->SetValue(&CODECAPI_AVEncH264CABACEnable, &value);

    value.vt = VT_UI4;
    value.ulVal = 0;
    codecApi->SetValue(&kBFrameCountCodecProperty, &value);

    // 0 optimizes for encoding speed / low latency (100 favors quality).
    value.ulVal = 0;
    codecApi->SetValue(&kQualityVsSpeedCodecProperty, &value);

    bool usingCbr = false;
    if (!safeMode) {
        value.ulVal = eAVEncCommonRateControlMode_LowDelayVBR;
        if (FAILED(codecApi->SetValue(&kRateControlModeCodecProperty, &value))) {
            value.ulVal = eAVEncCommonRateControlMode_CBR;
            if (SUCCEEDED(codecApi->SetValue(&kRateControlModeCodecProperty, &value))) {
                usingCbr = true;
            }
        }
    } else {
        value.ulVal = eAVEncCommonRateControlMode_CBR;
        if (SUCCEEDED(codecApi->SetValue(&kRateControlModeCodecProperty, &value))) {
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
    codecApi->SetValue(&CODECAPI_AVEncCommonMaxBitRate, &value);

    value.ulVal = (std::max)(fps * 5, 1u);
    const HRESULT keyframeIntervalResult = codecApi->SetValue(
        &CODECAPI_AVEncVideoMaxKeyframeDistance,
        &value);
    if (FAILED(keyframeIntervalResult)) {
        OutputDebugStringW(
            L"SlimeDisplay: encoder did not accept the maximum keyframe interval.\n");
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
        ApplyCodecSettings(transform, fps, kAverageBitRate, kMaxBitRate, safeMode);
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
        ApplyCodecSettings(transform, fps, kAverageBitRate, kMaxBitRate, safeMode);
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

HRESULT DrainOutput(
    IMFTransform* transform,
    uint32_t width,
    uint32_t height,
    uint32_t fps,
    std::map<int64_t, EncodeTiming>& encodeTimings,
    SD_EncodedFrameCallback callback,
    void* userData,
    uint64_t& encodedFrameCount)
{
    MFT_OUTPUT_STREAM_INFO streamInfo{};
    HRESULT hr = transform->GetOutputStreamInfo(0, &streamInfo);
    if (FAILED(hr)) {
        return hr;
    }

    ComPtr<IMFSample> reusableSample;
    ComPtr<IMFMediaBuffer> reusableBuffer;

    for (;;) {
        ComPtr<IMFSample> outputSample;
        if ((streamInfo.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES) == 0) {
            if (!reusableSample || !reusableBuffer) {
                const DWORD sampleSize = std::max<DWORD>(
                    streamInfo.cbSize,
                    static_cast<DWORD>(std::max<uint64_t>(
                        1024 * 1024,
                        static_cast<uint64_t>(width) * height)));
                hr = MFCreateMemoryBuffer(sampleSize, &reusableBuffer);
                if (SUCCEEDED(hr)) {
                    hr = MFCreateSample(&reusableSample);
                }
                if (SUCCEEDED(hr)) {
                    hr = reusableSample->AddBuffer(reusableBuffer.Get());
                }
                if (FAILED(hr)) {
                    return hr;
                }
            } else {
                hr = reusableBuffer->SetCurrentLength(0);
                if (FAILED(hr)) {
                    return hr;
                }
            }
            outputSample = reusableSample;
        }

        MFT_OUTPUT_DATA_BUFFER output{};
        output.dwStreamID = 0;
        output.pSample = outputSample.Get();
        DWORD status = 0;
        hr = transform->ProcessOutput(0, 1, &output, &status);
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
                hr = transform->GetOutputAvailableType(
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
                            Pack2UINT32AsUINT64(width, height));
                    }
                    UINT64 frameRate = 0;
                    if (FAILED(availableType->GetUINT64(MF_MT_FRAME_RATE, &frameRate))) {
                        availableType->SetUINT64(
                            MF_MT_FRAME_RATE,
                            Pack2UINT32AsUINT64(fps, 1));
                    }
                    if (SUCCEEDED(transform->SetOutputType(0, availableType.Get(), 0))) {
                        updatedOutputType = true;
                        break;
                    }
                }
            }
            if (!updatedOutputType) {
                return FAILED(hr) ? hr : MF_E_INVALIDMEDIATYPE;
            }
            hr = transform->GetOutputStreamInfo(0, &streamInfo);
            if (FAILED(hr)) {
                return hr;
            }
            reusableSample.Reset();
            reusableBuffer.Reset();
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
            const auto timing = encodeTimings.find(sampleTime);
            if (timing != encodeTimings.end()) {
                const auto encodeEndedAt = std::chrono::steady_clock::now();
                const auto encodeEndedWallClock =
                    std::chrono::system_clock::now();
                if (FrameTraceEnabled()) {
                    const auto monotonicMilliseconds = [](auto time) {
                        return std::chrono::duration<double, std::milli>(
                            time.time_since_epoch()).count();
                    };
                    const double queueWaitMilliseconds =
                        std::chrono::duration<double, std::milli>(
                            timing->second.dequeued_at -
                            timing->second.enqueued_at).count();
                    const double prepareMilliseconds =
                        std::chrono::duration<double, std::milli>(
                            timing->second.encode_started_at -
                            timing->second.dequeued_at).count();
                    const double encodeMilliseconds =
                        std::chrono::duration<double, std::milli>(
                            encodeEndedAt - timing->second.encode_started_at).count();
                    const double encodeStartedUnixMilliseconds =
                        std::chrono::duration<double, std::milli>(
                            timing->second.encode_started_wall_clock.time_since_epoch()).count();
                    const double encodeEndedUnixMilliseconds =
                        std::chrono::duration<double, std::milli>(
                            encodeEndedWallClock.time_since_epoch()).count();
                    wchar_t trace[448]{};
                    swprintf_s(
                        trace,
                        L"SlimeDisplayFrame stage=encoder capture_timestamp_100ns=%lld encode_start_monotonic_ms=%.3f encode_end_monotonic_ms=%.3f encode_start_unix_ms=%.3f encode_end_unix_ms=%.3f encoder_queue_wait_ms=%.3f input_prepare_ms=%.3f encode_ms=%.3f encoder_queue_depth_at_enqueue=%llu encoder_queue_drops=%llu\n",
                        sampleTime,
                        monotonicMilliseconds(timing->second.encode_started_at),
                        monotonicMilliseconds(encodeEndedAt),
                        encodeStartedUnixMilliseconds,
                        encodeEndedUnixMilliseconds,
                        queueWaitMilliseconds,
                        prepareMilliseconds,
                        encodeMilliseconds,
                        static_cast<unsigned long long>(timing->second.queue_depth),
                        static_cast<unsigned long long>(timing->second.queue_drop_count));
                    OutputDebugStringW(trace);
                }
                encodeTimings.erase(timing);
            }
            try {
                callback(
                    bytes,
                    length,
                    sampleTime,
                    cleanPoint ? 1 : 0,
                    userData);
                ++encodedFrameCount;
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
    if (worker_.joinable()) {
        worker_.join();
    }

    {
        std::lock_guard<std::mutex> lock(mutex_);
        startup_complete_ = false;
        startup_result_ = SD_ERROR_INITIALIZATION;
        frames_.clear();
        dropped_frames_ = 0;
    }
    last_result_ = SD_SUCCESS;
    running_ = true;
    try {
        worker_ = std::thread(
            &EncoderManager::run,
            this,
            width,
            height,
            fps,
            ComPtr<ID3D11Device>(sharedDevice));
    } catch (const std::system_error&) {
        running_ = false;
        return SD_ERROR_INITIALIZATION;
    } catch (...) {
        running_ = false;
        throw;
    }

    std::unique_lock<std::mutex> lock(mutex_);
    condition_.wait(lock, [this] { return startup_complete_; });
    const SD_Result result = startup_result_;
    lock.unlock();
    if (result != SD_SUCCESS && worker_.joinable()) {
        worker_.join();
    }
    return result;
}

SD_Result EncoderManager::stop()
{
    running_ = false;
    condition_.notify_all();
    if (worker_.joinable()) {
        if (worker_.get_id() == std::this_thread::get_id()) {
            return SD_ERROR_INVALID_STATE;
        }
        worker_.join();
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

    Frame queuedFrame;
    queuedFrame.gpu_texture = std::move(gpuTexture);
    if (!queuedFrame.gpu_texture && pixels != nullptr) {
        queuedFrame.pixels = *pixels;
    }
    queuedFrame.is_nv12 = isNv12;
    queuedFrame.presentation_time = presentationTime;
    {
        std::lock_guard<std::mutex> lock(mutex_);
        if (!running_) {
            return SD_SUCCESS;
        }
        if (frames_.size() >= kMaximumQueuedFrames) {
            frames_.pop_front();
            ++dropped_frames_;
        }
        queuedFrame.enqueued_at = std::chrono::steady_clock::now();
        queuedFrame.queue_depth = frames_.size() + 1;
        queuedFrame.queue_drop_count = dropped_frames_;
        frames_.push_back(std::move(queuedFrame));
    }
    condition_.notify_one();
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

void EncoderManager::signal_start(SD_Result result)
{
    if (result != SD_SUCCESS) {
        last_result_ = result;
    }
    {
        std::lock_guard<std::mutex> lock(mutex_);
        startup_result_ = result;
        startup_complete_ = true;
    }
    condition_.notify_all();
}

void EncoderManager::run(
    uint32_t width,
    uint32_t height,
    uint32_t fps,
    ComPtr<ID3D11Device> sharedDevice)
{
    TimerResolutionGuard timerResolutionGuard;
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    const HRESULT comResult = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    const bool uninitializeCom = SUCCEEDED(comResult);
    if (FAILED(comResult) && comResult != RPC_E_CHANGED_MODE) {
        running_ = false;
        signal_start(SD_ERROR_INITIALIZATION);
        return;
    }

    HRESULT hr = MFStartup(MF_VERSION, MFSTARTUP_FULL);
    const bool mediaFoundationStarted = SUCCEEDED(hr);
    if (!mediaFoundationStarted) {
        running_ = false;
        signal_start(SD_ERROR_INITIALIZATION);
        if (uninitializeCom) {
            CoUninitialize();
        }
        return;
    }

    ComPtr<IMFTransform> transform;
    ComPtr<IMFDXGIDeviceManager> deviceManager;
    bool isAsync = false;
    bool usedHardware = false;
    const bool allowHardware = !ForceSoftwareEncoderEnabled();
    const bool forceSafeHardware = ForceSafeHardwareEncoderEnabled();
    if (allowHardware &&
        !forceSafeHardware &&
        FAILED(CreateDxgiDeviceManager(sharedDevice.Get(), deviceManager))) {
        deviceManager.Reset();
    }
    hr = CreateEncoder(
        width,
        height,
        fps,
        allowHardware,
        forceSafeHardware,
        forceSafeHardware ? nullptr : deviceManager.Get(),
        transform,
        isAsync,
        usedHardware);
    bool usingDxgiManager =
        usedHardware && !forceSafeHardware && deviceManager != nullptr;
    if (SUCCEEDED(hr)) {
        hr = transform->ProcessMessage(
            MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
            0);
    }
    if (SUCCEEDED(hr)) {
        hr = transform->ProcessMessage(
            MFT_MESSAGE_NOTIFY_START_OF_STREAM,
            0);
    }

    if (FAILED(hr)) {
        LogHResult(L"EncoderManager: failed to initialize MFT", hr);
        running_ = false;
        signal_start(ToResult(hr));
        transform.Reset();
        deviceManager.Reset();
        MFShutdown();
        if (uninitializeCom) {
            CoUninitialize();
        }
        return;
    }
    signal_start(SD_SUCCESS);

    uint64_t encodedFrameCount = 0;
    hr = run_encode_loop(
        transform.Get(),
        isAsync,
        usingDxgiManager,
        width,
        height,
        fps,
        encodedFrameCount);

    // If a hardware MFT accepted configuration but failed before emitting any
    // frame (e.g. Intel QSV MFT rejecting D3D_MANAGER or LowDelayVBR), first
    // retry the hardware MFT in safe mode (without D3D_MANAGER / rate overrides),
    // then fall back to software MFT only if hardware still fails.
    if (FAILED(hr) && usedHardware && encodedFrameCount == 0 && running_) {
        fwprintf(stderr, L"EncoderManager: hardware MFT failed before output (hr=0x%08lX); retrying in safe mode\n", static_cast<unsigned long>(hr));
        fflush(stderr);
        LogHResult(
            L"EncoderManager: hardware MFT failed before output; retrying hardware MFT in safe mode",
            hr);
        transform->ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
        transform.Reset();
        deviceManager.Reset();
        isAsync = false;
        usedHardware = false;
        hr = CreateEncoder(
            width,
            height,
            fps,
            true,
            true,
            nullptr,
            transform,
            isAsync,
            usedHardware);
        if (SUCCEEDED(hr) && usedHardware) {
            if (SUCCEEDED(hr)) {
                hr = transform->ProcessMessage(
                    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
                    0);
            }
            if (SUCCEEDED(hr)) {
                hr = transform->ProcessMessage(
                    MFT_MESSAGE_NOTIFY_START_OF_STREAM,
                    0);
            }
            if (SUCCEEDED(hr)) {
                usingDxgiManager = false;
                hr = run_encode_loop(
                    transform.Get(),
                    isAsync,
                    usingDxgiManager,
                    width,
                    height,
                    fps,
                    encodedFrameCount);
            }
        } else {
            hr = E_FAIL;
        }
    }

    if (FAILED(hr) && usedHardware && encodedFrameCount == 0 && running_) {
        fwprintf(stderr, L"EncoderManager: safe hardware MFT failed before output (hr=0x%08lX); falling back to software MFT\n", static_cast<unsigned long>(hr));
        fflush(stderr);
        LogHResult(
            L"EncoderManager: safe hardware MFT failed before output; falling back to software MFT",
            hr);
        if (transform) {
            transform->ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            transform.Reset();
        }
        isAsync = false;
        usedHardware = false;
        hr = CreateEncoder(
            width,
            height,
            fps,
            false,
            false,
            nullptr,
            transform,
            isAsync,
            usedHardware);
        if (SUCCEEDED(hr)) {
            hr = transform->ProcessMessage(
                MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
                0);
        }
        if (SUCCEEDED(hr)) {
            hr = transform->ProcessMessage(
                MFT_MESSAGE_NOTIFY_START_OF_STREAM,
                0);
        }
        if (SUCCEEDED(hr)) {
            usingDxgiManager = false;
            hr = run_encode_loop(
                transform.Get(),
                isAsync,
                usingDxgiManager,
                width,
                height,
                fps,
                encodedFrameCount);
        }
    }

    if (FAILED(hr)) {
        LogHResult(
            L"EncoderManager: Media Foundation frame processing failed",
            hr);
        last_result_ = SD_ERROR_ENCODING;
        running_ = false;
        std::lock_guard<std::mutex> lock(mutex_);
        frames_.clear();
    }
    if (transform) {
        transform->ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
        transform.Reset();
    }
    deviceManager.Reset();
    MFShutdown();
    if (uninitializeCom) {
        CoUninitialize();
    }
}

long EncoderManager::run_encode_loop(
    void* transformPtr,
    bool isAsync,
    bool usingDxgiManager,
    uint32_t width,
    uint32_t height,
    uint32_t fps,
    uint64_t& encodedFrameCount)
{
    auto* transform = static_cast<IMFTransform*>(transformPtr);
    HRESULT hr = S_OK;
    std::map<int64_t, EncodeTiming> encodeTimings;
    ComPtr<ID3D11Texture2D> fallbackStagingTexture;
    if (isAsync) {
        ComPtr<IMFMediaEventGenerator> eventGenerator;
        hr = transform->QueryInterface(IID_PPV_ARGS(&eventGenerator));
        bool needInput = false;
        bool drainSent = false;
        bool drainComplete = false;

        while (SUCCEEDED(hr) && !drainComplete) {
            bool receivedEvent = false;
            for (;;) {
                ComPtr<IMFMediaEvent> event;
                const HRESULT eventResult = eventGenerator->GetEvent(
                    MF_EVENT_FLAG_NO_WAIT,
                    &event);
                if (eventResult == MF_E_NO_EVENTS_AVAILABLE) {
                    break;
                }
                if (FAILED(eventResult)) {
                    hr = eventResult;
                    break;
                }
                receivedEvent = true;

                MediaEventType eventType;
                hr = event->GetType(&eventType);
                if (FAILED(hr)) {
                    break;
                }
                if (eventType == METransformNeedInput) {
                    needInput = true;
                } else if (eventType == METransformHaveOutput) {
                    SD_EncodedFrameCallback callback;
                    void* userData;
                    {
                        std::lock_guard<std::mutex> lock(mutex_);
                        callback = callback_;
                        userData = callback_user_data_;
                    }
                    hr = DrainOutput(
                        transform,
                        width,
                        height,
                        fps,
                        encodeTimings,
                        callback,
                        userData,
                        encodedFrameCount);
                    if (FAILED(hr)) {
                        LogHResult(L"EncoderManager: async DrainOutput failed", hr);
                        break;
                    }
                } else if (eventType == METransformDrainComplete) {
                    drainComplete = true;
                } else if (eventType == MEError) {
                    HRESULT eventStatus = S_OK;
                    hr = event->GetStatus(&eventStatus);
                    if (SUCCEEDED(hr)) {
                        hr = eventStatus;
                    }
                    LogHResult(L"EncoderManager: async MFT MEError", hr);
                    break;
                }
            }
            if (FAILED(hr) || drainComplete) {
                break;
            }

            Frame frame;
            bool haveFrame = false;
            {
                std::lock_guard<std::mutex> lock(mutex_);
                if (needInput && !frames_.empty()) {
                    frame = std::move(frames_.front());
                    frames_.pop_front();
                    frame.dequeued_at = std::chrono::steady_clock::now();
                    haveFrame = true;
                    needInput = false;
                }
            }
            if (haveFrame) {
                ComPtr<IMFSample> inputSample;
                hr = CreateInputSample(
                    frame.gpu_texture,
                    frame.pixels,
                    frame.is_nv12,
                    usingDxgiManager,
                    width,
                    height,
                    frame.presentation_time,
                    fps,
                    fallbackStagingTexture,
                    inputSample);
                const auto encodeStartedAt = std::chrono::steady_clock::now();
                const auto encodeStartedWallClock =
                    std::chrono::system_clock::now();
                if (SUCCEEDED(hr)) {
                    hr = SubmitInput(
                        transform,
                        inputSample.Get(),
                        frame.presentation_time);
                    if (SUCCEEDED(hr)) {
                        encodeTimings[frame.presentation_time] = {
                            frame.enqueued_at,
                            frame.dequeued_at,
                            encodeStartedAt,
                            encodeStartedWallClock,
                            frame.queue_depth,
                            frame.queue_drop_count};
                    }
                }
                if (hr == MF_E_NOTACCEPTING) {
                    hr = S_OK;
                    needInput = false;
                }
                if (FAILED(hr)) {
                    break;
                }
            }

            bool queueEmpty = false;
            {
                std::lock_guard<std::mutex> lock(mutex_);
                queueEmpty = frames_.empty();
            }
            if (!running_ && queueEmpty && !drainSent) {
                hr = transform->ProcessMessage(
                    MFT_MESSAGE_NOTIFY_END_OF_STREAM,
                    0);
                if (SUCCEEDED(hr)) {
                    hr = transform->ProcessMessage(
                        MFT_MESSAGE_COMMAND_DRAIN,
                        0);
                }
                drainSent = SUCCEEDED(hr);
            }

            if (SUCCEEDED(hr) && !receivedEvent && !haveFrame) {
                std::unique_lock<std::mutex> lock(mutex_);
                condition_.wait_for(
                    lock,
                    std::chrono::milliseconds(1),
                    [this, needInput] {
                        return !running_ || (needInput && !frames_.empty());
                    });
            }
        }
    } else {
        for (;;) {
            Frame frame;
            {
                std::unique_lock<std::mutex> lock(mutex_);
                condition_.wait(lock, [this] {
                    return !running_ || !frames_.empty();
                });
                if (!running_ && frames_.empty()) {
                    break;
                }
                frame = std::move(frames_.front());
                frames_.pop_front();
                frame.dequeued_at = std::chrono::steady_clock::now();
            }

            ComPtr<IMFSample> inputSample;
            hr = CreateInputSample(
                frame.gpu_texture,
                frame.pixels,
                frame.is_nv12,
                usingDxgiManager,
                width,
                height,
                frame.presentation_time,
                fps,
                fallbackStagingTexture,
                inputSample);
            if (SUCCEEDED(hr)) {
                const auto encodeStartedAt = std::chrono::steady_clock::now();
                const auto encodeStartedWallClock =
                    std::chrono::system_clock::now();
                hr = SubmitInput(
                    transform,
                    inputSample.Get(),
                    frame.presentation_time);
                if (SUCCEEDED(hr)) {
                    encodeTimings[frame.presentation_time] = {
                        frame.enqueued_at,
                        frame.dequeued_at,
                        encodeStartedAt,
                        encodeStartedWallClock,
                        frame.queue_depth,
                        frame.queue_drop_count};
                }
            }
            if (hr == MF_E_NOTACCEPTING) {
                SD_EncodedFrameCallback callback;
                void* userData;
                {
                    std::lock_guard<std::mutex> lock(mutex_);
                    callback = callback_;
                    userData = callback_user_data_;
                }
                hr = DrainOutput(
                    transform,
                    width,
                    height,
                    fps,
                    encodeTimings,
                    callback,
                    userData,
                    encodedFrameCount);
                if (SUCCEEDED(hr)) {
                    const auto encodeStartedAt = std::chrono::steady_clock::now();
                    const auto encodeStartedWallClock =
                        std::chrono::system_clock::now();
                    hr = SubmitInput(
                        transform,
                        inputSample.Get(),
                        frame.presentation_time);
                    if (SUCCEEDED(hr)) {
                        encodeTimings[frame.presentation_time] = {
                            frame.enqueued_at,
                            frame.dequeued_at,
                            encodeStartedAt,
                            encodeStartedWallClock,
                            frame.queue_depth,
                            frame.queue_drop_count};
                    }
                }
            }
            if (SUCCEEDED(hr)) {
                SD_EncodedFrameCallback callback;
                void* userData;
                {
                    std::lock_guard<std::mutex> lock(mutex_);
                    callback = callback_;
                    userData = callback_user_data_;
                }
                hr = DrainOutput(
                    transform,
                    width,
                    height,
                    fps,
                    encodeTimings,
                    callback,
                    userData,
                    encodedFrameCount);
            }
            if (FAILED(hr)) {
                LogHResult(L"EncoderManager: sync MFT frame processing failed", hr);
                break;
            }
        }

        if (SUCCEEDED(hr)) {
            transform->ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            transform->ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
            SD_EncodedFrameCallback callback;
            void* userData;
            {
                std::lock_guard<std::mutex> lock(mutex_);
                callback = callback_;
                userData = callback_user_data_;
            }
            const HRESULT drainResult = DrainOutput(
                transform,
                width,
                height,
                fps,
                encodeTimings,
                callback,
                userData,
                encodedFrameCount);
            if (FAILED(drainResult)) {
                hr = drainResult;
            }
        }
    }

    return hr;
}
