#pragma once

#include "slimedisplay.h"

#include <d3d11.h>
#include <wrl/client.h>

#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <deque>
#include <mutex>
#include <thread>
#include <vector>

class EncoderManager {
public:
    ~EncoderManager();

    SD_Result start(
        uint32_t width,
        uint32_t height,
        uint32_t fps,
        ID3D11Device* shared_device = nullptr);
    SD_Result stop();
    SD_Result enqueue_frame(
        Microsoft::WRL::ComPtr<ID3D11Texture2D> gpu_texture,
        const std::vector<uint8_t>* pixels,
        bool is_nv12,
        int64_t presentation_time);
    void set_callback(SD_EncodedFrameCallback callback, void* user_data);

private:
    struct Frame {
        Microsoft::WRL::ComPtr<ID3D11Texture2D> gpu_texture;
        std::vector<uint8_t> pixels;
        bool is_nv12 = false;
        int64_t presentation_time = 0;
        std::chrono::steady_clock::time_point enqueued_at{};
        std::chrono::steady_clock::time_point dequeued_at{};
        size_t queue_depth = 0;
        uint64_t queue_drop_count = 0;
    };

    void run(
        uint32_t width,
        uint32_t height,
        uint32_t fps,
        Microsoft::WRL::ComPtr<ID3D11Device> shared_device);
    long run_encode_loop(
        void* transformPtr,
        bool is_async,
        bool using_dxgi_manager,
        uint32_t width,
        uint32_t height,
        uint32_t fps,
        uint64_t& encoded_frame_count);
    void signal_start(SD_Result result);

    std::atomic<bool> running_{false};
    std::atomic<SD_Result> last_result_{SD_SUCCESS};
    mutable std::mutex mutex_;
    std::condition_variable condition_;
    std::deque<Frame> frames_;
    uint64_t dropped_frames_ = 0;
    SD_EncodedFrameCallback callback_ = nullptr;
    void* callback_user_data_ = nullptr;
    bool startup_complete_ = false;
    SD_Result startup_result_ = SD_ERROR_INITIALIZATION;
    std::thread worker_;
};
