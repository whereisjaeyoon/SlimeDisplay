#import "SDAPI.h"
#import "SlimeDisplay_mac_core-Swift.h"

#include <memory>
#include <mutex>
#include <new>

struct SD_CallbackState {
    std::mutex mutex;
    SD_EncodedFrameCallback callback = nullptr;
    void* user_data = nullptr;
};

struct SD_Handle {
    SDManagerBridge* manager;
    std::shared_ptr<SD_CallbackState> callback_state;
};

SD_Result sd_create(SD_Handle** handle)
{
    if (handle == nullptr) {
        return SD_ERROR_INVALID_ARGUMENT;
    }

    *handle = nullptr;

    @try {
        SD_Handle* instance = new (std::nothrow) SD_Handle();

        if (instance == nullptr) {
            return SD_ERROR_INTERNAL;
        }

        try {
            instance->callback_state = std::make_shared<SD_CallbackState>();
        } catch (...) {
            delete instance;
            return SD_ERROR_INTERNAL;
        }

        instance->manager = [[SDManagerBridge alloc] init];

        if (instance->manager == nil) {
            delete instance;
            return SD_ERROR_INITIALIZATION;
        }

        *handle = instance;
        return SD_SUCCESS;

    } @catch (NSException* exception) {
        return SD_ERROR_INITIALIZATION;
    }
}

void sd_destroy(SD_Handle* handle)
{
    if (handle == nullptr) {
        return;
    }

    {
        std::lock_guard<std::mutex> lock(handle->callback_state->mutex);
        handle->callback_state->callback = nullptr;
        handle->callback_state->user_data = nullptr;
    }

    [handle->manager setEncodedFrameCallback:nil];
    [handle->manager destroyDisplay];

    handle->manager = nil;
    delete handle;
}

SD_Result sd_create_virtual_display(
    SD_Handle* handle,
    const SD_DisplayConfig* config)
{
    if (handle == nullptr || config == nullptr) {
        return SD_ERROR_INVALID_ARGUMENT;
    }

    if (config->width == 0 ||
        config->height == 0 ||
        config->fps == 0) {
        return SD_ERROR_INVALID_ARGUMENT;
    }

    int32_t result = [handle->manager
        createDisplay:config->width
        height:config->height
        fps:config->fps];

    return result == 0
        ? SD_SUCCESS
        : SD_ERROR_INITIALIZATION;
}

SD_Result sd_destroy_virtual_display(SD_Handle* handle)
{
    if (handle == nullptr) {
        return SD_ERROR_INVALID_ARGUMENT;
    }

    [handle->manager destroyDisplay];

    return SD_SUCCESS;
}

SD_Result sd_get_virtual_display_info(
    SD_Handle* handle,
    SD_DisplayInfo* info)
{
    if (handle == nullptr || info == nullptr) {
        return SD_ERROR_INVALID_ARGUMENT;
    }

    uint64_t displayID = [handle->manager getDisplayID];

    if (displayID == 0) {
        return SD_ERROR_INVALID_STATE;
    }

    info->id = displayID;
    info->width = [handle->manager getDisplayWidth];
    info->height = [handle->manager getDisplayHeight];
    info->refresh_rate = [handle->manager getDisplayFPS];

    return SD_SUCCESS;
}

SD_Result sd_start_capture(SD_Handle* handle)
{
    if (handle == nullptr) {
        return SD_ERROR_INVALID_ARGUMENT;
    }

    __block SD_Result result = SD_ERROR_CAPTURE;

    dispatch_semaphore_t semaphore =
        dispatch_semaphore_create(0);

    [handle->manager startCapture:^(int32_t status) {
        result = status == 0
            ? SD_SUCCESS
            : SD_ERROR_CAPTURE;

        dispatch_semaphore_signal(semaphore);
    }];

    dispatch_semaphore_wait(
        semaphore,
        DISPATCH_TIME_FOREVER
    );

    return result;
}

SD_Result sd_stop_capture(SD_Handle* handle)
{
    if (handle == nullptr) {
        return SD_ERROR_INVALID_ARGUMENT;
    }

    [handle->manager stopCapture];

    return SD_SUCCESS;
}

SD_Result sd_start_encoder(SD_Handle* handle)
{
    if (handle == nullptr) {
        return SD_ERROR_INVALID_ARGUMENT;
    }

    int32_t result = [handle->manager startEncoder];

    return result == 0
        ? SD_SUCCESS
        : SD_ERROR_ENCODING;
}

SD_Result sd_stop_encoder(SD_Handle* handle)
{
    if (handle == nullptr) {
        return SD_ERROR_INVALID_ARGUMENT;
    }

    [handle->manager stopEncoder];

    return SD_SUCCESS;
}

uint32_t sd_get_version(void)
{
    return 0;
}

SD_Result sd_set_encoded_frame_callback(
    SD_Handle* handle,
    SD_EncodedFrameCallback callback,
    void* user_data)
{
    if (handle == nullptr) {
        return SD_ERROR_INVALID_ARGUMENT;
    }

    const std::shared_ptr<SD_CallbackState> callbackState =
        handle->callback_state;
    {
        std::lock_guard<std::mutex> lock(callbackState->mutex);
        callbackState->callback = callback;
        callbackState->user_data = callback == nullptr ? nullptr : user_data;
    }

    if (callback == nullptr) {
        [handle->manager setEncodedFrameCallback:nil];
        return SD_SUCCESS;
    }

    [handle->manager setEncodedFrameCallback:^(
        NSData* data,
        int64_t presentationTime,
        int32_t isKeyframe) {
        if (data.length > UINT32_MAX) {
            return;
        }

        SD_EncodedFrameCallback frameCallback = nullptr;
        void* frameUserData = nullptr;
        {
            std::lock_guard<std::mutex> lock(callbackState->mutex);
            frameCallback = callbackState->callback;
            frameUserData = callbackState->user_data;
        }

        if (frameCallback != nullptr) {
            frameCallback(
                static_cast<const uint8_t*>(data.bytes),
                static_cast<uint32_t>(data.length),
                presentationTime,
                isKeyframe,
                frameUserData
            );
        }
    }];

    return SD_SUCCESS;
}
