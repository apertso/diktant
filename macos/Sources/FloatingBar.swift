import AppKit

/// Screen edge the capsule is docked to, as on Windows. Side edges turn it upright.
enum Edge: String, CaseIterable {
    case bottom, left, right
    var side: Bool { self == .left || self == .right }

    static func nearest(_ area: NSRect, _ p: NSPoint) -> Edge {
        // Compare fractions of the work area on portrait and landscape screens alike.
        let distances: [(CGFloat, Edge)] = [((p.y - area.minY) * area.width, .bottom),
            ((p.x - area.minX) * area.height, .left), ((area.maxX - p.x) * area.height, .right)]
        return distances.min { $0.0 < $1.0 }!.1
    }

    /// Corner of a window centred on this edge.
    func place(_ area: NSRect, _ size: NSSize) -> NSPoint {
        let middle = NSPoint(x: area.midX - size.width / 2, y: area.midY - size.height / 2)
        switch self {
        case .bottom: return NSPoint(x: middle.x, y: area.minY)
        case .left: return NSPoint(x: area.minX, y: middle.y)
        case .right: return NSPoint(x: area.maxX - size.width, y: middle.y)
        }
    }
}

/// The capsule from the Windows app. It never takes the keyboard focus, so the
/// text field being dictated into stays active.
@MainActor
final class FloatingBar {
    enum Look: Equatable { case hidden, idle, loading, recording, pulse, notice(String) }

    var clicked: () -> Void = {}
    var rightClicked: (NSEvent, NSView) -> Void = { _, _ in }
    var moved: (Edge, NSPoint) -> Void = { _, _ in }
    var dragging: (Bool) -> Void = { _ in }
    /// Edge and screen the user chose. Without them the capsule sits at the bottom of the main screen.
    var edge: Edge?
    var spot: NSPoint?
    var look = Look.hidden { didSet { if look != oldValue { show() } } }

    private let panel = FloatingBar.makePanel()
    private let view = BarView()
    private var timer: Timer?
    private var pointer: NSPoint?

    private lazy var markers = Edge.allCases.map { _ -> NSPanel in
        let panel = FloatingBar.makePanel()
        panel.ignoresMouseEvents = true
        panel.contentView = Marker()
        return panel
    }

    private static func makePanel() -> NSPanel {
        let panel = NSPanel(contentRect: .zero, styleMask: [.nonactivatingPanel, .borderless], backing: .buffered, defer: false)
        panel.level = .statusBar
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.hidesOnDeactivate = false
        panel.isReleasedWhenClosed = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
        return panel
    }

    init() {
        panel.contentView = view
        view.bar = self
        // The Dock can appear, hide or change size at any of these moments.
        NotificationCenter.default.addObserver(forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.place() }
        }
        for name in [NSWorkspace.activeSpaceDidChangeNotification, NSWorkspace.didActivateApplicationNotification] {
            NSWorkspace.shared.notificationCenter.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.place() }
                // Entering or leaving full screen is still animating now.
                for delay in [0.5, 1.5] {
                    DispatchQueue.main.asyncAfter(deadline: .now() + delay) { MainActor.assumeIsolated { self?.place() } }
                }
            }
        }
    }

    func push(_ level: Float) {
        view.levels.removeFirst()
        view.levels.append(CGFloat(min(max(level, 0), 1)))
    }

    private func show() {
        cancelDrag()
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

    private func screen(at point: NSPoint?) -> NSScreen? {
        point.flatMap { p in NSScreen.screens.first { NSMouseInRect(p, $0.frame, false) } } ?? NSScreen.screens.first
    }

    /// The part of the screen the Dock and menu bar leave free. A full-screen app hides both.
    static func area(_ screen: NSScreen) -> NSRect { coveredByApp(screen) ? screen.frame : screen.visibleFrame }

    private static func coveredByApp(_ screen: NSScreen) -> Bool {
        guard let main = NSScreen.screens.first,
              let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] else { return false }
        // Window bounds are measured down from the top of the main screen.
        let frame = CGRect(x: screen.frame.minX, y: main.frame.maxY - screen.frame.maxY, width: screen.frame.width, height: screen.frame.height)
        return windows.contains { window in
            guard window[kCGWindowLayer as String] as? Int == 0, let bounds = window[kCGWindowBounds as String] as? NSDictionary,
                  let rect = CGRect(dictionaryRepresentation: bounds) else { return false }
            // Beside a camera notch, a full-screen window starts just below it.
            return rect.minX <= frame.minX && rect.maxX >= frame.maxX && rect.maxY >= frame.maxY && rect.minY <= frame.minY + screen.safeAreaInsets.top
        }
    }

    /// AppKit positions windows in points on the destination display.
    func place() {
        guard look != .hidden, let screen = screen(at: pointer ?? spot) else { return }
        let area = FloatingBar.area(screen)
        if let p = pointer {
            let active = Edge.nearest(area, p)
            for (edge, marker) in zip(Edge.allCases, markers) {
                let size = edge.side ? NSSize(width: 36, height: 60) : NSSize(width: 60, height: 36)
                let frame = NSRect(origin: edge.place(area, size), size: size)
                if marker.frame != frame { marker.setFrame(frame, display: true) }
                (marker.contentView as? Marker)?.active = edge == active
                if !marker.isVisible { marker.orderFrontRegardless() }
            }
            let x = max(area.minX + 24, min(p.x - 14, area.maxX - 52))
            let y = max(area.minY + 24, min(p.y + 8, area.maxY - 28))
            panel.setFrame(NSRect(x: x, y: y, width: 28, height: 28), display: true)
            return
        }
        let side = edge ?? spot.map { Edge.nearest(area, $0) } ?? .bottom
        let size = view.turn(side)
        panel.setFrame(NSRect(origin: side.place(area, size), size: size), display: true)
        view.needsDisplay = true
    }

    fileprivate func drag(to point: NSPoint) {
        if pointer == nil {
            dragging(true)
            view.badge = true
        }
        pointer = point
        place()
    }

    @discardableResult
    func cancelDrag() -> Bool {
        view.resetPress()
        guard pointer != nil else { return false }
        drop(at: nil)
        return true
    }

    /// Lands on the nearest edge, or returns to the old one if the drag was cancelled.
    fileprivate func drop(at point: NSPoint?) {
        pointer = nil
        view.badge = false
        markers.forEach { $0.orderOut(nil) }
        dragging(false)
        if let point, let screen = screen(at: point) {
            let side = Edge.nearest(FloatingBar.area(screen), point)
            (edge, spot) = (side, point)
            moved(side, point)
        }
        place()
        animate()
    }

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

/// Click-through hints at the three landing positions, with a one-pixel rim.
private final class Marker: NSView {
    var active = false { didSet { if oldValue != active { needsDisplay = true } } }

    override func draw(_ dirtyRect: NSRect) {
        let length: CGFloat = active ? 50 : 38
        let thickness: CGFloat = active ? 7 : 5
        let side = bounds.height > bounds.width
        let w = side ? thickness : length
        let h = side ? length : thickness
        let rect = NSRect(x: bounds.midX - w / 2, y: bounds.midY - h / 2, width: w, height: h)
        let rim = 1 / (window?.backingScaleFactor ?? 1)
        let r = thickness / 2
        (active ? BarView.mint : NSColor.white).withAlphaComponent(active ? 0.85 : 0.35).setFill()
        NSBezierPath(roundedRect: rect.insetBy(dx: -rim, dy: -rim), xRadius: r + rim, yRadius: r + rim).fill()
        let green = NSColor(srgbRed: 35/255, green: 121/255, blue: 94/255, alpha: 1)
        let grey = NSColor(srgbRed: 56/255, green: 64/255, blue: 67/255, alpha: 0.6)
        (active ? green : grey).setFill()
        NSBezierPath(roundedRect: rect, xRadius: r, yRadius: r).fill()
    }
}

private final class BarView: NSView {
    static let silence = [CGFloat](repeating: 0, count: 23)
    static let mint = NSColor(srgbRed: 197 / 255, green: 248 / 255, blue: 213 / 255, alpha: 1)
    var badge = false { didSet { needsDisplay = true } }
    weak var bar: FloatingBar?
    var levels = BarView.silence
    var look = FloatingBar.Look.hidden { didSet { describe() } }
    private var hover = false
    private var reveal: CGFloat = 0
    private var tick: CGFloat = 0
    private var upright = false
    private var press: (from: NSPoint, dragged: Bool)?
    private var droppedAt: NSPoint?
    private let font = NSFont.systemFont(ofSize: 13)

    override var isFlipped: Bool { true }

    /// Size on this edge. Messages stay horizontal so they can be read on any edge.
    func turn(_ edge: Edge) -> NSSize {
        let size: NSSize
        switch look {
        case .hidden: size = .zero
        case .idle, .loading: size = NSSize(width: 56, height: 36)
        case .recording, .pulse: size = NSSize(width: 96, height: 36)
        case .notice(let text):
            upright = false
            return NSSize(width: min(ceil((text as NSString).size(withAttributes: [.font: font]).width) + 36, 480), height: 42)
        }
        upright = edge.side
        return upright ? NSSize(width: size.height, height: size.width) : size
    }

    var moving: Bool {
        if badge { return false }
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
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .mouseMoved, .activeAlways, .inVisibleRect], owner: self))
    }
    override func mouseEntered(with event: NSEvent) { mouseMoved(with: event) }
    override func mouseMoved(with event: NSEvent) {
        guard !badge, !hover, droppedAt != NSEvent.mouseLocation else { return }
        droppedAt = nil
        hover = true
        bar?.animate()
    }
    override func mouseExited(with event: NSEvent) { hover = press != nil; bar?.animate() }

    override func mouseDown(with event: NSEvent) { press = (NSEvent.mouseLocation, false) }
    override func mouseDragged(with event: NSEvent) {
        guard let p = press else { return }
        let now = NSEvent.mouseLocation
        if !p.dragged, abs(now.x - p.from.x) + abs(now.y - p.from.y) <= 5 { return }
        press = (p.from, true)
        bar?.drag(to: now)
    }
    override func mouseUp(with event: NSEvent) {
        guard let p = press else { return }
        press = nil
        if p.dragged { resetPress(); bar?.drop(at: NSEvent.mouseLocation) }
        else {
            if !bounds.contains(convert(event.locationInWindow, from: nil)) { hover = false; bar?.animate() }
            bar?.clicked()
        }
    }
    /// The capsule leaves the pointer behind. A new move over it expands it again.
    func resetPress() {
        guard badge || press != nil else { return }
        if badge { droppedAt = NSEvent.mouseLocation }
        press = nil
        hover = false
        reveal = 0
    }
    private var cancelledDrag = false
    override func rightMouseDown(with event: NSEvent) {
        cancelledDrag = bar?.cancelDrag() == true
    }
    override func rightMouseUp(with event: NSEvent) { if !cancelledDrag { bar?.rightClicked(event, self) } }

    // MARK: Drawing

    /// A rounded shape around the middle of the view.
    private func pill(_ x: CGFloat, _ y: CGFloat, _ width: CGFloat, _ height: CGFloat, _ color: NSColor, radius: CGFloat = .infinity) {
        let rect = NSRect(x: x - width / 2, y: y - height / 2, width: width, height: height)
        let r = min(radius, width / 2, height / 2)
        color.setFill()
        NSBezierPath(roundedRect: rect, xRadius: r, yRadius: r).fill()
    }

    private func shadow(_ width: CGFloat, _ height: CGFloat, graphite: Bool = false) {
        let layers: [(CGFloat, CGFloat)] = graphite ? [(2, 1), (1, 8), (0, 18)] : [(4, 6), (3, 10), (2, 14), (1, 21)]
        for (spread, alpha) in layers {
            let color = graphite ? NSColor(srgbRed: 0, green: 0, blue: 0, alpha: alpha / 255) : NSColor(srgbRed: 6 / 255, green: 27 / 255, blue: 21 / 255, alpha: alpha / 255)
            pill(0, 1, width + 2 * spread, height + 2 * spread, color)
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        // Fully transparent pixels would let clicks through to the window below.
        NSColor.black.withAlphaComponent(0.01).setFill()
        bounds.fill()
        guard let context = NSGraphicsContext.current?.cgContext else { return }
        context.saveGState()
        if badge {
            pill(14, 15, 24, 24, NSColor(srgbRed: 6/255, green: 27/255, blue: 21/255, alpha: 0.14), radius: 7)
            context.translateBy(x: 3, y: 3)
            Art(context).logo(22)
            context.restoreGState()
            return
        }
        context.translateBy(x: bounds.midX, y: bounds.midY)
        // Side edges swap the two axes.
        if upright { context.concatenate(CGAffineTransform(a: 0, b: 1, c: 1, d: 0, tx: 0, ty: 0)) }
        switch look {
        case .hidden: break
        case .idle: drawIdle(context)
        case .loading:
            shadow(40, 6)
            pill(0, 0, 40, 6, NSColor(srgbRed: 47 / 255, green: 106 / 255, blue: 88 / 255, alpha: 232 / 255))
            // A small mint pulse travels along the loading line.
            pill(11 * sin(tick * 0.11), 0, 10, 2, BarView.mint)
        case .recording, .pulse: drawWave()
        case .notice(let text):
            pill(0, 0, bounds.width - 8, 32, NSColor(srgbRed: 18 / 255, green: 47 / 255, blue: 40 / 255, alpha: 1), radius: 16)
            let style = NSMutableParagraphStyle()
            style.alignment = .center
            style.lineBreakMode = .byTruncatingTail
            let height = ceil(font.ascender - font.descender)
            (text as NSString).draw(in: NSRect(x: 14 - bounds.width / 2, y: -height / 2, width: bounds.width - 28, height: height),
                withAttributes: [.font: font, .foregroundColor: NSColor(srgbRed: 245 / 255, green: 1, blue: 246 / 255, alpha: 1), .paragraphStyle: style])
        }
        context.restoreGState()
    }

    /// A small grey line that opens into a green microphone button under the pointer.
    private func drawIdle(_ context: CGContext) {
        let e = 1 - pow(1 - reveal, 3)
        func mix(_ a: CGFloat, _ b: CGFloat) -> CGFloat { (a + (b - a) * e) / 255 }
        let (width, height, rim) = (38 + 10 * e, 5 + 21 * e, 1 - e)
        shadow(width + 2 * rim, height + 2 * rim, graphite: true)
        // Each shape replaces what is under it, so the line looks the same on any background.
        context.setBlendMode(.copy)
        if rim > 0 { pill(0, 0, width + 2 * rim, height + 2 * rim, NSColor(srgbRed: 1, green: 1, blue: 1, alpha: 85 / 255)) }
        pill(0, 0, width, height, NSColor(srgbRed: mix(80, 47), green: mix(87, 106), blue: mix(91, 88), alpha: mix(145, 255)))
        context.setBlendMode(.normal)
        guard e > 0.25 else { return }
        // The microphone stays upright.
        if upright { context.concatenate(CGAffineTransform(a: 0, b: 1, c: 1, d: 0, tx: 0, ty: 0)) }
        let size = 17 * e
        let image = NSImage(size: NSSize(width: 24, height: 24), flipped: false) { rect in
            Mark.mic.image(weight: 2.1).draw(in: rect)
            BarView.mint.set()
            rect.fill(using: .sourceIn)
            return true
        }
        image.draw(in: NSRect(x: -size / 2, y: -size / 2, width: size, height: size), from: .zero, operation: .sourceOver, fraction: (e - 0.25) / 0.75, respectFlipped: true, hints: nil)
    }

    private func drawWave() {
        shadow(84, 24)
        pill(0, 0, 84, 24, NSColor(srgbRed: 20 / 255, green: 61 / 255, blue: 51 / 255, alpha: 1))
        let n = levels.count
        for i in 0..<n {
            let x = CGFloat(i)
            let level = look == .recording ? levels[i] : 0.55 * pow(max(0, cos(x * 0.38 - tick * 0.244)), 3)
            let taper = min(1, (x + 1) / 4, CGFloat(n - i) / 4)
            pill((x - 11) * 2.9, 0, 1.9, 2 + 13 * level * taper, BarView.mint)
        }
    }
}
