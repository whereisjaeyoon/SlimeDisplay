import Foundation
import CoreMedia
import CoreGraphics

enum SDError: LocalizedError {
    case invalidArgument
    case invalidState
    case displayCreationFailed
    case displayNotFound
    case encodingFailed

    var errorDescription: String? {
        switch self {
        case .invalidArgument:
            return "입력한 설정값이 올바르지 않습니다."
        case .invalidState:
            return "현재 상태에서는 이 작업을 수행할 수 없습니다."
        case .displayCreationFailed:
            return "가상 디스플레이를 생성하지 못했습니다."
        case .displayNotFound:
            return "캡처할 디스플레이를 찾지 못했습니다."
        case .encodingFailed:
            return "비디오 프레임 인코딩에 실패했습니다."
        }
    }
}

final class SDManager {

    private let displayManager = VirtualDisplayManager()
    private let captureManager = ScreenCaptureManager()
    private let encoder = VideoEncoder()

    private var configuration: SDConfiguration?

    var onEncodedFrame: ((H264EncodedFrame) -> Void)?

    private(set) var isCapturing = false
    private(set) var isEncoding = false

    func createVirtualDisplay(
        width: Int,
        height: Int,
        fps: Int
    ) throws {

        let config = SDConfiguration(
            width: width,
            height: height,
            fps: fps
        )

        guard config.isValid else {
            throw SDError.invalidArgument
        }

        try displayManager.create(
            width: width,
            height: height,
            fps: fps
        )

        configuration = config
    }

    func destroyVirtualDisplay() {
        stopEncoder()
        stopCapture()

        displayManager.destroy()
        configuration = nil
    }

    func startCapture() async throws {

        guard let config = configuration else {
            throw SDError.invalidState
        }

        guard !isCapturing else {
            throw SDError.invalidState
        }

        let displayID = try displayManager.getDisplayID()

        captureManager.onFrame = { [weak self] sampleBuffer in
            guard let self else { return }

            guard self.isEncoding else { return }

            do {
                try self.encoder.encode(sampleBuffer)
            } catch {
                NSLog("Encoding error: %@", error.localizedDescription)
            }
        }

        try await captureManager.start(
            displayID: displayID,
            width: config.width,
            height: config.height,
            fps: config.fps
        )

        isCapturing = true
    }

    func stopCapture() {
        guard isCapturing else { return }

        Task {
            try? await captureManager.stop()
        }

        isCapturing = false
    }

    func startEncoder() throws {

        guard let config = configuration,
              !isEncoding else {
            throw SDError.invalidState
        }

        try encoder.start(
            width: config.width,
            height: config.height,
            fps: config.fps
        )

        encoder.onEncodedFrame = { [weak self] frame in
            self?.onEncodedFrame?(frame)
        }

        isEncoding = true
    }

    func stopEncoder() {
        guard isEncoding else { return }

        encoder.stop()
        isEncoding = false
    }

    func getDisplayInfo() throws -> (
        id: UInt64,
        width: UInt32,
        height: UInt32,
        fps: UInt32
    ) {

        guard let config = configuration else {
            throw SDError.invalidState
        }

        let id = try displayManager.getDisplayID()

        return (
            UInt64(id),
            UInt32(config.width),
            UInt32(config.height),
            UInt32(config.fps)
        )
    }
}

import Foundation

@objc(SDManagerBridge)
public final class SDManagerBridge: NSObject {

    private let manager = SDManager()

    @objc public override init() {
        super.init()
    }

    @objc public func createDisplay(
        _ width: UInt32,
        height: UInt32,
        fps: UInt32
    ) -> Int32 {
        do {
            try manager.createVirtualDisplay(
                width: Int(width),
                height: Int(height),
                fps: Int(fps)
            )
            return 0
        } catch {
            return -1
        }
    }

    @objc public func destroyDisplay() {
        manager.destroyVirtualDisplay()
    }

    @objc public func getDisplayID() -> UInt64 {
        guard let info = try? manager.getDisplayInfo() else {
            return 0
        }

        return info.id
    }

    @objc public func getDisplayWidth() -> UInt32 {
        guard let info = try? manager.getDisplayInfo() else {
            return 0
        }

        return info.width
    }

    @objc public func getDisplayHeight() -> UInt32 {
        guard let info = try? manager.getDisplayInfo() else {
            return 0
        }

        return info.height
    }

    @objc public func getDisplayFPS() -> UInt32 {
        guard let info = try? manager.getDisplayInfo() else {
            return 0
        }

        return info.fps
    }

    @objc public func startEncoder() -> Int32 {
        do {
            try manager.startEncoder()
            return 0
        } catch {
            return -1
        }
    }

    @objc public func stopEncoder() {
        manager.stopEncoder()
    }

    @objc public func setEncodedFrameCallback(
        _ callback: ((NSData, Int64, Int32) -> Void)?
    ) {
        guard let callback else {
            manager.onEncodedFrame = nil
            return
        }

        manager.onEncodedFrame = { frame in
            guard let annexBData = Self.annexBData(
                from: frame.data,
                codecConfiguration: frame.codecConfiguration,
                isKeyframe: frame.isKeyframe
            ) else {
                NSLog("[SlimeDisplay] Unable to convert H.264 sample to Annex B")
                return
            }

            let presentationTime = CMTimeConvertScale(
                frame.presentationTime,
                timescale: 10_000_000,
                method: .default
            )
            callback(
                annexBData as NSData,
                presentationTime.value,
                frame.isKeyframe ? 1 : 0
            )
        }
    }

    private static func annexBData(
        from data: Data,
        codecConfiguration: H264CodecConfiguration,
        isKeyframe: Bool
    ) -> Data? {
        let nalUnitHeaderLength = Int(codecConfiguration.nalUnitHeaderLength)
        guard (1...4).contains(nalUnitHeaderLength) else {
            return nil
        }

        var accessUnit = Data()
        var containsSPS = false
        var containsPPS = false
        var offset = 0

        while offset < data.count {
            guard data.count - offset >= nalUnitHeaderLength else {
                return nil
            }

            var nalUnitLength = 0
            for byte in data[offset..<(offset + nalUnitHeaderLength)] {
                nalUnitLength = (nalUnitLength << 8) | Int(byte)
            }
            offset += nalUnitHeaderLength

            guard nalUnitLength > 0, data.count - offset >= nalUnitLength else {
                return nil
            }

            let nalUnit = data[offset..<(offset + nalUnitLength)]
            let nalUnitType = nalUnit[nalUnit.startIndex] & 0x1f
            containsSPS = containsSPS || nalUnitType == 7
            containsPPS = containsPPS || nalUnitType == 8

            if !isKeyframe || (nalUnitType != 7 && nalUnitType != 8) {
                accessUnit.append(contentsOf: [0, 0, 0, 1])
                accessUnit.append(nalUnit)
            }
            offset += nalUnitLength
        }

        guard !accessUnit.isEmpty else {
            return nil
        }

        guard isKeyframe else {
            return accessUnit
        }

        var annexB = Data()
        if !containsSPS {
            annexB.append(contentsOf: [0, 0, 0, 1])
            annexB.append(codecConfiguration.sps)
        }
        if !containsPPS {
            annexB.append(contentsOf: [0, 0, 0, 1])
            annexB.append(codecConfiguration.pps)
        }
        annexB.append(accessUnit)
        return annexB
    }

    @objc public func startCapture(
        _ completion: @escaping (Int32) -> Void
    ) {
        Task {
            do {
                try await manager.startCapture()
                completion(0)
            } catch {
                completion(-1)
            }
        }
    }

    @objc public func stopCapture() {
        manager.stopCapture()
    }
}
