import AVFoundation
import AVKit
import CoreGraphics
import CoreMedia
import CoreVideo
import SwiftUI
import UIKit

/// Floating Picture-in-Picture (PiP) Visual Guidance HUD that stays visible over iOS Settings,
/// Home Screen, and third-party apps. Composites the Guest's screen thumbnail with the
/// Technician's live "TAP HERE" pointer, drawn annotations, sharing badge, and latest chat instruction.
@MainActor
public final class PipGuidanceController: NSObject, ObservableObject, AVPictureInPictureControllerDelegate, AVPictureInPictureSampleBufferPlaybackDelegate {
    @Published public private(set) var isPiPActive = false
    @Published public private(set) var isPiPSupported = AVPictureInPictureController.isPictureInPictureSupported()

    public let displayLayer = AVSampleBufferDisplayLayer()
    private var pipController: AVPictureInPictureController?
    private let renderQueue = DispatchQueue(label: "com.kabronkline.deskbridge.pip.render", qos: .userInitiated)
    private var currentCanvasSize = CGSize(width: 320, height: 568)

    public override init() {
        super.init()
        displayLayer.videoGravity = .resizeAspect
        configurePiPIfSupported()
    }

    private func configurePiPIfSupported() {
        guard AVPictureInPictureController.isPictureInPictureSupported() else {
            isPiPSupported = false
            return
        }
        let source = AVPictureInPictureController.ContentSource(
            sampleBufferDisplayLayer: displayLayer,
            playbackDelegate: self
        )
        let pip = AVPictureInPictureController(contentSource: source)
        pip.delegate = self
        pip.canStartPictureInPictureAutomaticallyFromInline = true
        self.pipController = pip
        self.isPiPSupported = true
    }

    public func startPiP() {
        guard let pip = pipController, !pip.isPictureInPictureActive else { return }
        pip.startPictureInPicture()
    }

    public func stopPiP() {
        guard let pip = pipController, pip.isPictureInPictureActive else { return }
        pip.stopPictureInPicture()
    }

    public func renderGuidanceFrame(
        screenJPEG: Data?,
        pointerNorm: CGPoint?,
        annotations: [AnnotationStroke],
        latestInstruction: String?,
        isPaused: Bool,
        isBroadcasting: Bool
    ) {
        let size = currentCanvasSize
        renderQueue.async { [weak self] in
            guard let self else { return }
            guard let sampleBuffer = Self.buildSampleBuffer(
                size: size,
                screenJPEG: screenJPEG,
                pointerNorm: pointerNorm,
                annotations: annotations,
                latestInstruction: latestInstruction,
                isPaused: isPaused,
                isBroadcasting: isBroadcasting
            ) else { return }

            DispatchQueue.main.async {
                if self.displayLayer.status == .failed {
                    self.displayLayer.flush()
                }
                self.displayLayer.enqueue(sampleBuffer)
            }
        }
    }

    // MARK: - AVPictureInPictureControllerDelegate

    public nonisolated func pictureInPictureControllerDidStartPictureInPicture(_ pictureInPictureController: AVPictureInPictureController) {
        Task { @MainActor in self.isPiPActive = true }
    }

    public nonisolated func pictureInPictureControllerDidStopPictureInPicture(_ pictureInPictureController: AVPictureInPictureController) {
        Task { @MainActor in self.isPiPActive = false }
    }

    // MARK: - AVPictureInPictureSampleBufferPlaybackDelegate

    public nonisolated func pictureInPictureController(_ pictureInPictureController: AVPictureInPictureController, setPlaying playing: Bool) {}

    public nonisolated func pictureInPictureControllerTimeRangeForPlayback(_ pictureInPictureController: AVPictureInPictureController) -> CMTimeRange {
        CMTimeRange(start: .zero, duration: .positiveInfinity)
    }

    public nonisolated func pictureInPictureControllerIsPlaybackPaused(_ pictureInPictureController: AVPictureInPictureController) -> Bool {
        false
    }

    public nonisolated func pictureInPictureController(_ pictureInPictureController: AVPictureInPictureController, didTransitionToRenderSize newRenderSize: CMVideoDimensions) {}

    public nonisolated func pictureInPictureController(_ pictureInPictureController: AVPictureInPictureController, skipByInterval skipInterval: CMTime) async {}

    // MARK: - CoreGraphics Compositing

    private static func buildSampleBuffer(
        size: CGSize,
        screenJPEG: Data?,
        pointerNorm: CGPoint?,
        annotations: [AnnotationStroke],
        latestInstruction: String?,
        isPaused: Bool,
        isBroadcasting: Bool
    ) -> CMSampleBuffer? {
        let w = Int(size.width)
        let h = Int(size.height)
        var pixelBufferOpt: CVPixelBuffer?
        let attrs: [CFString: Any] = [
            kCVPixelBufferCGImageCompatibilityKey: true,
            kCVPixelBufferCGBitmapContextCompatibilityKey: true,
        ]
        guard CVPixelBufferCreate(kCFAllocatorDefault, w, h, kCVPixelFormatType_32BGRA, attrs as CFDictionary, &pixelBufferOpt) == kCVReturnSuccess,
              let pb = pixelBufferOpt else {
            return nil
        }

        CVPixelBufferLockBaseAddress(pb, [])
        defer { CVPixelBufferUnlockBaseAddress(pb, []) }

        let colorSpace = CGColorSpaceCreateDeviceRGB()
        let bitmapInfo = CGBitmapInfo.byteOrder32Little.rawValue | CGImageAlphaInfo.premultipliedFirst.rawValue
        guard let ctx = CGContext(
            data: CVPixelBufferGetBaseAddress(pb),
            width: w,
            height: h,
            bitsPerComponent: 8,
            bytesPerRow: CVPixelBufferGetBytesPerRow(pb),
            space: colorSpace,
            bitmapInfo: bitmapInfo
        ) else {
            return nil
        }

        // Flip to UIKit top-left coordinates for easy text & badge drawing
        ctx.translateBy(x: 0, y: CGFloat(h))
        ctx.scaleBy(x: 1, y: -1)

        UIGraphicsPushContext(ctx)
        defer { UIGraphicsPopContext() }

        // Background
        UIColor(red: 0.008, green: 0.024, blue: 0.090, alpha: 1).setFill()
        ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))

        // Screen thumbnail region
        let screenRect = CGRect(x: 10, y: 42, width: w - 20, height: h - 134)
        UIColor(red: 0.059, green: 0.090, blue: 0.165, alpha: 1).setFill()
        UIBezierPath(roundedRect: screenRect, cornerRadius: 12).fill()

        var drawRect = screenRect
        if let jpeg = screenJPEG, let uiImg = UIImage(data: jpeg) {
            let imgSize = uiImg.size
            if imgSize.width > 0 && imgSize.height > 0 {
                let scale = min(screenRect.width / imgSize.width, screenRect.height / imgSize.height)
                let dw = imgSize.width * scale
                let dh = imgSize.height * scale
                drawRect = CGRect(
                    x: screenRect.midX - dw / 2,
                    y: screenRect.midY - dh / 2,
                    width: dw,
                    height: dh
                )
                ctx.saveGState()
                UIBezierPath(roundedRect: screenRect, cornerRadius: 12).addClip()
                uiImg.draw(in: drawRect)
                ctx.restoreGState()
            }
        } else {
            let msg = isPaused ? "Screen Sharing Paused" : "Tap 'Start Screen Share'\nto guide across apps"
            let attrs: [NSAttributedString.Key: Any] = [
                .font: UIFont.systemFont(ofSize: 15, weight: .semibold),
                .foregroundColor: UIColor(white: 0.85, alpha: 1),
            ]
            let para = NSMutableParagraphStyle()
            para.alignment = .center
            var mAttrs = attrs
            mAttrs[.paragraphStyle] = para
            (msg as NSString).draw(in: CGRect(x: screenRect.minX + 16, y: screenRect.midY - 24, width: screenRect.width - 32, height: 60), withAttributes: mAttrs)
        }

        // Draw Technician annotation strokes on thumbnail
        for stroke in annotations {
            guard let first = stroke.points.first else { continue }
            ctx.saveGState()
            ctx.setStrokeColor(UIColor.systemRed.cgColor)
            ctx.setLineWidth(3)
            ctx.setLineCap(.round)
            let p0 = CGPoint(x: drawRect.minX + first.x * drawRect.width, y: drawRect.minY + first.y * drawRect.height)
            ctx.move(to: p0)
            for pt in stroke.points.dropFirst() {
                ctx.addLine(to: CGPoint(x: drawRect.minX + pt.x * drawRect.width, y: drawRect.minY + pt.y * drawRect.height))
            }
            ctx.strokePath()
            ctx.restoreGState()
        }

        // Draw glowing "TAP HERE" marker at Technician click/laser
        if let pt = pointerNorm {
            let px = drawRect.minX + pt.x * drawRect.width
            let py = drawRect.minY + pt.y * drawRect.height
            UIColor.systemRed.withAlphaComponent(0.32).setFill()
            ctx.fillEllipse(in: CGRect(x: px - 22, y: py - 22, width: 44, height: 44))
            UIColor.systemRed.setStroke()
            ctx.setLineWidth(3)
            ctx.strokeEllipse(in: CGRect(x: px - 14, y: py - 14, width: 28, height: 28))
            UIColor.white.setFill()
            ctx.fillEllipse(in: CGRect(x: px - 5, y: py - 5, width: 10, height: 10))

            let pillW: CGFloat = 78
            let pillH: CGFloat = 20
            let pillX = min(max(8, px - pillW / 2), CGFloat(w) - pillW - 8)
            let pillY = (py > drawRect.minY + 34) ? (py - 40) : (py + 22)
            let pillRect = CGRect(x: pillX, y: pillY, width: pillW, height: pillH)
            UIColor.systemRed.setFill()
            UIBezierPath(roundedRect: pillRect, cornerRadius: 10).fill()
            let pillAttrs: [NSAttributedString.Key: Any] = [
                .font: UIFont.systemFont(ofSize: 10, weight: .bold),
                .foregroundColor: UIColor.white,
            ]
            let textSize = ("TAP HERE" as NSString).size(withAttributes: pillAttrs)
            ("TAP HERE" as NSString).draw(
                at: CGPoint(x: pillRect.midX - textSize.width / 2, y: pillRect.midY - textSize.height / 2),
                withAttributes: pillAttrs
            )
        }

        // Top status pill
        let statusColor: UIColor = isPaused ? .systemOrange : (isBroadcasting ? .systemGreen : .systemBlue)
        let statusText = isPaused ? "PAUSED" : (isBroadcasting ? "LIVE · GUIDED VIEW" : "READY TO SHARE")
        statusColor.setFill()
        ctx.fillEllipse(in: CGRect(x: 14, y: 16, width: 10, height: 10))
        (statusText as NSString).draw(
            at: CGPoint(x: 30, y: 13),
            withAttributes: [
                .font: UIFont.systemFont(ofSize: 12, weight: .bold),
                .foregroundColor: UIColor.white,
            ]
        )

        // Bottom Technician instruction card
        let cardRect = CGRect(x: 10, y: h - 82, width: w - 20, height: 70)
        UIColor(red: 0.059, green: 0.090, blue: 0.165, alpha: 1).setFill()
        UIBezierPath(roundedRect: cardRect, cornerRadius: 12).fill()

        ("TECHNICIAN GUIDE" as NSString).draw(
            at: CGPoint(x: 20, y: cardRect.minY + 8),
            withAttributes: [
                .font: UIFont.systemFont(ofSize: 9, weight: .bold),
                .foregroundColor: UIColor(red: 0.22, green: 0.74, blue: 0.97, alpha: 1),
            ]
        )

        let body = (latestInstruction?.isEmpty == false)
            ? latestInstruction!
            : "Waiting for Technician pointer or message..."
        (body as NSString).draw(
            in: CGRect(x: 20, y: cardRect.minY + 24, width: cardRect.width - 20, height: 40),
            withAttributes: [
                .font: UIFont.systemFont(ofSize: 12, weight: .medium),
                .foregroundColor: UIColor.white,
            ]
        )

        // Wrap CVPixelBuffer in CMSampleBuffer
        var formatDesc: CMVideoFormatDescription?
        guard CMVideoFormatDescriptionCreateForImageBuffer(allocator: kCFAllocatorDefault, imageBuffer: pb, formatDescriptionOut: &formatDesc) == noErr,
              let fmt = formatDesc else {
            return nil
        }

        var timing = CMSampleTimingInfo(
            duration: CMTime(value: 1, timescale: 5),
            presentationTimeStamp: CMClockGetTime(CMClockGetHostTimeClock()),
            decodeTimeStamp: .invalid
        )
        var sampleBuffer: CMSampleBuffer?
        guard CMSampleBufferCreateReadyWithImageBuffer(
            allocator: kCFAllocatorDefault,
            imageBuffer: pb,
            formatDescription: fmt,
            sampleTiming: &timing,
            sampleBufferOut: &sampleBuffer
        ) == noErr else {
            return nil
        }
        return sampleBuffer
    }
}

public struct PipLayerHostView: UIViewRepresentable {
    public let displayLayer: AVSampleBufferDisplayLayer

    public func makeUIView(context: Context) -> LayerContainerView {
        let v = LayerContainerView(hostedLayer: displayLayer)
        return v
    }

    public func updateUIView(_ uiView: LayerContainerView, context: Context) {}

    public final class LayerContainerView: UIView {
        private let hostedLayer: AVSampleBufferDisplayLayer

        init(hostedLayer: AVSampleBufferDisplayLayer) {
            self.hostedLayer = hostedLayer
            super.init(frame: .zero)
            backgroundColor = UIColor(red: 0.008, green: 0.024, blue: 0.090, alpha: 1)
            layer.addSublayer(hostedLayer)
        }

        required init?(coder: NSCoder) {
            fatalError("init(coder:) has not been implemented")
        }

        public override func layoutSubviews() {
            super.layoutSubviews()
            hostedLayer.frame = bounds
        }
    }
}
