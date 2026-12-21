import AppKit

/// The capsule from the Windows app. It never takes the keyboard focus, so the
/// text field being dictated into stays active.
@MainActor
final class FloatingBar {
    enum Look: Equatable { case hidden, idle, loading, recording, pulse, notice(String) }

    var clicked: () -> Void = {}
    var rightClicked: (NSEvent, NSView) -> Void = { _, _ in }
    var moved: (NSPoint) -> Void = { _ in }
    /// Where the user put the capsule. Nil keeps it at the bottom of the main screen.
    var center: NSPoint?
    var look = Look.hidden { didSet { if look != oldValue { show() } } }

    private let panel: NSPanel
    private let view = BarView()
    private var timer: Timer?

    init() {
        panel = NSPanel(contentRect: .zero, styleMask: [.nonactivatingPanel, .borderless], backing: .buffered, defer: false)
        panel.level = .statusBar
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.hidesOnDeactivate = false
        panel.isReleasedWhenClosed = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
        panel.contentView = view
        view.bar = self
    }

    func push(_ level: Float) {
        view.levels.removeFirst()
        view.levels.append(CGFloat(min(max(level, 0), 1)))
    }

    private func show() {
        view.look = look
        guard look != .hidden else {
            timer?.invalidate()
            timer = nil
            panel.orderOut(nil)
            return
        }
        if look != .recording { view.levels = BarView.silence }
        place()
        panel.orderFrontRegardless()
        animate()
    }

    /// Keeps the capsule centered on its spot while its size changes.
    func place() {
        let size = view.size
        let screens = NSScreen.screens
        let saved = center.flatMap { point in screens.first { $0.frame.contains(point) }.map { (point, $0.visibleFrame) } }
        guard let area = saved?.1 ?? NSScreen.main?.visibleFrame ?? screens.first?.visibleFrame else { return }
        let point = saved?.0 ?? NSPoint(x: area.midX, y: area.minY + 24)
        let x = min(max(point.x - size.width / 2, area.minX), max(area.minX, area.maxX - size.width))
        let y = min(max(point.y - size.height / 2, area.minY), max(area.minY, area.maxY - size.height))
        panel.setFrame(NSRect(origin: NSPoint(x: x, y: y), size: size), display: true)
        view.needsDisplay = true
    }

    fileprivate func drag(to point: NSPoint) {
        center = point
        place()
    }

    fileprivate var middle: NSPoint { NSPoint(x: panel.frame.midX, y: panel.frame.midY) }

    fileprivate func dropped() { moved(middle) }

    /// Runs only while something moves.
    fileprivate func animate() {
        guard timer == nil, view.moving else { return }
        let t = Timer(timeInterval: 1.0 / 30, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.view.step()
                if !self.view.moving { self.timer?.invalidate(); self.timer = nil }
            }
        }
        RunLoop.main.add(t, forMode: .common)
        timer = t
    }
}

private final class BarView: NSView {
    static let silence = [CGFloat](repeating: 0, count: 23)
    weak var bar: FloatingBar?
    var levels = BarView.silence
    var look = FloatingBar.Look.hidden { didSet { describe() } }
    private var hover = false
    private var reveal: CGFloat = 0
    private var tick: CGFloat = 0
    private var press: (mouse: NSPoint, center: NSPoint, dragged: Bool)?
    private let font = NSFont.systemFont(ofSize: 13)

    var size: NSSize {
        switch look {
        case .hidden: return .zero
        case .idle, .loading: return NSSize(width: 56, height: 36)
        case .recording, .pulse: return NSSize(width: 96, height: 36)
        case .notice(let text):
            let width = (text as NSString).size(withAttributes: [.font: font]).width
            return NSSize(width: min(ceil(width) + 40, 460), height: 42)
        }
    }

    var moving: Bool {
        switch look {
        case .recording, .pulse, .loading: return true
        case .idle: return reveal != (hover ? 1 : 0)
        default: return false
        }
    }

    func step() {
        tick += 1
        let goal: CGFloat = hover ? 1 : 0
        reveal = reveal < goal ? min(goal, reveal + 0.2) : max(goal, reveal - 0.2)
        needsDisplay = true
    }

    private func describe() {
        setAccessibilityElement(true)
        setAccessibilityRole(.button)
        switch look {
        case .recording: setAccessibilityLabel("Stop dictation")
        case .pulse, .loading: setAccessibilityLabel("Diktant is working")
        case .notice(let text): setAccessibilityLabel(text)
        default: setAccessibilityLabel("Start dictation")
        }
    }
    override func accessibilityPerformPress() -> Bool { bar?.clicked(); return true }

    // MARK: Mouse

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect], owner: self))
    }
    override func mouseEntered(with event: NSEvent) { hover = true; bar?.animate() }
    override func mouseExited(with event: NSEvent) { hover = press != nil; bar?.animate() }

    override func mouseDown(with event: NSEvent) {
        guard let bar else { return }
        press = (NSEvent.mouseLocation, bar.middle, false)
    }
    override func mouseDragged(with event: NSEvent) {
        guard var p = press else { return }
        let now = NSEvent.mouseLocation
        let (x, y) = (now.x - p.mouse.x, now.y - p.mouse.y)
        if !p.dragged, abs(x) + abs(y) <= 5 { return }
        p.dragged = true
        press = p
        bar?.drag(to: NSPoint(x: p.center.x + x, y: p.center.y + y))
    }
    override func mouseUp(with event: NSEvent) {
        guard let p = press else { return }
        press = nil
        if !bounds.contains(convert(event.locationInWindow, from: nil)) { hover = false; bar?.animate() }
        if p.dragged { bar?.dropped() } else { bar?.clicked() }
    }
    override func rightMouseUp(with event: NSEvent) { bar?.rightClicked(event, self) }

    // MARK: Drawing

    private func pill(_ width: CGFloat, _ height: CGFloat, _ color: NSColor, shadow: Bool = true, lift: CGFloat = 0) {
        let rect = NSRect(x: bounds.midX - width / 2, y: bounds.midY - height / 2 + lift, width: width, height: height)
        NSGraphicsContext.saveGraphicsState()
        if shadow {
            let s = NSShadow()
            s.shadowColor = NSColor.black.withAlphaComponent(0.28)
            s.shadowBlurRadius = 5
            s.shadowOffset = NSSize(width: 0, height: -1)
            s.set()
        }
        color.setFill()
        NSBezierPath(roundedRect: rect, xRadius: min(height / 2, 16), yRadius: min(height / 2, 16)).fill()
        NSGraphicsContext.restoreGraphicsState()
    }

    override func draw(_ dirtyRect: NSRect) {
        // Fully transparent pixels would let clicks through to the window below.
        NSColor.black.withAlphaComponent(0.01).setFill()
        bounds.fill()
        switch look {
        case .hidden: break
        case .idle: drawIdle()
        case .loading:
            pill(40, 7, NSColor(white: 1, alpha: 0.33))
            pill(38, 5, NSColor(srgbRed: 0.31, green: 0.34, blue: 0.36, alpha: 0.35 + 0.3 * abs(sin(tick * 0.08))), shadow: false)
        case .recording, .pulse: drawWave()
        case .notice(let text):
            pill(bounds.width - 8, 32, NSColor(srgbRed: 0.07, green: 0.18, blue: 0.16, alpha: 1))
            let style = NSMutableParagraphStyle()
            style.alignment = .center
            style.lineBreakMode = .byTruncatingTail
            let height = ceil(font.ascender - font.descender)
            (text as NSString).draw(in: NSRect(x: 16, y: bounds.midY - height / 2, width: bounds.width - 32, height: height),
                withAttributes: [.font: font, .foregroundColor: NSColor(srgbRed: 0.96, green: 1, blue: 0.96, alpha: 1), .paragraphStyle: style])
        }
    }

    /// A small grey line that opens into a green microphone button under the pointer.
    private func drawIdle() {
        let e = 1 - pow(1 - reveal, 3)
        func mix(_ a: CGFloat, _ b: CGFloat) -> CGFloat { (a + (b - a) * e) / 255 }
        let (width, height, rim) = (38 + 10 * e, 5 + 21 * e, 1 - e)
        pill(width + 2 * rim, height + 2 * rim, NSColor(white: 1, alpha: 0.33 * rim + 0.01))
        pill(width, height, NSColor(srgbRed: mix(80, 47), green: mix(87, 106), blue: mix(91, 88), alpha: mix(145, 255)), shadow: false)
        guard e > 0.25 else { return }
        let config = NSImage.SymbolConfiguration(pointSize: 13, weight: .medium)
            .applying(NSImage.SymbolConfiguration(paletteColors: [.white]))
        guard let mic = NSImage(systemSymbolName: "mic.fill", accessibilityDescription: nil)?.withSymbolConfiguration(config) else { return }
        let rect = NSRect(x: bounds.midX - mic.size.width / 2, y: bounds.midY - mic.size.height / 2, width: mic.size.width, height: mic.size.height)
        mic.draw(in: rect, from: .zero, operation: .sourceOver, fraction: (e - 0.25) / 0.75)
    }

    private func drawWave() {
        pill(84, 24, NSColor(srgbRed: 0.078, green: 0.239, blue: 0.2, alpha: 1))
        NSColor(srgbRed: 0.773, green: 0.973, blue: 0.835, alpha: 1).setFill()
        let n = levels.count
        for i in 0..<n {
            let x = CGFloat(i)
            let level = look == .recording ? levels[i] : 0.55 * pow(max(0, cos(x * 0.38 - tick * 0.2)), 3)
            let taper = min(1, (x + 1) / 4, CGFloat(n - i) / 4)
            let height = 2 + 13 * level * taper
            NSBezierPath(roundedRect: NSRect(x: bounds.midX + (x - 11) * 2.9 - 0.95, y: bounds.midY - height / 2, width: 1.9, height: height),
                         xRadius: 0.95, yRadius: 0.95).fill()
        }
    }
}
