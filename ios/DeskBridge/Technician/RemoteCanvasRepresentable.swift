import SwiftUI
import UIKit

public enum ViewerToolMode: String, CaseIterable {
    case control
    case laser
    case pen
    case arrow
    case rect
}

public struct RemoteCanvasRepresentable: UIViewRepresentable {
    public let image: UIImage?
    public let pointerMode: PointerMode
    public let toolMode: ViewerToolMode
    public let annotationColor: String
    public let virtualCursorNorm: CGPoint
    public let activeDisplayId: String?
    public let strokes: [AnnotationStroke]
    public let onMove: (Double, Double) -> Void
    public let onMouseDown: (Double, Double, String, Int) -> Void
    public let onMouseUp: (Double, Double, String) -> Void
    public let onWheel: (Double, Double, Double, Double) -> Void
    public let onLaser: (Double, Double, Bool) -> Void
    public let onStrokeComplete: (AnnotationStroke) -> Void

    public func makeUIView(context: Context) -> RemoteCanvasScrollView {
        let view = RemoteCanvasScrollView()
        updateUIView(view, context: context)
        return view
    }

    public func updateUIView(_ view: RemoteCanvasScrollView, context: Context) {
        view.configure(
            image: image,
            pointerMode: pointerMode,
            toolMode: toolMode,
            annotationColor: annotationColor,
            virtualCursorNorm: virtualCursorNorm,
            activeDisplayId: activeDisplayId,
            strokes: strokes,
            onMove: onMove,
            onMouseDown: onMouseDown,
            onMouseUp: onMouseUp,
            onWheel: onWheel,
            onLaser: onLaser,
            onStrokeComplete: onStrokeComplete
        )
    }
}

public final class RemoteCanvasScrollView: UIScrollView, UIScrollViewDelegate, UIGestureRecognizerDelegate {
    private let imageView = UIImageView()
    private let overlayView = RemoteOverlayView()

    private var pointerMode: PointerMode = .trackpad
    private var toolMode: ViewerToolMode = .control
    private var annotationColor: String = "#ef4444"
    private var virtualCursorNorm = CGPoint(x: 0.5, y: 0.5)
    private var activeDisplayId: String?
    private var lastPanPoint: CGPoint?
    private var lastScrollPoint: CGPoint?
    private var activeStrokePoints: [AnnotationPoint] = []
    private var isDraggingTrackpad = false

    private var onMove: ((Double, Double) -> Void)?
    private var onMouseDown: ((Double, Double, String, Int) -> Void)?
    private var onMouseUp: ((Double, Double, String) -> Void)?
    private var onWheel: ((Double, Double, Double, Double) -> Void)?
    private var onLaser: ((Double, Double, Bool) -> Void)?
    private var onStrokeComplete: ((AnnotationStroke) -> Void)?

    private var oneFingerPan: UIPanGestureRecognizer!
    private var twoFingerScrollPan: UIPanGestureRecognizer!

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = UIColor(red: 0.008, green: 0.024, blue: 0.090, alpha: 1)
        delegate = self
        minimumZoomScale = 1.0
        maximumZoomScale = 5.0
        bouncesZoom = true
        showsHorizontalScrollIndicator = false
        showsVerticalScrollIndicator = false

        imageView.contentMode = .scaleAspectFit
        imageView.isUserInteractionEnabled = true
        addSubview(imageView)

        overlayView.backgroundColor = .clear
        overlayView.isUserInteractionEnabled = true
        imageView.addSubview(overlayView)

        // Trackpad & annotation gestures
        let tap = UITapGestureRecognizer(target: self, action: #selector(handleSingleTap(_:)))
        tap.numberOfTapsRequired = 1
        overlayView.addGestureRecognizer(tap)

        let doubleTap = UITapGestureRecognizer(target: self, action: #selector(handleDoubleTap(_:)))
        doubleTap.numberOfTapsRequired = 2
        overlayView.addGestureRecognizer(doubleTap)
        tap.require(toFail: doubleTap)

        let twoFingerTap = UITapGestureRecognizer(target: self, action: #selector(handleTwoFingerTap(_:)))
        twoFingerTap.numberOfTouchesRequired = 2
        overlayView.addGestureRecognizer(twoFingerTap)

        let longPress = UILongPressGestureRecognizer(target: self, action: #selector(handleLongPress(_:)))
        longPress.minimumPressDuration = 0.45
        overlayView.addGestureRecognizer(longPress)

        oneFingerPan = UIPanGestureRecognizer(target: self, action: #selector(handleOneFingerPan(_:)))
        oneFingerPan.maximumNumberOfTouches = 1
        oneFingerPan.delegate = self
        overlayView.addGestureRecognizer(oneFingerPan)

        twoFingerScrollPan = UIPanGestureRecognizer(target: self, action: #selector(handleTwoFingerScroll(_:)))
        twoFingerScrollPan.minimumNumberOfTouches = 2
        twoFingerScrollPan.maximumNumberOfTouches = 2
        twoFingerScrollPan.delegate = self
        overlayView.addGestureRecognizer(twoFingerScrollPan)

        // iPadOS hardware trackpad/mouse hover support
        let hover = UIHoverGestureRecognizer(target: self, action: #selector(handleHover(_:)))
        overlayView.addGestureRecognizer(hover)
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        if zoomScale == 1.0 {
            imageView.frame = bounds
        }
        overlayView.frame = imageView.bounds
        overlayView.imageRect = computeImageRect()
        overlayView.setNeedsDisplay()
    }

    public func viewForZooming(in scrollView: UIScrollView) -> UIView? {
        imageView
    }

    func configure(
        image: UIImage?,
        pointerMode: PointerMode,
        toolMode: ViewerToolMode,
        annotationColor: String,
        virtualCursorNorm: CGPoint,
        activeDisplayId: String?,
        strokes: [AnnotationStroke],
        onMove: @escaping (Double, Double) -> Void,
        onMouseDown: @escaping (Double, Double, String, Int) -> Void,
        onMouseUp: @escaping (Double, Double, String) -> Void,
        onWheel: @escaping (Double, Double, Double, Double) -> Void,
        onLaser: @escaping (Double, Double, Bool) -> Void,
        onStrokeComplete: @escaping (AnnotationStroke) -> Void
    ) {
        self.imageView.image = image
        self.pointerMode = pointerMode
        self.toolMode = toolMode
        self.annotationColor = annotationColor
        self.virtualCursorNorm = virtualCursorNorm
        self.activeDisplayId = activeDisplayId
        self.onMove = onMove
        self.onMouseDown = onMouseDown
        self.onMouseUp = onMouseUp
        self.onWheel = onWheel
        self.onLaser = onLaser
        self.onStrokeComplete = onStrokeComplete

        // When zoomed in and in direct mode, allow normal scroll-view panning with 1 finger
        let allowZoomPan = (zoomScale > 1.05 && toolMode == .control && pointerMode == .direct)
        panGestureRecognizer.isEnabled = allowZoomPan
        oneFingerPan.isEnabled = !allowZoomPan

        overlayView.imageRect = computeImageRect()
        overlayView.showVirtualCursor = (pointerMode == .trackpad && toolMode == .control)
        overlayView.virtualCursorNorm = virtualCursorNorm
        overlayView.strokes = strokes
        overlayView.setNeedsDisplay()
    }

    private func computeImageRect() -> CGRect {
        guard let img = imageView.image, img.size.width > 0, img.size.height > 0 else {
            return imageView.bounds
        }
        let viewW = imageView.bounds.width
        let viewH = imageView.bounds.height
        guard viewW > 0, viewH > 0 else { return .zero }
        let scale = min(viewW / img.size.width, viewH / img.size.height)
        let w = img.size.width * scale
        let h = img.size.height * scale
        return CGRect(x: (viewW - w) / 2, y: (viewH - h) / 2, width: w, height: h)
    }

    private func normalizedPoint(from locationInOverlay: CGPoint) -> CGPoint {
        let rect = computeImageRect()
        guard rect.width > 0, rect.height > 0 else { return CGPoint(x: 0.5, y: 0.5) }
        let nx = max(0, min(1, (locationInOverlay.x - rect.minX) / rect.width))
        let ny = max(0, min(1, (locationInOverlay.y - rect.minY) / rect.height))
        return CGPoint(x: nx, y: ny)
    }

    private func emitClickRipple(at norm: CGPoint) {
        overlayView.addRipple(at: norm)
    }

    // MARK: - Gesture Handlers

    @objc private func handleSingleTap(_ g: UITapGestureRecognizer) {
        let target: CGPoint
        if pointerMode == .trackpad && toolMode == .control {
            target = virtualCursorNorm
        } else {
            target = normalizedPoint(from: g.location(in: overlayView))
            virtualCursorNorm = target
        }

        if toolMode == .laser {
            onLaser?(Double(target.x), Double(target.y), true)
            emitClickRipple(at: target)
            return
        }

        emitClickRipple(at: target)
        onMouseDown?(Double(target.x), Double(target.y), "left", 1)
        onMouseUp?(Double(target.x), Double(target.y), "left")
    }

    @objc private func handleDoubleTap(_ g: UITapGestureRecognizer) {
        let target = (pointerMode == .trackpad && toolMode == .control)
            ? virtualCursorNorm
            : normalizedPoint(from: g.location(in: overlayView))
        emitClickRipple(at: target)
        onMouseDown?(Double(target.x), Double(target.y), "left", 2)
        onMouseUp?(Double(target.x), Double(target.y), "left")
    }

    @objc private func handleTwoFingerTap(_ g: UITapGestureRecognizer) {
        let target = (pointerMode == .trackpad && toolMode == .control)
            ? virtualCursorNorm
            : normalizedPoint(from: g.location(in: overlayView))
        emitClickRipple(at: target)
        onMouseDown?(Double(target.x), Double(target.y), "right", 1)
        onMouseUp?(Double(target.x), Double(target.y), "right")
    }

    @objc private func handleLongPress(_ g: UILongPressGestureRecognizer) {
        guard toolMode == .control else { return }
        if g.state == .began {
            let target = (pointerMode == .trackpad)
                ? virtualCursorNorm
                : normalizedPoint(from: g.location(in: overlayView))
            emitClickRipple(at: target)
            onMouseDown?(Double(target.x), Double(target.y), "right", 1)
            onMouseUp?(Double(target.x), Double(target.y), "right")
        }
    }

    @objc private func handleHover(_ g: UIHoverGestureRecognizer) {
        guard toolMode == .control else { return }
        let norm = normalizedPoint(from: g.location(in: overlayView))
        virtualCursorNorm = norm
        overlayView.virtualCursorNorm = norm
        onMove?(Double(norm.x), Double(norm.y))
    }

    @objc private func handleOneFingerPan(_ g: UIPanGestureRecognizer) {
        let loc = g.location(in: overlayView)
        switch toolMode {
        case .laser:
            let norm = normalizedPoint(from: loc)
            if g.state == .began || g.state == .changed {
                onLaser?(Double(norm.x), Double(norm.y), true)
                overlayView.laserNorm = norm
            } else {
                onLaser?(Double(norm.x), Double(norm.y), false)
                overlayView.laserNorm = nil
            }
            overlayView.setNeedsDisplay()

        case .pen, .arrow, .rect:
            let norm = normalizedPoint(from: loc)
            let ap = AnnotationPoint(x: Double(norm.x), y: Double(norm.y))
            switch g.state {
            case .began:
                activeStrokePoints = [ap]
                overlayView.previewStroke = AnnotationStroke(
                    tool: toolMode.rawValue,
                    color: annotationColor,
                    width: 4,
                    points: activeStrokePoints,
                    displayId: activeDisplayId
                )
            case .changed:
                if toolMode == .pen {
                    activeStrokePoints.append(ap)
                } else if activeStrokePoints.count >= 2 {
                    activeStrokePoints[1] = ap
                } else {
                    activeStrokePoints.append(ap)
                }
                overlayView.previewStroke = AnnotationStroke(
                    tool: toolMode.rawValue,
                    color: annotationColor,
                    width: 4,
                    points: activeStrokePoints,
                    displayId: activeDisplayId
                )
            case .ended:
                let stroke = AnnotationStroke(
                    tool: toolMode.rawValue,
                    color: annotationColor,
                    width: 4,
                    points: activeStrokePoints,
                    displayId: activeDisplayId
                )
                activeStrokePoints = []
                overlayView.previewStroke = nil
                onStrokeComplete?(stroke)
            default:
                activeStrokePoints = []
                overlayView.previewStroke = nil
            }
            overlayView.setNeedsDisplay()

        case .control:
            if pointerMode == .trackpad {
                switch g.state {
                case .began:
                    lastPanPoint = loc
                case .changed:
                    guard let prev = lastPanPoint else { return }
                    lastPanPoint = loc
                    let rect = computeImageRect()
                    guard rect.width > 0, rect.height > 0 else { return }
                    let sensitivity: CGFloat = 1.25
                    let dx = (loc.x - prev.x) * sensitivity / rect.width
                    let dy = (loc.y - prev.y) * sensitivity / rect.height
                    let next = CGPoint(
                        x: max(0, min(1, virtualCursorNorm.x + dx)),
                        y: max(0, min(1, virtualCursorNorm.y + dy))
                    )
                    virtualCursorNorm = next
                    overlayView.virtualCursorNorm = next
                    overlayView.setNeedsDisplay()
                    onMove?(Double(next.x), Double(next.y))
                default:
                    lastPanPoint = nil
                }
            } else {
                // Direct touch drag
                let norm = normalizedPoint(from: loc)
                virtualCursorNorm = norm
                switch g.state {
                case .began:
                    isDraggingTrackpad = true
                    onMouseDown?(Double(norm.x), Double(norm.y), "left", 1)
                case .changed:
                    onMove?(Double(norm.x), Double(norm.y))
                case .ended, .cancelled, .failed:
                    if isDraggingTrackpad {
                        onMouseUp?(Double(norm.x), Double(norm.y), "left")
                        isDraggingTrackpad = false
                    }
                default:
                    break
                }
            }
        }
    }

    @objc private func handleTwoFingerScroll(_ g: UIPanGestureRecognizer) {
        let loc = g.location(in: overlayView)
        switch g.state {
        case .began:
            lastScrollPoint = loc
        case .changed:
            guard let prev = lastScrollPoint else { return }
            lastScrollPoint = loc
            let dx = Double(prev.x - loc.x) * 1.6
            let dy = Double(prev.y - loc.y) * 1.6
            onWheel?(Double(virtualCursorNorm.x), Double(virtualCursorNorm.y), dx, dy)
        default:
            lastScrollPoint = nil
        }
    }

    public func gestureRecognizer(
        _ gestureRecognizer: UIGestureRecognizer,
        shouldRecognizeSimultaneouslyWith otherGestureRecognizer: UIGestureRecognizer
    ) -> Bool {
        if gestureRecognizer === twoFingerScrollPan && otherGestureRecognizer is UIPinchGestureRecognizer {
            return true
        }
        return false
    }
}

private final class RemoteOverlayView: UIView {
    var imageRect: CGRect = .zero
    var showVirtualCursor = false
    var virtualCursorNorm = CGPoint(x: 0.5, y: 0.5)
    var laserNorm: CGPoint?
    var strokes: [AnnotationStroke] = []
    var previewStroke: AnnotationStroke?
    private var ripples: [(point: CGPoint, createdAt: Date)] = []

    func addRipple(at norm: CGPoint) {
        ripples.append((norm, Date()))
        setNeedsDisplay()
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.45) { [weak self] in
            self?.ripples.removeAll { Date().timeIntervalSince($0.createdAt) >= 0.4 }
            self?.setNeedsDisplay()
        }
    }

    override func draw(_ rect: CGRect) {
        guard let ctx = UIGraphicsGetCurrentContext(), imageRect.width > 0, imageRect.height > 0 else { return }

        // Render saved + preview annotations
        for stroke in strokes + (previewStroke.map { [$0] } ?? []) {
            drawStroke(stroke, in: ctx)
        }

        // Laser dot
        if let laser = laserNorm {
            let p = pointInRect(laser)
            ctx.setFillColor(UIColor.systemRed.withAlphaComponent(0.35).cgColor)
            ctx.fillEllipse(in: CGRect(x: p.x - 16, y: p.y - 16, width: 32, height: 32))
            ctx.setFillColor(UIColor.systemRed.cgColor)
            ctx.fillEllipse(in: CGRect(x: p.x - 6, y: p.y - 6, width: 12, height: 12))
        }

        // Click ripples
        let now = Date()
        for r in ripples {
            let age = now.timeIntervalSince(r.createdAt)
            if age < 0.45 {
                let p = pointInRect(r.point)
                let t = CGFloat(age / 0.45)
                let radius: CGFloat = 10 + t * 24
                ctx.setStrokeColor(UIColor(red: 0.22, green: 0.74, blue: 0.97, alpha: 1.0 - t).cgColor)
                ctx.setLineWidth(2.5)
                ctx.strokeEllipse(in: CGRect(x: p.x - radius, y: p.y - radius, width: radius * 2, height: radius * 2))
            }
        }

        // Trackpad virtual cursor
        if showVirtualCursor {
            let p = pointInRect(virtualCursorNorm)
            let path = UIBezierPath()
            path.move(to: p)
            path.addLine(to: CGPoint(x: p.x + 2, y: p.y + 18))
            path.addLine(to: CGPoint(x: p.x + 7, y: p.y + 13))
            path.addLine(to: CGPoint(x: p.x + 14, y: p.y + 13))
            path.close()
            ctx.setFillColor(UIColor.white.cgColor)
            ctx.setStrokeColor(UIColor.black.cgColor)
            ctx.setLineWidth(1.5)
            path.fill()
            path.stroke()
        }
    }

    private func pointInRect(_ norm: CGPoint) -> CGPoint {
        CGPoint(
            x: imageRect.minX + norm.x * imageRect.width,
            y: imageRect.minY + norm.y * imageRect.height
        )
    }

    private func drawStroke(_ stroke: AnnotationStroke, in ctx: CGContext) {
        guard let first = stroke.points.first else { return }
        ctx.saveGState()
        let uiColor = UIColor(hex: stroke.color) ?? .systemRed
        ctx.setStrokeColor(uiColor.cgColor)
        ctx.setLineWidth(CGFloat(max(2, stroke.width)))
        ctx.setLineCap(.round)
        ctx.setLineJoin(.round)

        let p0 = pointInRect(CGPoint(x: first.x, y: first.y))
        if stroke.tool == "rect", let last = stroke.points.last {
            let p1 = pointInRect(CGPoint(x: last.x, y: last.y))
            let r = CGRect(x: min(p0.x, p1.x), y: min(p0.y, p1.y), width: abs(p1.x - p0.x), height: abs(p1.y - p0.y))
            ctx.stroke(r)
        } else if stroke.tool == "arrow", let last = stroke.points.last {
            let p1 = pointInRect(CGPoint(x: last.x, y: last.y))
            ctx.move(to: p0)
            ctx.addLine(to: p1)
            ctx.strokePath()
            let angle = atan2(p1.y - p0.y, p1.x - p0.x)
            let headLen: CGFloat = 14
            ctx.move(to: p1)
            ctx.addLine(to: CGPoint(x: p1.x - headLen * cos(angle - .pi / 6), y: p1.y - headLen * sin(angle - .pi / 6)))
            ctx.move(to: p1)
            ctx.addLine(to: CGPoint(x: p1.x - headLen * cos(angle + .pi / 6), y: p1.y - headLen * sin(angle + .pi / 6)))
            ctx.strokePath()
        } else {
            ctx.move(to: p0)
            for pt in stroke.points.dropFirst() {
                ctx.addLine(to: pointInRect(CGPoint(x: pt.x, y: pt.y)))
            }
            ctx.strokePath()
        }
        ctx.restoreGState()
    }
}

private extension UIColor {
    convenience init?(hex: String) {
        var clean = hex.trimmingCharacters(in: .whitespacesAndNewlines)
        if clean.hasPrefix("#") { clean.removeFirst() }
        guard clean.count == 6, let val = UInt64(clean, radix: 16) else { return nil }
        self.init(
            red: CGFloat((val >> 16) & 0xff) / 255,
            green: CGFloat((val >> 8) & 0xff) / 255,
            blue: CGFloat(val & 0xff) / 255,
            alpha: 1
        )
    }
}
