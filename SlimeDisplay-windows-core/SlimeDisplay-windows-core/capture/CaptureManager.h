#pragma once

#include "slimedisplay_types.h"

#include <d3d11.h>
#include <wrl/client.h>

#include <atomic>
#include <condition_variable>
#include <cstdint>
#include <functional>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

class CaptureManager {
public:
    struct CapturedFrame {
        Microsoft::WRL::ComPtr<ID3D11Texture2D> gpu_texture;
        const std::vector<uint8_t>* cpu_pixels = nullptr;
        bool is_nv12 = false;
        int64_t presentation_time = 0;
    };

    using FrameCallback = std::function<void(const CapturedFrame&)>;

    ~CaptureManager();

    SD_Result start(
        const std::wstring& deviceName,
        uint32_t width,
        uint32_t height,
        uint32_t fps,
        ID3D11Device* sharedDevice,
        FrameCallback callback);
    SD_Result stop();

private:
    void run(
        std::wstring deviceName,
        uint32_t width,
        uint32_t height,
        uint32_t fps,
        Microsoft::WRL::ComPtr<ID3D11Device> sharedDevice,
        std::vector<uint8_t> pixels,
        FrameCallback callback);
    void signal_start(SD_Result result);

    std::atomic<bool> running_{false};
    std::atomic<SD_Result> last_result_{SD_SUCCESS};
    mutable std::mutex startup_mutex_;
    std::condition_variable startup_condition_;
    bool startup_complete_ = false;
    SD_Result startup_result_ = SD_ERROR_INITIALIZATION;
    std::thread worker_;
};
