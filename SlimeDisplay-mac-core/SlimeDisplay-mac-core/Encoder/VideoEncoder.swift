import Foundation
import VideoToolbox
import CoreMedia
import CoreVideo

struct H264CodecConfiguration: Equatable {
    let sps: Data
    let pps: Data
    let nalUnitHeaderLength: Int32
}

struct H264EncodedFrame {
    let data: Data
    let presentationTime: CMTime
    let isKeyframe: Bool
    let codecConfiguration: H264CodecConfiguration
}

private struct VideoFrameTiming {
    let encodeStartedMonotonicMs: Double
    let encodeStartedUnixMs: Double
    let inFlightAtSubmit: Int
    let submissionDropsAtSubmit: UInt64
}

final class VideoEncoder {

    private var session: VTCompressionSession?
    private var codecConfiguration: H264CodecConfiguration?
    private let timingLock = NSLock()
    private var pendingTimings: [Int64: VideoFrameTiming] = [:]
    private var submissionDrops: UInt64 = 0
    private let frameTraceEnabled =
        ProcessInfo.processInfo.environment["SLIMEDISPLAY_FRAME_TRACE"]
            .map { $0 != "0" } ?? false

    var onEncodedFrame: ((H264EncodedFrame) -> Void)?

    func start(
        width: Int,
        height: Int,
        fps: Int
    ) throws {

        guard session == nil else {
            throw SDError.invalidState
        }
        codecConfiguration = nil
        timingLock.lock()
        pendingTimings.removeAll()
        submissionDrops = 0
        timingLock.unlock()

        let callback: VTCompressionOutputCallback = {
            refcon,
            frameRefcon,
            status,
            infoFlags,
            sampleBuffer in

            guard status == noErr else {
                NSLog("VideoToolbox encode callback failed: %d", status)
                return
            }

            guard let sampleBuffer,
                  CMSampleBufferDataIsReady(sampleBuffer),
                  let refcon else {
                return
            }

            let encoder = Unmanaged<VideoEncoder>
                .fromOpaque(refcon)
                .takeUnretainedValue()

            encoder.handleEncodedFrame(sampleBuffer)
        }

        func createSession(_ specification: CFDictionary?) -> OSStatus {
            VTCompressionSessionCreate(
                allocator: kCFAllocatorDefault,
                width: Int32(width),
                height: Int32(height),
                codecType: kCMVideoCodecType_H264,
                encoderSpecification: specification,
                imageBufferAttributes: nil,
                compressedDataAllocator: nil,
                outputCallback: callback,
                refcon: UnsafeMutableRawPointer(
                    Unmanaged.passUnretained(self).toOpaque()
                ),
                compressionSessionOut: &self.session
            )
        }

        let lowLatencySpecification = [
            kVTVideoEncoderSpecification_EnableLowLatencyRateControl: kCFBooleanTrue
        ] as CFDictionary

        var result = createSession(lowLatencySpecification)
        if result != noErr {
            NSLog("VideoToolbox low-latency rate control unavailable: %d", result)
            self.session = nil
            result = createSession(nil)
        }

        guard result == noErr, let session else {
            throw SDError.encodingFailed
        }

        VTSessionSetProperty(
            session,
            key: kVTCompressionPropertyKey_RealTime,
            value: kCFBooleanTrue
        )

        VTSessionSetProperty(
            session,
            key: kVTCompressionPropertyKey_AllowFrameReordering,
            value: kCFBooleanFalse
        )

        VTSessionSetProperty(
            session,
            key: kVTCompressionPropertyKey_ProfileLevel,
            value: kVTProfileLevel_H264_ConstrainedBaseline_AutoLevel
        )

        VTSessionSetProperty(
            session,
            key: kVTCompressionPropertyKey_ExpectedFrameRate,
            value: fps as CFNumber
        )

        let keyframeInterval = max(fps * 2, 1) as CFNumber
        let keyframeStatus = VTSessionSetProperty(
            session,
            key: kVTCompressionPropertyKey_MaxKeyFrameInterval,
            value: keyframeInterval
        )
        if keyframeStatus != noErr {
            NSLog("VideoToolbox could not set the maximum keyframe interval: %d", keyframeStatus)
        }

        // Cap the bitrate so busy screens do not produce bursts that queue up
        // on the network. Tune against measurements.
        let averageBitRate = 10_000_000
        let bitRateStatus = VTSessionSetProperty(
            session,
            key: kVTCompressionPropertyKey_AverageBitRate,
            value: averageBitRate as CFNumber
        )
        if bitRateStatus != noErr {
            NSLog("VideoToolbox could not set the average bitrate: %d", bitRateStatus)
        }

        // Hard limit: 1.5x the average, as [bytes, seconds].
        let dataRateLimits = [averageBitRate * 3 / 2 / 8, 1] as CFArray
        let dataRateStatus = VTSessionSetProperty(
            session,
            key: kVTCompressionPropertyKey_DataRateLimits,
            value: dataRateLimits
        )
        if dataRateStatus != noErr {
            NSLog("VideoToolbox could not set the data rate limit: %d", dataRateStatus)
        }

        let frameDelayStatus = VTSessionSetProperty(
            session,
            key: kVTCompressionPropertyKey_MaxFrameDelayCount,
            value: 0 as CFNumber
        )
        if frameDelayStatus != noErr {
            NSLog("VideoToolbox could not set the maximum frame delay: %d", frameDelayStatus)
        }

        VTCompressionSessionPrepareToEncodeFrames(session)
    }

    func encode(_ sampleBuffer: CMSampleBuffer) throws {

        guard let session,
              let imageBuffer =
                CMSampleBufferGetImageBuffer(sampleBuffer) else {
            throw SDError.invalidState
        }

        let pts = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        let presentationTime100ns = CMTimeConvertScale(
            pts,
            timescale: 10_000_000,
            method: .default
        ).value
        let encodeStartedMonotonicMs =
            ProcessInfo.processInfo.systemUptime * 1000
        let encodeStartedUnixMs =
            Date().timeIntervalSince1970 * 1000

        timingLock.lock()
        let inFlightAtSubmit = pendingTimings.count
        let timing = VideoFrameTiming(
            encodeStartedMonotonicMs: encodeStartedMonotonicMs,
            encodeStartedUnixMs: encodeStartedUnixMs,
            inFlightAtSubmit: inFlightAtSubmit,
            submissionDropsAtSubmit: submissionDrops
        )
        pendingTimings[presentationTime100ns] = timing
        timingLock.unlock()

        let duration = CMSampleBufferGetDuration(sampleBuffer)

        let encodeSubmissionStartedMonotonicMs = frameTraceEnabled
            ? ProcessInfo.processInfo.systemUptime * 1000
            : 0
        let result = VTCompressionSessionEncodeFrame(
            session,
            imageBuffer: imageBuffer,
            presentationTimeStamp: pts,
            duration: duration,
            frameProperties: nil,
            sourceFrameRefcon: nil,
            infoFlagsOut: nil
        )
        if frameTraceEnabled {
            let encodeSubmissionMs =
                ProcessInfo.processInfo.systemUptime * 1000 -
                encodeSubmissionStartedMonotonicMs
            NSLog(
                "SlimeDisplayFrame stage=encoder_submit capture_timestamp_100ns=%lld encode_submit_ms=%.3f",
                presentationTime100ns,
                encodeSubmissionMs
            )
        }

        guard result == noErr else {
            timingLock.lock()
            pendingTimings.removeValue(forKey: presentationTime100ns)
            submissionDrops += 1
            let totalDrops = submissionDrops
            timingLock.unlock()
            NSLog(
                "SlimeDisplayFrame stage=encoder_submit_error capture_timestamp_100ns=%lld status=%d encoder_submission_drops=%llu",
                presentationTime100ns,
                result,
                totalDrops
            )
            throw SDError.encodingFailed
        }
    }

    private func handleEncodedFrame(
        _ sampleBuffer: CMSampleBuffer
    ) {
        let presentationTime = CMSampleBufferGetPresentationTimeStamp(sampleBuffer)
        let presentationTime100ns = CMTimeConvertScale(
            presentationTime,
            timescale: 10_000_000,
            method: .default
        ).value
        let encodeEndedMonotonicMs =
            ProcessInfo.processInfo.systemUptime * 1000
        let encodeEndedUnixMs =
            Date().timeIntervalSince1970 * 1000

        timingLock.lock()
        let timing = pendingTimings.removeValue(forKey: presentationTime100ns)
        let inFlightAtComplete = pendingTimings.count
        timingLock.unlock()

        if frameTraceEnabled {
            if let timing {
                NSLog(
                    "SlimeDisplayFrame stage=encoder capture_timestamp_100ns=%lld encode_start_monotonic_ms=%.3f encode_end_monotonic_ms=%.3f encode_start_unix_ms=%.3f encode_end_unix_ms=%.3f encode_ms=%.3f encoder_inflight_at_submit=%d encoder_inflight_at_complete=%d encoder_submission_drops=%llu",
                    presentationTime100ns,
                    timing.encodeStartedMonotonicMs,
                    encodeEndedMonotonicMs,
                    timing.encodeStartedUnixMs,
                    encodeEndedUnixMs,
                    encodeEndedMonotonicMs - timing.encodeStartedMonotonicMs,
                    timing.inFlightAtSubmit,
                    inFlightAtComplete,
                    timing.submissionDropsAtSubmit
                )
            } else {
                NSLog(
                    "SlimeDisplayFrame stage=encoder capture_timestamp_100ns=%lld timing=missing",
                    presentationTime100ns
                )
            }
        }

        guard let blockBuffer =
            CMSampleBufferGetDataBuffer(sampleBuffer) else {
            return
        }

        var length = 0
        var totalLength = 0
        var dataPointer: UnsafeMutablePointer<Int8>?

        let result = CMBlockBufferGetDataPointer(
            blockBuffer,
            atOffset: 0,
            lengthAtOffsetOut: &length,
            totalLengthOut: &totalLength,
            dataPointerOut: &dataPointer
        )

        guard result == kCMBlockBufferNoErr,
              let dataPointer else {
            return
        }

        let data = Data(
            bytes: dataPointer,
            count: totalLength
        )

        guard let formatDescription = CMSampleBufferGetFormatDescription(sampleBuffer),
              let codecConfiguration = extractCodecConfiguration(from: formatDescription) else {
            NSLog("[SlimeDisplay] Unable to read H.264 codec configuration")
            return
        }
        self.codecConfiguration = codecConfiguration

        let attachments = CMSampleBufferGetSampleAttachmentsArray(
            sampleBuffer,
            createIfNecessary: false
        ) as? [[CFString: Any]]

        let isKeyframe = !(
            attachments?.first?[kCMSampleAttachmentKey_NotSync] as? Bool
            ?? false
        )

        onEncodedFrame?(
            H264EncodedFrame(
                data: data,
                presentationTime: presentationTime,
                isKeyframe: isKeyframe,
                codecConfiguration: codecConfiguration
            )
        )
    }

    private func extractCodecConfiguration(
        from formatDescription: CMFormatDescription
    ) -> H264CodecConfiguration? {
        var spsPointer: UnsafePointer<UInt8>?
        var spsSize = 0
        var parameterSetCount = 0
        var nalUnitHeaderLength: Int32 = 0

        guard CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
            formatDescription,
            parameterSetIndex: 0,
            parameterSetPointerOut: &spsPointer,
            parameterSetSizeOut: &spsSize,
            parameterSetCountOut: &parameterSetCount,
            nalUnitHeaderLengthOut: &nalUnitHeaderLength
        ) == noErr,
              parameterSetCount >= 2,
              let spsPointer else {
            return nil
        }

        var ppsPointer: UnsafePointer<UInt8>?
        var ppsSize = 0
        guard CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
            formatDescription,
            parameterSetIndex: 1,
            parameterSetPointerOut: &ppsPointer,
            parameterSetSizeOut: &ppsSize,
            parameterSetCountOut: nil,
            nalUnitHeaderLengthOut: nil
        ) == noErr,
              let ppsPointer else {
            return nil
        }

        return H264CodecConfiguration(
            sps: Data(bytes: spsPointer, count: spsSize),
            pps: Data(bytes: ppsPointer, count: ppsSize),
            nalUnitHeaderLength: nalUnitHeaderLength
        )
    }

    func stop() {
        guard let session else { return }

        VTCompressionSessionCompleteFrames(
            session,
            untilPresentationTimeStamp: .invalid
        )

        VTCompressionSessionInvalidate(session)
        self.session = nil
        codecConfiguration = nil
        timingLock.lock()
        pendingTimings.removeAll()
        timingLock.unlock()
    }
}
