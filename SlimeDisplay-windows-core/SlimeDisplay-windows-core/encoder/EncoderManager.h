#pragma once

#include "slimedisplay.h"

#include <d3d11.h>
#include <mfobjects.h>
#include <mfidl.h>
#include <mftransform.h>
#include <wrl/client.h>

#include <atomic>
#include <chrono>
#include <cstdint>
#include <map>
#include <memory>
#include <mutex>
#include <optional>
#include <vector>

class EncoderManager {
public:
    struct MftBridge;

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

    void on_mft_event(void* generator_ptr, void* event_ptr, long event_hr);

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

    struct EncodeTiming {
        std::chrono::steady_clock::time_point enqueued_at;
        std::chrono::steady_clock::time_point dequeued_at;
        std::chrono::steady_clock::time_point encode_started_at;
        std::chrono::system_clock::time_point encode_started_wall_clock;
        size_t queue_depth = 0;
        uint64_t queue_drop_count = 0;
    };

    enum class FallbackStage {
        Primary,
        SafeHardware,
        Software,
        Exhausted,
    };

    long initialize_encoder_locked();
    long submit_frame_locked(Frame&& frame);
    long drain_output_locked();
    long try_fallback_encoder_locked();
    void teardown_encoder_locked();

    std::atomic<bool> running_{false};
    std::atomic<SD_Result> last_result_{SD_SUCCESS};
    std::mutex mft_mutex_;
    mutable std::mutex mutex_;
    std::optional<Frame> pending_frame_;
    uint32_t need_input_count_ = 0;
    uint64_t dropped_frames_ = 0;
    SD_EncodedFrameCallback callback_ = nullptr;
    void* callback_user_data_ = nullptr;

    uint32_t width_ = 0;
    uint32_t height_ = 0;
    uint32_t fps_ = 0;
    Microsoft::WRL::ComPtr<ID3D11Device> shared_device_;
    Microsoft::WRL::ComPtr<IMFDXGIDeviceManager> device_manager_;
    Microsoft::WRL::ComPtr<IMFTransform> transform_;
    Microsoft::WRL::ComPtr<IMFMediaEventGenerator> event_generator_;
    Microsoft::WRL::ComPtr<IMFAsyncCallback> event_callback_;
    Microsoft::WRL::ComPtr<IMFSample> reusable_output_sample_;
    Microsoft::WRL::ComPtr<IMFMediaBuffer> reusable_output_buffer_;
    Microsoft::WRL::ComPtr<ID3D11Texture2D> fallback_staging_texture_;
    std::shared_ptr<MftBridge> bridge_;
    std::map<int64_t, EncodeTiming> encode_timings_;
    uint64_t encoded_frame_count_ = 0;
    FallbackStage fallback_stage_ = FallbackStage::Primary;
    bool is_async_ = false;
    bool used_hardware_ = false;
    bool using_dxgi_manager_ = false;
    bool allow_hardware_ = true;
    bool force_safe_hardware_ = false;
    bool uninitialize_com_ = false;
    bool mf_started_ = false;
    bool timer_period_active_ = false;
};
