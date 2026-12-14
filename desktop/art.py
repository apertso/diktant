"""Small vector marks, the terrain illustration and the floating microphone."""

from itertools import pairwise
from random import Random

from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import (
    QColor,
    QIcon,
    QLinearGradient,
    QPainter,
    QPainterPath,
    QPen,
    QPixmap,
    QPolygonF,
    QRadialGradient,
)
from PySide6.QtSvg import QSvgRenderer
from PySide6.QtWidgets import QWidget

INK = "#162f28"
GREEN = "#105b48"
MINT = "#c5f8d5"
MUTED = "#63726c"

MARKS = {
    "mic": '<rect x="8.5" y="2" width="7" height="13" rx="3.5"/><path d="M5 11a7 7 0 0 0 14 0m-7 7v4"/>',
    "home": '<path d="M3 10 12 3l9 7v10a1 1 0 0 1-1 1h-5v-8H9v8H4a1 1 0 0 1-1-1Z"/>',
    "book": '<path d="M5 18V5q0-2 2-2h12v14H7a2 2 0 0 0 0 4h12M9 3v7l2-1.6L13 10V3M18 17v4"/>',
    "gear": '<circle cx="12" cy="12" r="3.4"/><path d="M10 2h4l.6 2.4 2 .9 2.3-1.1 2.4 3.5-1.8 1.8.2 2.4 2 1.4-1.4 4-2.6-.2-1.7 1.5-.3 2.5-4.1.8-1.2-2.1-2.2-.7-2.3 1.1-2.8-3 1.3-2.3-.6-2.3-2-1.3.8-4 2.6-.1 1.4-1.8-.2-2.1Z"/>',
    "lock": '<rect x="4.5" y="10" width="15" height="11" rx="2.5"/><path d="M7.5 10V7a4.5 4.5 0 0 1 9 0v3M12 14v3"/>',
    "shield": '<path d="M12 2 4 5v6q0 7 8 11 8-4 8-11V5Z M8.7 11.6l2.4 2.4 4.5-4.6"/>',
    "cloud": '<path d="M6.5 18a4.5 4.5 0 0 1-.7-8.95 6.5 6.5 0 0 1 12.63 1.03A4 4 0 0 1 18 18Z"/>',
    "copy": '<rect x="8" y="8" width="13" height="13" rx="2.5"/><path d="M5 16q-2 0-2-2V5q0-2 2-2h9q2 0 2 2"/>',
    "trash": '<path d="M3 6h18M6 6l1 14q0 1 1 1h8q1 0 1-1l1-14M9 6V3h6v3m-5 4v7m4-7v7"/>',
    "close": '<path d="m6 6 12 12M6 18 18 6"/>',
    "min": '<path d="M5 12h14"/>',
    "max": '<rect x="5" y="5" width="14" height="14" rx="1"/>',
    "restore": '<path d="M8 8V5h11v11h-3"/><rect x="5" y="8" width="11" height="11" rx="1"/>',
    "plus": '<path d="M12 5v14M5 12h14"/>',
    "arrow": '<path d="M4 12h15m-6-6 6 6-6 6"/>',
    "check": '<path d="m4 12 5 5L20 6"/>',
    "power": '<path d="M12 2v10M6.6 5.2a9 9 0 1 0 10.8 0"/>',
    "stop": '<rect x="6" y="6" width="12" height="12" rx="2" fill="currentColor"/>',
    "dots": '<path stroke-width="3" d="M5 12h.1m6.8 0h.1m6.8 0h.1"/>',
    "clock": '<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>',
    "wave": '<path d="M3 10v4m4-8v12m5-15v18m5-14v10m4-7v4"/>',
    "down": '<path d="m6 9 6 6 6-6"/>',
    "Left": '<rect x="2" y="4" width="20" height="16" rx="3"/><path stroke-width="2.5" d="M6 9v6"/>',
    "Right": '<rect x="2" y="4" width="20" height="16" rx="3"/><path stroke-width="2.5" d="M18 9v6"/>',
    "Bottom": '<rect x="2" y="4" width="20" height="16" rx="3"/><path stroke-width="2.5" d="M9 16h6"/>',
}


def draw_mark(p, name, color, rect, weight=1.75):
    body = MARKS[name].replace("currentColor", color)
    data = (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" '
        f'stroke="{color}" stroke-width="{weight}" stroke-linecap="round" '
        f'stroke-linejoin="round">{body}</svg>'
    )
    QSvgRenderer(data.encode()).render(p, rect)


def icon(name, color=INK):
    def pixmap(tint):
        pm = QPixmap(72, 72)
        pm.fill(Qt.transparent)
        with QPainter(pm) as p:
            draw_mark(p, name, tint, QRectF(0, 0, 72, 72))
        return pm

    result = QIcon(pixmap(color))
    if color == "#ffffff":
        result.addPixmap(pixmap("#60766a"), QIcon.Disabled)
    return result


def logo():
    pm = QPixmap(256, 256)
    pm.fill(Qt.transparent)
    with QPainter(pm) as p:
        p.setRenderHint(QPainter.Antialiasing)
        p.scale(8, 8)
        p.setPen(Qt.NoPen)
        p.setBrush(QColor(GREEN))
        p.drawRoundedRect(QRectF(0, 0, 32, 32), 9, 9)
        for i, size in enumerate([6, 14, 21, 12, 6]):
            p.setBrush(QColor("#c7ffbd" if i < 3 else "#eeffdd"))
            p.drawRoundedRect(QRectF(6.1 + 4.25 * i, 16 - size / 2, 2.8, size), 1.4, 1.4)
    return QIcon(pm)


def _tree(p, rng, x, y, h, color):
    p.setBrush(QColor(color))
    p.setPen(Qt.NoPen)
    path = QPainterPath(QPointF(x, y - h))
    for side in (-1, 1):
        path.moveTo(x, y - h)
        for i in range(1, 10):
            dy = h * i / 10
            width = (dy * 0.15 + h * 0.021) * rng.uniform(0.72, 1.2)
            path.lineTo(x + width * side, y - h + dy)
            path.lineTo(x + width * side * 0.53, y - h + dy - h * 0.015)
        path.lineTo(x, y)
        path.closeSubpath()
    p.drawPath(path)


def _ridge(rng, line, detail):
    result = []

    def add(a, b, d):
        if b[0] - a[0] < 2:
            result.append(a)
            return
        mid = ((a[0] + b[0]) / 2, (a[1] + b[1]) / 2 + rng.uniform(-d, d))
        add(a, mid, d * 0.62)
        add(mid, b, d * 0.62)

    for a, b in pairwise(line):
        add(a, b, detail)
    return result + [line[-1]]


def landscape(size, dpr):
    """Render a misty mountain lake, anchored to the trailing edge of the banner."""
    pm = QPixmap(size * dpr)
    pm.setDevicePixelRatio(dpr)
    pm.fill(Qt.transparent)
    rng = Random(107)
    with QPainter(pm) as p:
        p.setRenderHint(QPainter.Antialiasing)
        clip = QPainterPath()
        clip.addRoundedRect(QRectF(0, 0, size.width(), size.height()), 17, 17)
        p.setClipPath(clip)
        base = "#e6f1e7"
        p.fillRect(pm.rect(), QColor(base))
        p.translate(size.width(), 0)
        p.scale(min(1.16, size.width() / 665), size.height() / 200)
        p.translate(-720, 0)
        sky = QLinearGradient(0, 0, 0, 150)
        sky.setColorAt(0, QColor("#c1ded8"))
        sky.setColorAt(1, QColor("#fff5d5"))
        p.fillRect(220, 0, 510, 200, sky)
        p.setPen(Qt.NoPen)
        sun = QPointF(579, 68)
        haze = QRadialGradient(sun, 110)
        haze.setColorAt(0, QColor("#fff8cf"))
        haze.setColorAt(1, QColor("#00fff9dc"))
        p.setBrush(haze)
        p.drawEllipse(sun, 110, 110)
        p.setBrush(QColor("#fffce1"))
        p.drawEllipse(sun, 29, 29)
        for x, y, scale in [(485, 60, 0.75), (505, 47, 1.1), (526, 56, 0.56)]:
            p.setBrush(Qt.NoBrush)
            p.setPen(QPen(QColor("#45695e"), 1.4, Qt.SolidLine, Qt.RoundCap))
            bird = QPainterPath(QPointF(x - 6 * scale, y - 2 * scale))
            bird.quadTo(x - 2 * scale, y - 2 * scale, x, y + 2 * scale)
            bird.quadTo(x + 2 * scale, y - 2 * scale, x + 7 * scale, y - 4 * scale)
            p.drawPath(bird)
        p.setPen(Qt.NoPen)

        def mountain(points, color, noise=4, trees=0):
            line = _ridge(rng, points, noise)
            p.setBrush(QColor(color))
            base = [(line[-1][0], 208), (line[0][0], 208)]
            p.drawPolygon(QPolygonF([QPointF(x, y) for x, y in line + base]))
            if trees:
                for x, y in line:
                    _tree(p, rng, x, y + 2, trees * rng.uniform(0.25, 1.35), color)

        mountain(
            [
                (260, 124),
                (370, 93),
                (417, 109),
                (469, 81),
                (511, 97),
                (532, 89),
                (575, 114),
                (634, 70),
                (664, 84),
                (727, 42),
            ],
            "#bad4bd",
            5.5,
        )
        mountain(
            [
                (240, 130),
                (358, 115),
                (438, 94),
                (508, 129),
                (567, 113),
                (585, 118),
                (653, 90),
                (695, 69),
                (725, 77),
            ],
            "#93bdae",
            4,
        )
        mountain(
            [(250, 138), (360, 119), (405, 110), (485, 140), (568, 132), (618, 112), (666, 108), (725, 82)],
            "#74a79a",
            2,
            4,
        )
        lake = QLinearGradient(0, 139, 0, 205)
        lake.setColorAt(0, QColor("#eaf1ce"))
        lake.setColorAt(1, QColor("#80b4a1"))
        p.fillRect(240, 139, 490, 70, lake)
        for i in range(85):
            x = rng.gauss(559, 40)
            p.fillRect(QRectF(x, rng.uniform(139, 200), rng.uniform(3, 27), 0.85), QColor("#95ffffea"))
        mountain(
            [(240, 147), (379, 113), (425, 129), (474, 138), (493, 149), (520, 151), (546, 157), (400, 164)],
            "#649983",
            1,
            5,
        )
        mountain(
            [(506, 202), (605, 173), (553, 159), (599, 149), (621, 136), (655, 135), (723, 101)],
            "#518c7a",
            1.3,
            10,
        )
        mountain(
            [(330, 162), (378, 130), (435, 148), (460, 161), (508, 174), (570, 195), (600, 204)],
            "#3a7b65",
            1.2,
            12,
        )
        mountain([(514, 210), (584, 182), (612, 173), (669, 157), (724, 130)], "#326d5d", 2, 15)
        mountain([(425, 205), (493, 190), (523, 193), (578, 205), (637, 179), (730, 148)], "#1d594c", 2, 9)
        for x, y, h in [
            (629, 187, 45),
            (642, 187, 32),
            (660, 184, 81),
            (679, 179, 56),
            (698, 172, 99),
            (719, 187, 113),
            (478, 194, 44),
            (458, 191, 73),
            (439, 181, 54),
        ]:
            _tree(p, rng, x, y, h, "#1d594c")
        mountain([(528, 210), (628, 197), (725, 169)], "#104839", 2, 9)
        for x, y, h in [(639, 209, 46), (680, 192, 50), (709, 190, 75), (723, 181, 85)]:
            _tree(p, rng, x, y, h, "#104839")
        fade = QLinearGradient(305, 0, 518, 0)
        fade.setColorAt(0, QColor(base))
        fade.setColorAt(0.46, QColor("#bee6f1e7"))
        fade.setColorAt(1, QColor("#00e6f1e7"))
        p.fillRect(218, 0, 308, 208, fade)
    return pm


class EmptyArt(QWidget):
    def __init__(self):
        super().__init__()
        self.setFixedSize(114, 84)

    def paintEvent(self, event):
        with QPainter(self) as p:
            p.setRenderHint(QPainter.Antialiasing)
            p.translate(57, 42)
            for rotation, color, x in [(-12, "#e1eee5", -7), (9, "#fbfdf8", 5)]:
                p.save()
                p.rotate(rotation)
                p.translate(x, 0)
                p.setPen(QPen(QColor("#aac7b7"), 1.3))
                p.setBrush(QColor(color))
                p.drawRoundedRect(QRectF(-21, -27, 42, 54), 6, 6)
                p.setPen(QPen(QColor("#82ad99"), 2, Qt.SolidLine, Qt.RoundCap))
                for i, width in enumerate([25, 22, 17]):
                    p.drawLine(-12, -14 + i * 7, width - 12, -14 + i * 7)
                p.restore()
            p.setPen(Qt.NoPen)
            p.setBrush(QColor(GREEN))
            p.drawEllipse(QPointF(19, 15), 15, 15)
            draw_mark(p, "wave", MINT, QRectF(9, 5, 20, 20), 2.1)
            p.setBrush(QColor("#75a38c"))
            for x, y, r in [(-42, -9, 4), (35, -25, 5), (43, -16, 2)]:
                p.drawPolygon(
                    QPolygonF(
                        [
                            QPointF(x + dx * r, y + dy * r)
                            for dx, dy in [
                                (0, -1.3),
                                (0.25, -0.25),
                                (1, 0),
                                (0.25, 0.25),
                                (0, 1.3),
                                (-0.25, 0.25),
                                (-1, 0),
                                (-0.25, -0.25),
                            ]
                        ]
                    )
                )
