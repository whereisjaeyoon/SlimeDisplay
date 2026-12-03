import Foundation
import ScreenCaptureKit
import CoreMedia

final class ScreenCaptureManager:
    NSObject,
    SCStreamOutput,
    SCStreamDelegate
{
    private var stream: SCStream?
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
        previousCaptureTimestamp100ns = nil
    }

    func stream(
        _ stream: SCStream,
        didOutputSampleBuffer sampleBuffer: CMSampleBuffer,
        of outputType: SCStreamOutputType
    ) {
        guard outputType == .screen,
              sampleBuffer.isValid else {
            return
        }

        guard let attachments = CMSampleBufferGetSampleAttachmentsArray(
            sampleBuffer,
            createIfNecessary: false
        ) as? [[SCStreamFrameInfo: Any]],
              let statusValue = attachments.first?[.status] as? Int,
              let frameStatus = SCFrameStatus(rawValue: statusValue),
              frameStatus == .complete else {
            return
        }

        let presentationTime = CMTimeConvertScale(
            CMSampleBufferGetPresentationTimeStamp(sampleBuffer),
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
