import CoreGraphics
import Foundation
import UIKit

public struct CompositedFrame: Sendable {
    public let image: CGImage
    public let width: Int
    public let height: Int
    public let nativeWidth: Int
    public let nativeHeight: Int
    public let hdr: Bool
}

/// Thread-safe CoreGraphics RGBA backing store supporting full JPEG/PNG keyframes
/// and incremental dirty-rectangle `"tiles"` patches with exact top-left coordinate mapping.
public final class CanvasCompositor: @unchecked Sendable {
    private let queue = DispatchQueue(label: "com.kabronkline.deskbridge.compositor", qos: .userInteractive)
    private var context: CGContext?
    private var width: Int = 0
    private var height: Int = 0
    private var nativeWidth: Int = 0
    private var nativeHeight: Int = 0
    private var hdr: Bool = false
    private var hasKeyframe: Bool = false

    private let colorSpace = CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB()

    public init() {}

    public func clear() {
        queue.sync {
            context = nil
            width = 0
            height = 0
            nativeWidth = 0
            nativeHeight = 0
            hdr = false
            hasKeyframe = false
        }
    }

    public var isKeyframeReady: Bool {
        queue.sync { hasKeyframe }
    }

    public func applyRelayFrame(
        width: Int,
        height: Int,
        nativeWidth: Int?,
        nativeHeight: Int?,
        hdr: Bool,
        mime: String,
        dataBase64: String,
        tiles: [RelayTile]?
    ) -> CompositedFrame? {
        queue.sync {
            let natW = (nativeWidth ?? 0) > 0 ? nativeWidth! : width
            let natH = (nativeHeight ?? 0) > 0 ? nativeHeight! : height

            if mime == "tiles" {
                guard hasKeyframe, let tiles, !tiles.isEmpty, width > 0, height > 0 else {
                    return nil
                }
                ensureContextLocked(newWidth: width, newHeight: height)
                guard let ctx = context else { return nil }

                var updated = false
                for tile in tiles {
                    guard tile.w > 0, tile.h > 0,
                          tile.x >= 0, tile.y >= 0,
                          tile.x < self.width, tile.y < self.height,
                          let tileData = Data(base64Encoded: tile.data.trimmingCharacters(in: .whitespacesAndNewlines), options: .ignoreUnknownCharacters),
                          let tileCG = decodeCGImage(from: tileData) else {
                        continue
                    }
                    // Flip top-left tile coordinate to CoreGraphics bottom-left origin.
                    let cgRect = CGRect(
                        x: tile.x,
                        y: self.height - tile.y - tile.h,
                        width: tile.w,
                        height: tile.h
                    )
                    ctx.draw(tileCG, in: cgRect)
                    updated = true
                }
                guard updated, let output = ctx.makeImage() else { return nil }
                self.nativeWidth = natW
                self.nativeHeight = natH
                self.hdr = hdr
                return CompositedFrame(
                    image: output,
                    width: self.width,
                    height: self.height,
                    nativeWidth: self.nativeWidth,
                    nativeHeight: self.nativeHeight,
                    hdr: self.hdr
                )
            }

            let trimmed = dataBase64.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty,
                  let imgData = Data(base64Encoded: trimmed, options: .ignoreUnknownCharacters),
                  let cgImage = decodeCGImage(from: imgData) else {
                return nil
            }
            let targetW = width > 0 ? width : cgImage.width
            let targetH = height > 0 ? height : cgImage.height
            guard targetW > 0, targetH > 0 else { return nil }

            if self.width != targetW || self.height != targetH || self.context == nil {
                self.context = makeBitmapContext(width: targetW, height: targetH)
                self.width = targetW
                self.height = targetH
            }
            guard let ctx = self.context else { return nil }
            ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: targetW, height: targetH))
            guard let output = ctx.makeImage() else { return nil }

            self.nativeWidth = natW
            self.nativeHeight = natH
            self.hdr = hdr
            self.hasKeyframe = true

            return CompositedFrame(
                image: output,
                width: self.width,
                height: self.height,
                nativeWidth: self.nativeWidth,
                nativeHeight: self.nativeHeight,
                hdr: self.hdr
            )
        }
    }

    private func ensureContextLocked(newWidth: Int, newHeight: Int) {
        if self.width == newWidth && self.height == newHeight && self.context != nil {
            return
        }
        let prevImage = self.context?.makeImage()
        let nextCtx = makeBitmapContext(width: newWidth, height: newHeight)
        if let prevImage, let nextCtx {
            nextCtx.interpolationQuality = .medium
            nextCtx.draw(prevImage, in: CGRect(x: 0, y: 0, width: newWidth, height: newHeight))
        }
        self.context = nextCtx
        self.width = newWidth
        self.height = newHeight
    }

    private func makeBitmapContext(width: Int, height: Int) -> CGContext? {
        let bitmapInfo = CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue
        return CGContext(
            data: nil,
            width: width,
            height: height,
            bitsPerComponent: 8,
            bytesPerRow: width * 4,
            space: colorSpace,
            bitmapInfo: bitmapInfo
        )
    }

    private func decodeCGImage(from data: Data) -> CGImage? {
        if let img = UIImage(data: data), let cg = img.cgImage {
            return cg
        }
        return nil
    }
}
