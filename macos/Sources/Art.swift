import AppKit
import SwiftUI

// Marks and illustrations shared with Windows (windows/src/paint.rs), in the same coordinates.

/// The 24-unit marks, stroked with round caps and joins.
enum Mark: String {
    case home = "<path d='M3 10 12 3l9 7v10a1 1 0 0 1-1 1h-5v-8H9v8H4a1 1 0 0 1-1-1Z'/>"
    case book = "<path d='M5 18V5q0-2 2-2h12v14H7a2 2 0 0 0 0 4h12M9 3v7l2-1.6L13 10V3M18 17v4'/>"
    case gear = "<circle cx='12' cy='12' r='3.4'/><path d='M10 2h4l.6 2.4 2 .9 2.3-1.1 2.4 3.5-1.8 1.8.2 2.4 2 1.4-1.4 4-2.6-.2-1.7 1.5-.3 2.5-4.1.8-1.2-2.1-2.2-.7-2.3 1.1-2.8-3 1.3-2.3-.6-2.3-2-1.3.8-4 2.6-.1 1.4-1.8-.2-2.1Z'/>"
    case sync = "<path d='M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8M21 3v5h-5M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16M8 16H3v5'/>"
    case mic = "<rect x='8.5' y='2' width='7' height='13' rx='3.5'/><path d='M5 11a7 7 0 0 0 14 0m-7 7v4'/>"
    case stop = "<rect x='6' y='6' width='12' height='12' rx='2' fill='#000'/>"
    case copy = "<rect x='8' y='8' width='13' height='13' rx='2.5'/><path d='M5 16q-2 0-2-2V5q0-2 2-2h9q2 0 2 2'/>"
    case trash = "<path d='M3 6h18M6 6l1 14q0 1 1 1h8q1 0 1-1l1-14M9 6V3h6v3m-5 4v7m4-7v7'/>"
    case plus = "<path d='M12 5v14M5 12h14'/>"
    case shield = "<path d='M12 2 4 5v6q0 7 8 11 8-4 8-11V5Z M8.7 11.6l2.4 2.4 4.5-4.6'/>"
    case cloud = "<path d='M6.5 18a4.5 4.5 0 0 1-.7-8.95 6.5 6.5 0 0 1 12.63 1.03A4 4 0 0 1 18 18Z'/>"
    case wave = "<path d='M3 10v4m4-8v12m5-15v18m5-14v10m4-7v4'/>"
    case check = "<path d='m4 12 5 5L20 6'/>"
    case arrow = "<path d='M4 12h15m-6-6 6 6-6 6'/>"
    case dots = "<path stroke-width='3' d='M5 12h.1m6.8 0h.1m6.8 0h.1'/>"
    case down = "<path d='m6 9 6 6 6-6'/>"
    case keyboard = "<rect x='2' y='5' width='20' height='14' rx='2.5'/><path d='M6 9h.1M10 9h.1M14 9h.1M18 9h.1M6 12h.1M10 12h.1M14 12h.1M18 12h.1M8 15h8'/>"
    case pen = "<path d='M4 16 16.5 3.5q1.5-1.5 3 0l1 1q1.5 1.5 0 3L8 20l-5 1ZM14 6l4 4'/>"
    case external = "<path d='M14 4h6v6M20 4l-9 9M10 5H6q-2 0-2 2v11q0 2 2 2h11q2 0 2-2v-4'/>"
    case power = "<path d='M12 2v10M6.5 5.5a9 9 0 1 0 11 0'/>"

    private static var made: [String: NSImage] = [:]

    /// A template image, so the surrounding text color applies.
    func image(weight: Double = 1.75) -> NSImage {
        let key = "\(self) \(weight)"
        if let image = Mark.made[key] { return image }
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='#000' stroke-width='\(weight)' stroke-linecap='round' stroke-linejoin='round'>\(rawValue)</svg>"
        let image = NSImage(data: Data(svg.utf8)) ?? NSImage()
        image.isTemplate = true
        Mark.made[key] = image
        return image
    }
}

struct Icon: View {
    let mark: Mark
    let size: CGFloat
    init(_ mark: Mark, _ size: CGFloat) { self.mark = mark; self.size = size }
    var body: some View {
        Image(nsImage: mark.image()).resizable().frame(width: size, height: size).accessibilityHidden(true)
    }
}

/// The Diktant mark: a green tile with five level bars.
struct Logo: View {
    var size: CGFloat = 33
    var body: some View {
        Canvas { context, _ in context.withCGContext { Art($0).logo(size) } }
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }
}

struct Landscape: View {
    var body: some View {
        Canvas { context, size in context.withCGContext { Art($0).landscape(size.width, size.height) } }
            .clipShape(RoundedRectangle(cornerRadius: 17, style: .circular))
            .accessibilityHidden(true)
    }
}

/// Two transcript sheets and a level badge for an empty history.
struct EmptyArt: View {
    var body: some View {
        Canvas { context, size in context.withCGContext { Art($0).empty(size.width / 2, size.height / 2) } }
            .overlay { Icon(.wave, 20).foregroundStyle(Color(hex: 0xc5f8d5)).offset(x: 19, y: 15) }
            .frame(width: 110, height: 84)
            .accessibilityHidden(true)
    }
}

/// Draws with the y axis pointing down.
struct Art {
    let c: CGContext
    init(_ context: CGContext) { c = context }

    private func color(_ hex: UInt32, _ alpha: CGFloat = 1) -> CGColor {
        CGColor(srgbRed: CGFloat(hex >> 16 & 255) / 255, green: CGFloat(hex >> 8 & 255) / 255, blue: CGFloat(hex & 255) / 255, alpha: alpha)
    }
    private func fill(_ hex: UInt32, _ alpha: CGFloat, _ path: CGPath) {
        c.setFillColor(color(hex, alpha))
        c.addPath(path)
        c.fillPath()
    }
    private func round(_ hex: UInt32, _ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat, _ r: CGFloat) {
        fill(hex, 1, CGPath(roundedRect: CGRect(x: x, y: y, width: w, height: h), cornerWidth: min(r, w / 2), cornerHeight: min(r, h / 2), transform: nil))
    }
    private func polygon(_ hex: UInt32, _ points: [CGPoint]) {
        let path = CGMutablePath()
        path.addLines(between: points)
        path.closeSubpath()
        fill(hex, 1, path)
    }
    private func stroke(_ hex: UInt32, _ path: CGPath, _ width: CGFloat) {
        c.setStrokeColor(color(hex))
        c.setLineWidth(width)
        c.setLineCap(.round)
        c.setLineJoin(.round)
        c.addPath(path)
        c.strokePath()
    }
    private func gradient(_ stops: [(CGFloat, UInt32, CGFloat)]) -> CGGradient {
        CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB), colors: stops.map { color($0.1, $0.2) } as CFArray, locations: stops.map { $0.0 })!
    }
    private func linear(_ rect: CGRect, _ from: CGPoint, _ to: CGPoint, _ stops: [(CGFloat, UInt32, CGFloat)]) {
        c.saveGState()
        c.clip(to: rect)
        c.drawLinearGradient(gradient(stops), start: from, end: to, options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
        c.restoreGState()
    }

    func logo(_ size: CGFloat) {
        let k = size / 32
        round(0x105b48, 0, 0, size, size, 9 * k)
        for (i, h) in [6.0, 14, 21, 12, 6].enumerated() {
            round(i < 3 ? 0xc7ffbd : 0xeeffdd, (6.1 + 4.25 * CGFloat(i)) * k, (16 - h / 2) * k, 2.8 * k, h * k, 1.4 * k)
        }
    }

    func empty(_ x: CGFloat, _ y: CGFloat) {
        for (degrees, hex, shift) in [(-12.0, UInt32(0xe1eee5), -7.0), (9, 0xfbfdf8, 5)] {
            c.saveGState()
            c.translateBy(x: x, y: y)
            c.rotate(by: degrees * .pi / 180)
            let sheet = CGPath(roundedRect: CGRect(x: shift - 21, y: -27, width: 42, height: 54), cornerWidth: 6, cornerHeight: 6, transform: nil)
            fill(hex, 1, sheet)
            stroke(0xaac7b7, sheet, 1.3)
            for (i, length) in [25.0, 22, 17].enumerated() {
                let line = CGMutablePath()
                line.move(to: CGPoint(x: shift - 12, y: -14 + CGFloat(i) * 7))
                line.addLine(to: CGPoint(x: shift - 12 + length, y: -14 + CGFloat(i) * 7))
                stroke(0x82ad99, line, 2)
            }
            c.restoreGState()
        }
        round(0x105b48, x + 4, y, 30, 30, 15)
        for (dx, dy, r) in [(-42.0, -9.0, 4.0), (35, -25, 5), (43, -16, 2)] {
            polygon(0x75a38c, [(0, -1.3), (0.25, -0.25), (1, 0), (0.25, 0.25), (0, 1.3), (-0.25, 0.25), (-1, 0), (-0.25, -0.25)]
                .map { (a: CGFloat, b: CGFloat) in CGPoint(x: x + dx + a * r, y: y + dy + b * r) })
        }
    }

    /// The misty mountain lake, anchored to the trailing edge.
    func landscape(_ w: CGFloat, _ h: CGFloat) {
        typealias Line = [(CGFloat, CGFloat)]
        let hero: UInt32 = 0xe6f1e7
        c.setFillColor(color(hero))
        c.fill(CGRect(x: 0, y: 0, width: w, height: h))
        let (sx, sy) = (min(w / 665, 1.16), h / 200)
        func t(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: w + (x - 720) * sx, y: y * sy) }
        let rng = PythonRandom(107)
        linear(CGRect(x: t(220, 0).x, y: 0, width: 510 * sx, height: 200 * sy), .zero, CGPoint(x: 0, y: 150 * sy), [(0, 0xc1ded8, 1), (1, 0xfff5d5, 1)])
        c.saveGState()
        c.translateBy(x: t(579, 68).x, y: t(579, 68).y)
        c.scaleBy(x: sx, y: sy)
        c.drawRadialGradient(gradient([(0, 0xfff8cf, 1), (1, 0xfff9dc, 0)]), startCenter: .zero, startRadius: 0, endCenter: .zero, endRadius: 110, options: [])
        c.restoreGState()
        let sun = t(579, 68)
        fill(0xfffce1, 1, CGPath(ellipseIn: CGRect(x: sun.x - 29 * sx, y: sun.y - 29 * sy, width: 58 * sx, height: 58 * sy), transform: nil))
        for (x, y, k) in [(485.0, 60.0, 0.75), (505, 47, 1.1), (526, 56, 0.56)] {
            let bird = CGMutablePath()
            bird.move(to: t(x - 6 * k, y - 2 * k))
            bird.addQuadCurve(to: t(x, y + 2 * k), control: t(x - 2 * k, y - 2 * k))
            bird.addQuadCurve(to: t(x + 7 * k, y - 4 * k), control: t(x + 2 * k, y - 2 * k))
            stroke(0x45695e, bird, 1.4 * sx)
        }
        func tree(_ x: CGFloat, _ y: CGFloat, _ h: CGFloat, _ hex: UInt32) {
            var sides: [[CGPoint]] = [[], []]
            for (n, side) in [-1.0, 1].enumerated() {
                for i in 1..<10 {
                    let dy = h * CGFloat(i) / 10
                    let width = (dy * 0.15 + h * 0.021) * rng.uniform(0.72, 1.2)
                    sides[n].append(t(x + width * side, y - h + dy))
                    sides[n].append(t(x + width * side * 0.53, y - h + dy - h * 0.015))
                }
            }
            polygon(hex, [t(x, y - h)] + sides[0] + [t(x, y)] + sides[1].reversed())
        }
        func ridge(_ line: Line, _ detail: CGFloat) -> Line {
            var out: Line = []
            func add(_ a: (CGFloat, CGFloat), _ b: (CGFloat, CGFloat), _ d: CGFloat) {
                if b.0 - a.0 < 2 { out.append(a); return }
                let middle = ((a.0 + b.0) / 2, (a.1 + b.1) / 2 + rng.uniform(-d, d))
                add(a, middle, d * 0.62)
                add(middle, b, d * 0.62)
            }
            for (a, b) in zip(line, line.dropFirst()) { add(a, b, detail) }
            out.append(line[line.count - 1])
            return out
        }
        func mountain(_ line: Line, _ hex: UInt32, _ noise: CGFloat, _ trees: CGFloat) {
            let top = ridge(line, noise)
            polygon(hex, top.map { t($0.0, $0.1) } + [t(top[top.count - 1].0, 208), t(top[0].0, 208)])
            if trees > 0 { for p in top { tree(p.0, p.1 + 2, trees * rng.uniform(0.25, 1.35), hex) } }
        }
        mountain([(260, 124), (370, 93), (417, 109), (469, 81), (511, 97), (532, 89), (575, 114), (634, 70), (664, 84), (727, 42)], 0xbad4bd, 5.5, 0)
        mountain([(240, 130), (358, 115), (438, 94), (508, 129), (567, 113), (585, 118), (653, 90), (695, 69), (725, 77)], 0x93bdae, 4, 0)
        mountain([(250, 138), (360, 119), (405, 110), (485, 140), (568, 132), (618, 112), (666, 108), (725, 82)], 0x74a79a, 2, 4)
        let lake = t(240, 139)
        linear(CGRect(x: lake.x, y: lake.y, width: 490 * sx, height: 70 * sy), CGPoint(x: 0, y: lake.y), CGPoint(x: 0, y: 205 * sy), [(0, 0xeaf1ce, 1), (1, 0x80b4a1, 1)])
        c.setFillColor(color(0xffffea, 149 / 255))
        for _ in 0..<85 {
            let x = rng.gauss(559, 40), y = rng.uniform(139, 200), length = rng.uniform(3, 27)
            c.fill(CGRect(origin: t(x, y), size: CGSize(width: length * sx, height: 0.85 * sy)))
        }
        mountain([(240, 147), (379, 113), (425, 129), (474, 138), (493, 149), (520, 151), (546, 157), (400, 164)], 0x649983, 1, 5)
        mountain([(506, 202), (605, 173), (553, 159), (599, 149), (621, 136), (655, 135), (723, 101)], 0x518c7a, 1.3, 10)
        mountain([(330, 162), (378, 130), (435, 148), (460, 161), (508, 174), (570, 195), (600, 204)], 0x3a7b65, 1.2, 12)
        mountain([(514, 210), (584, 182), (612, 173), (669, 157), (724, 130)], 0x326d5d, 2, 15)
        mountain([(425, 205), (493, 190), (523, 193), (578, 205), (637, 179), (730, 148)], 0x1d594c, 2, 9)
        for (x, y, h) in [(629.0, 187.0, 45.0), (642, 187, 32), (660, 184, 81), (679, 179, 56), (698, 172, 99), (719, 187, 113), (478, 194, 44), (458, 191, 73), (439, 181, 54)] {
            tree(x, y, h, 0x1d594c)
        }
        mountain([(528, 210), (628, 197), (725, 169)], 0x104839, 2, 9)
        for (x, y, h) in [(639.0, 209.0, 46.0), (680, 192, 50), (709, 190, 75), (723, 181, 85)] { tree(x, y, h, 0x104839) }
        linear(CGRect(x: t(218, 0).x, y: 0, width: 308 * sx, height: h), t(305, 0), CGPoint(x: t(518, 0).x, y: 0),
               [(0, hero, 1), (0.46, hero, 190 / 255), (1, hero, 0)])
    }
}

/// Python's random.Random (MT19937), so the trees and ridges match Windows exactly.
final class PythonRandom {
    private var mt = [UInt32](repeating: 0, count: 624)
    private var i = 624
    private var spare: Double?

    init(_ seed: UInt32) {
        mt[0] = 19650218
        for i in 1..<624 { mt[i] = (mt[i - 1] ^ (mt[i - 1] >> 30)) &* 1812433253 &+ UInt32(i) }
        var i = 1
        func next() { i += 1; if i == 624 { mt[0] = mt[623]; i = 1 } }
        for _ in 0..<624 { mt[i] = (mt[i] ^ ((mt[i - 1] ^ (mt[i - 1] >> 30)) &* 1664525)) &+ seed; next() }
        for _ in 0..<623 { mt[i] = (mt[i] ^ ((mt[i - 1] ^ (mt[i - 1] >> 30)) &* 1566083941)) &- UInt32(i); next() }
        mt[0] = 0x8000_0000
    }

    private func word() -> UInt32 {
        if i == 624 {
            for k in 0..<624 {
                let y = (mt[k] & 0x8000_0000) | (mt[(k + 1) % 624] & 0x7fff_ffff)
                mt[k] = mt[(k + 397) % 624] ^ (y >> 1) ^ (y & 1 != 0 ? 0x9908_b0df : 0)
            }
            i = 0
        }
        var y = mt[i]
        i += 1
        y ^= y >> 11
        y ^= (y << 7) & 0x9d2c_5680
        y ^= (y << 15) & 0xefc6_0000
        return y ^ (y >> 18)
    }

    func next() -> Double {
        let a = Double(word() >> 5), b = Double(word() >> 6)
        return (a * 67108864 + b) / 9007199254740992
    }
    func uniform(_ a: CGFloat, _ b: CGFloat) -> CGFloat { a + (b - a) * next() }
    func gauss(_ mean: CGFloat, _ deviation: CGFloat) -> CGFloat {
        if let z = spare { spare = nil; return mean + z * deviation }
        let turn = next() * 2 * .pi
        let r = (-2 * log(1 - next())).squareRoot()
        spare = sin(turn) * r
        return mean + cos(turn) * r * deviation
    }
}
