"""Non-activating dictation indicator that keeps the editor focused."""

import ctypes.wintypes
import math
from collections import deque

import win32con as wc
import win32gui
from PySide6.QtCore import (
    QEasingCurve,
    QPoint,
    QRect,
    QRectF,
    QSize,
    Qt,
    QTimer,
    QVariantAnimation,
    Signal,
)
from PySide6.QtGui import QColor, QCursor, QPainter, QPen
from PySide6.QtWidgets import QApplication, QWidget

from .art import MINT, draw_mark, logo

EDGES = ("Left", "Bottom", "Right")
SIDES = ("Left", "Right")
# Mute wallpaper texture inside the bar and keep the edge visible on graphite.
GRAPHITE = QColor(80, 87, 91, 145)
IDLE_RIM = QColor(255, 255, 255, 85)
MIC_BACKGROUND = QColor("#2f6a58")


def dock_position(work, size, edge="Bottom"):
    """Centre on the selected edge of the usable desktop, excluding the taskbar."""
    dx, dy = work.width() - size.width(), work.height() - size.height()
    x = {"Left": 0, "Right": dx}.get(edge, dx // 2)
    y = dy // 2 if edge in SIDES else dy
    return work.topLeft() + QPoint(x, y)


def nearest_edge(work, cursor):
    # Normalize distances so the bottom is just as easy to reach on a portrait screen.
    x = (cursor.x() - work.left()) / work.width()
    y = (cursor.y() - work.top()) / work.height()
    distances = {"Bottom": 1 - y, "Left": x, "Right": 1 - x}
    return min(distances, key=distances.get)


def shadow(p, rect, radius, *, graphite=False):
    p.setPen(Qt.NoPen)
    if graphite:
        tint, offset = (0, 0, 0), 1
        layers = ((2, 1), (1, 8), (0, 18))
    else:
        tint, offset = (6, 27, 21), 1
        layers = ((4, 6), (3, 10), (2, 14), (1, 21))
    for spread, alpha in layers:
        p.setBrush(QColor(*tint, alpha))
        p.drawRoundedRect(
            rect.adjusted(-spread, offset - spread, spread, offset + spread), radius + spread, radius + spread
        )


class DockPreview(QWidget):
    """Click-through drop targets shown only during a drag."""

    def __init__(self):
        super().__init__(
            None,
            Qt.Tool
            | Qt.FramelessWindowHint
            | Qt.WindowStaysOnTopHint
            | Qt.WindowDoesNotAcceptFocus
            | Qt.WindowTransparentForInput
            | Qt.NoDropShadowWindowHint,
        )
        self.setAttribute(Qt.WA_TranslucentBackground)
        self.setAttribute(Qt.WA_ShowWithoutActivating)
        self.selected = None
        self.badge = QRect()
        self.mark = logo()

    def preview(self, work, cursor):
        if self.geometry() != work:
            self.setGeometry(work)
        # Float above the pointer without flipping sides near the edge.
        point = cursor - work.topLeft()
        x = min(point.x() - 17, work.width() - 39)
        y = min(point.y() - 48, work.height() - 39)
        old = self.badge
        self.badge = QRect(max(5, x), max(5, y), 34, 34)
        edge = nearest_edge(work, cursor)
        if self.selected != edge:
            self.selected = edge
            self.update()
        else:
            for rect in (old, self.badge):
                self.update(rect.adjusted(-5, -5, 5, 5))
        if not self.isVisible():
            self.show()

    def paintEvent(self, event):
        with QPainter(self) as p:
            p.setRenderHint(QPainter.Antialiasing)
            p.fillRect(self.rect(), QColor(10, 32, 25, 30))
            for edge in EDGES:
                size = QSize(76, 212) if edge in SIDES else QSize(212, 76)
                target = QRect(dock_position(self.rect(), size, edge), size)
                if not event.rect().intersects(target):
                    continue
                p.save()
                p.translate(QRectF(target).center())
                if edge in SIDES:
                    p.rotate(90)
                active = self.selected == edge
                area = QRectF(-94, -26, 188, 52)
                shadow(p, area, 22)
                p.setPen(QPen(QColor("#86deb2") if active else QColor(255, 255, 255, 55), 1.5))
                p.setBrush(QColor(13, 83, 64, 242) if active else QColor(22, 39, 34, 165))
                p.drawRoundedRect(area, 22, 22)
                p.setPen(Qt.NoPen)
                p.setBrush(QColor(MINT) if active else QColor(238, 250, 243, 170))
                length = 62 if active else 44
                p.drawRoundedRect(QRectF(-length / 2, -3, length, 6), 3, 3)
                p.restore()
            shadow(p, QRectF(self.badge), 10)
            self.mark.paint(p, self.badge)


class FloatingBar(QWidget):
    clicked = Signal()
    cancelled = Signal()
    menu = Signal()
    moved = Signal(str)
    dragging = Signal(bool)

    def __init__(self, edge="Bottom"):
        super().__init__(
            None,
            Qt.Tool
            | Qt.FramelessWindowHint
            | Qt.WindowStaysOnTopHint
            | Qt.WindowDoesNotAcceptFocus
            | Qt.NoDropShadowWindowHint,
        )
        self.setWindowTitle("Diktant microphone")
        self.setAccessibleDescription("Drag to reposition. Right-click for options or to cancel dictation.")
        self.setAttribute(Qt.WA_TranslucentBackground)
        self.setAttribute(Qt.WA_ShowWithoutActivating)
        self.setCursor(Qt.PointingHandCursor)
        self.setMouseTracking(True)
        self.edge = edge if edge in EDGES else "Bottom"
        self.preview = None
        self.stage = ""
        self.message = ""
        self.show_idle = True
        self.drag_origin = None
        self.expand = QVariantAnimation(self, duration=150)
        self.expand.setStartValue(0.0)
        self.expand.setEndValue(1.0)
        self.expand.setEasingCurve(QEasingCurve.OutCubic)
        self.expand.valueChanged.connect(lambda _: self.update())
        self.history = deque([0.0] * 23, maxlen=23)
        self.tick = 0
        self.animation = QTimer(self, interval=45)
        self.animation.timeout.connect(self.animate)
        self.dismiss = QTimer(self, singleShot=True)
        self.dismiss.timeout.connect(lambda: self.set_stage("idle"))
        self.follow = QTimer(self, interval=200)
        self.follow.timeout.connect(self.locate)
        app = QApplication.instance()
        for screen in app.screens():
            self.watch_screen(screen)
        app.screenAdded.connect(self.watch_screen)
        app.screenRemoved.connect(self.locate)
        if app.platformName() == "windows":
            hwnd = int(self.winId())
            style = win32gui.GetWindowLong(hwnd, wc.GWL_EXSTYLE)
            win32gui.SetWindowLong(hwnd, wc.GWL_EXSTYLE, style | 0x08000000)  # WS_EX_NOACTIVATE

    def nativeEvent(self, kind, message):
        if ctypes.wintypes.MSG.from_address(int(message)).message == wc.WM_MOUSEACTIVATE:
            return True, 3  # MA_NOACTIVATE, still deliver the click
        return super().nativeEvent(kind, message)

    def animate(self):
        self.tick += 1
        self.update()

    def watch_screen(self, screen):
        screen.availableGeometryChanged.connect(self.locate)
        screen.geometryChanged.connect(self.locate)
        self.locate()

    def locate(self, *_):
        should_follow = len(QApplication.screens()) > 1
        if should_follow != self.follow.isActive():
            self.follow.start() if should_follow else self.follow.stop()
        if self.preview:
            return
        screen = QApplication.screenAt(QCursor.pos()) or QApplication.primaryScreen()
        if screen:
            point = dock_position(screen.availableGeometry(), self.size(), self.edge)
            if point != self.pos():
                self.move(point)

    def dock(self, edge):
        self.edge = edge if edge in EDGES else "Bottom"
        if self.stage != "notice":
            size = QSize(56 if self.stage in ("idle", "loading") else 96, 36)
            self.setFixedSize(size.transposed() if self.edge in SIDES else size)
        self.locate()
        self.update()

    def set_stage(self, stage, message=""):
        if self.preview:
            self.cancel_drag()
        self.stage, self.message = stage, message
        self.dismiss.stop()
        self.animation.stop()
        if stage == "starting":
            self.history = deque([0.0] * 23, maxlen=23)
        if stage in ("starting", "processing", "loading"):
            self.animation.start()
        # A slim visual line with a forgiving click target. Keep the centre
        # steady between states so a second click lands in the same place.
        if stage == "notice":
            self.dismiss.start(2700)
            self.setFixedSize(self.fontMetrics().horizontalAdvance(message) + 36, 42)
        self.dock(self.edge)
        self.setVisible(self.show_idle or stage not in ("idle", "loading"))
        self.setAccessibleName(
            {
                "idle": "Start dictation",
                "recording": "Stop and insert",
                "notice": message,
                "processing": "Finishing dictation",
                "starting": "Opening microphone",
                "loading": "Loading speech model",
            }.get(stage, stage)
        )
        self.update()

    def progress(self, _seconds, level):
        self.history.append(level)
        self.update()

    def enterEvent(self, event):
        if self.preview or not QRectF(self.rect()).contains(event.position()):
            return
        self.expand.setDirection(QVariantAnimation.Forward)
        self.expand.start()

    def leaveEvent(self, event):
        if self.expand.currentTime() == 0:
            self.expand.stop()
            return
        self.expand.setDirection(QVariantAnimation.Backward)
        self.expand.start()

    def mousePressEvent(self, event):
        if event.button() == Qt.RightButton:
            if self.preview:
                self.cancel_drag()
                return
            if self.stage in ("recording", "starting", "processing"):
                self.cancelled.emit()
            else:
                self.menu.emit()
        elif event.button() == Qt.LeftButton:
            self.drag_origin = event.globalPosition().toPoint()

    def mouseMoveEvent(self, event):
        if self.drag_origin is None:
            return
        cursor = event.globalPosition().toPoint()
        if not self.preview:
            if (cursor - self.drag_origin).manhattanLength() <= 5:
                return
            self.preview = DockPreview()
            self.update()
            self.setCursor(Qt.ClosedHandCursor)
            self.dragging.emit(True)
        screen = QApplication.screenAt(cursor) or self.screen()
        self.preview.preview(screen.availableGeometry(), cursor)

    def cancel_drag(self):
        self.drag_origin = None
        if self.preview:
            self.preview.hide()
            self.preview.deleteLater()
            self.preview = None
            self.setCursor(Qt.PointingHandCursor)
            self.dragging.emit(False)
            self.locate()
            # Mouse capture can deliver a final enter for the old location.
            QTimer.singleShot(0, self.sync_hover)
            self.update()

    def sync_hover(self):
        self.expand.stop()
        hovered = self.geometry().contains(QCursor.pos())
        self.expand.setCurrentTime(self.expand.duration() if hovered else 0)

    def mouseReleaseEvent(self, event):
        if self.drag_origin is None or event.button() != Qt.LeftButton:
            return
        self.drag_origin = None
        if self.preview:
            cursor = event.globalPosition().toPoint()
            screen = QApplication.screenAt(cursor) or self.screen()
            edge = nearest_edge(screen.availableGeometry(), cursor)
            self.cancel_drag()
            self.dock(edge)
            self.moved.emit(edge)
        elif self.stage == "notice":
            self.set_stage("idle")
        elif self.stage in ("idle", "recording"):
            self.clicked.emit()

    def paint_idle(self, p):
        reveal = self.expand.currentValue()
        width, height = 38 + 10 * reveal, 5 + 21 * reveal
        rim = 1 - reveal
        # Align the odd-height idle fill to the pixel grid at 100% scaling.
        body = QRectF(-width / 2, -height / 2 + rim / 2, width, height)
        outer = body.adjusted(-rim, -rim, rim, rim)
        radius = height / 2
        shadow(p, outer, radius + rim, graphite=True)
        # Replace each layer so neither the shadow nor the rim tints the fill.
        p.setCompositionMode(QPainter.CompositionMode_Source)
        if rim:
            p.setBrush(IDLE_RIM)
            p.drawRoundedRect(outer, radius + rim, radius + rim)
        channels = zip(GRAPHITE.getRgb(), MIC_BACKGROUND.getRgb())
        p.setBrush(QColor(*(round(a + (b - a) * reveal) for a, b in channels)))
        p.drawRoundedRect(body, radius, radius)
        if reveal > 0.25:
            p.setCompositionMode(QPainter.CompositionMode_SourceOver)
            if self.edge in SIDES:
                p.rotate(-90)
            p.setOpacity((reveal - 0.25) / 0.75)
            size = 17 * reveal
            draw_mark(p, "mic", MINT, QRectF(-size / 2, -size / 2, size, size), 2.1)

    def paintEvent(self, event):
        # Keep the mouse grab on this non-activating window throughout the drag.
        if self.preview:
            return
        with QPainter(self) as p:
            p.setRenderHint(QPainter.Antialiasing)
            w, h = self.width(), self.height()
            # Fully transparent pixels on a Windows layered window are click-through.
            p.fillRect(self.rect(), QColor(0, 0, 0, 1))
            if self.stage == "notice":
                p.setPen(Qt.NoPen)
                p.setBrush(QColor("#122f28"))
                p.drawRoundedRect(QRectF(4, 5, w - 8, h - 10), 16, 16)
                p.setPen(QColor("#f5fff6"))
                p.drawText(self.rect(), Qt.AlignCenter, self.message)
                return

            p.translate(w / 2, h / 2)
            if self.edge in SIDES:
                p.rotate(90)
            if self.stage == "idle":
                self.paint_idle(p)
                return

            loading = self.stage == "loading"
            width, height = (40, 6) if loading else (84, 24)
            body = QRectF(-width / 2, -height / 2, width, height)
            radius = height / 2
            shadow(p, body, radius)
            p.setBrush(QColor(47, 106, 88, 232) if loading else QColor("#143d33"))
            p.drawRoundedRect(body, radius, radius)
            if loading:
                x = 11 * math.sin(self.tick * 0.15)
                p.setBrush(QColor(MINT))
                p.drawRoundedRect(QRectF(x - 5, -1, 10, 2), 1, 1)
                return

            # Show only mic energy. A travelling pulse indicates preparation or processing.
            p.setBrush(QColor(MINT))
            for i, level in enumerate(self.history):
                if self.stage != "recording":
                    level = 0.55 * max(0, math.cos(i * 0.38 - self.tick * 0.33)) ** 3
                taper = min(1.0, (i + 1) / 4, (len(self.history) - i) / 4)
                size = 2 + 13 * level * taper
                p.drawRoundedRect(QRectF((i - 11) * 2.9 - 0.95, -size / 2, 1.9, size), 0.95, 0.95)
