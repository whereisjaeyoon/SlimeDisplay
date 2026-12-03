import Foundation
import ScreenCaptureKit
import CoreMedia

final class ScreenCaptureManager:
    NSObject,
    SCStreamOutput,
    SCStreamDelegate
{
    private var stream: SCStream?
    private var previousCaptureCallbackMonotonicMs: Double?
    private var previousCaptureTimestamp100ns: Int64?
    private let frameTraceEnabled =
        ProcessInfo.processInfo.environment["SLIMEDISPLAY_FRAME_TRACE"]
            .map { $0 != "0" } ?? false

    var onFrame: ((CMSampleBuffer) -> Void)?

    func start(
        displayID: CGDirectDisplayID,
        width: Int,
        height: Int,
        fps: Int
    ) async throws {
        previousCaptureCallbackMonotonicMs = nil
        previousCaptureTimestamp100ns = nil

        let content = try await SCShareableContent
            .excludingDesktopWindows(
                false,
                onScreenWindowsOnly: true
            )

        guard let display = content.displays.first(
            where: { $0.displayID == displayID }
        ) else {
            throw SDError.displayNotFound
        }

        let filter = SCContentFilter(
            display: display,
            excludingWindows: []
        )

        let configuration = SCStreamConfiguration()

        configuration.width = width
        configuration.height = height

        configuration.minimumFrameInterval =
            CMTime(value: 1, timescale: Int32(fps))

        configuration.queueDepth = 3
        configuration.pixelFormat = kCVPixelFormatType_32BGRA
        if frameTraceEnabled {
            NSLog(
                "SlimeDisplayFrame stage=capture_config requested_fps=%ld minimum_frame_interval_ms=%.3f queue_depth=3",
                fps,
                1000.0 / Double(fps)
            )
        }

        let stream = SCStream(
            filter: filter,
            configuration: configuration,
            delegate: self
        )

        try stream.addStreamOutput(
            self,
            type: .screen,
            sampleHandlerQueue: DispatchQueue(label: "slimedisplay.capture")
        )

        self.stream = stream

        try await stream.startCapture()
    }

    func stop() async throws {
        guard let stream else { return }

        try await stream.stopCapture()
        self.stream = nil
        previousCaptureCallbackMonotonicMs = nil
        previousCaptureTimestamp100ns = nil
    }

    func stream(
        _ stream: SCStream,
        didOutputSampleBuffer sampleBuffer: CMSampleBuffer,
        of outputType: SCStreamOutputType
    ) {
        guard outputType == .screen else {
            return
        }

        let callbackStartedMonotonicMs = frameTraceEnabled
            ? ProcessInfo.processInfo.systemUptime * 1000
            : 0
        let callbackStartedUnixMs = frameTraceEnabled
            ? Date().timeIntervalSince1970 * 1000
            : 0
        let callbackIntervalMs = frameTraceEnabled
            ? previousCaptureCallbackMonotonicMs.map {
                callbackStartedMonotonicMs - $0
            }
            : nil
        if frameTraceEnabled {
            previousCaptureCallbackMonotonicMs = callbackStartedMonotonicMs
        }
        var callbackTimestamp100ns: Int64?
        var callbackStatus = "unknown"
        defer {
            if frameTraceEnabled {
                let timestamp = callbackTimestamp100ns.map {
                    String($0)
                } ?? "n/a"
                let interval = callbackIntervalMs.map {
                    String(format: "%.3f", $0)
                } ?? "n/a"
                let callbackDurationMs =
                    ProcessInfo.processInfo.systemUptime * 1000 -
                    callbackStartedMonotonicMs
                NSLog(
                    "SlimeDisplayFrame stage=capture_callback capture_timestamp_100ns=%@ frame_status=%@ capture_callback_entry_monotonic_ms=%.3f capture_callback_entry_unix_ms=%.3f capture_callback_interval_ms=%@ capture_callback_duration_ms=%.3f",
                    timestamp as NSString,
                    callbackStatus as NSString,
                    callbackStartedMonotonicMs,
                    callbackStartedUnixMs,
                    interval as NSString,
                    callbackDurationMs
                )
            }
        }

        guard sampleBuffer.isValid else {
            if frameTraceEnabled {
                callbackStatus = "invalid_sample"
            }
            return
        }

        guard let attachments = CMSampleBufferGetSampleAttachmentsArray(
            sampleBuffer,
            createIfNecessary: false
        ) as? [[SCStreamFrameInfo: Any]],
              let statusValue = attachments.first?[.status] as? Int,
              let frameStatus = SCFrameStatus(rawValue: statusValue) else {
            if frameTraceEnabled {
                callbackStatus = "status_unavailable"
            }
            return
        }
        if frameTraceEnabled {
            callbackStatus = String(describing: frameStatus)
        }

        let samplePresentationTime =
            CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        if frameTraceEnabled || frameStatus == .complete {
            if samplePresentationTime.isValid {
                let timestamp = CMTimeConvertScale(
                    samplePresentationTime,
                    timescale: 10_000_000,
                    method: .default
                )
                if timestamp.isValid {
                    callbackTimestamp100ns = timestamp.value
                }
            }
        }

        guard frameStatus == .complete else {
            return
        }
        let presentationTime = callbackTimestamp100ns
            ?? CMTimeConvertScale(
                samplePresentationTime,
                timescale: 10_000_000,
                method: .default
            ).value

        let captureCompletedMonotonicMs =
            ProcessInfo.processInfo.systemUptime * 1000
        let captureCompletedUnixMs =
            Date().timeIntervalSince1970 * 1000
        let captureIntervalMs = previousCaptureTimestamp100ns.map {
            Double(presentationTime - $0) / 10_000
        }
        previousCaptureTimestamp100ns = presentationTime

        if frameTraceEnabled {
            let interval = captureIntervalMs.map {
                String(format: "%.3f", $0)
            } ?? "n/a"
            NSLog(
                "SlimeDisplayFrame stage=capture capture_timestamp_100ns=%lld capture_completed_monotonic_ms=%.3f capture_completed_unix_ms=%.3f capture_interval_ms=%@ capture_stream_queue_depth=3",
                presentationTime,
                captureCompletedMonotonicMs,
                captureCompletedUnixMs,
                interval as NSString
            )
        }

        onFrame?(sampleBuffer)
    }

    func stream(
        _ stream: SCStream,
        didStopWithError error: Error
    ) {
        NSLog("ScreenCaptureKit stopped: %@", error.localizedDescription)
    }
}
