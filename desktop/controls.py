"""Shared controls for the Diktant desktop window."""

from math import ceil

from PySide6.QtCore import QPointF, QRectF, QSize, Qt
from PySide6.QtGui import QColor, QPainter, QPainterPath, QPen, QRegion
from PySide6.QtWidgets import (
    QCheckBox,
    QComboBox,
    QFrame,
    QListView,
    QMenu,
    QSizePolicy,
    QStyle,
    QStyledItemDelegate,
    QTextEdit,
    QWidget,
)

from .art import GREEN, INK, MUTED, draw_mark, icon

FIELD_WIDTH = 282


class ActionMenu(QMenu):
    """Keep QMenu's keyboard and mouse handling, painting inside a transparent gutter."""

    shadow_margin = 10
    radius = 11

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setWindowFlags(Qt.Popup | Qt.FramelessWindowHint | Qt.NoDropShadowWindowHint)
        self.setAttribute(Qt.WA_TranslucentBackground)
        m = self.shadow_margin
        self.setContentsMargins(m, m, m, m)

    def resizeEvent(self, event):
        super().resizeEvent(event)
        # Keep the binary Windows clip outside the antialiased edge of the card.
        path = QPainterPath()
        radius = self.radius + self.shadow_margin
        path.addRoundedRect(QRectF(self.rect()), radius, radius)
        self.setMask(QRegion(path.toFillPolygon().toPolygon()))

    def paintEvent(self, event):
        with QPainter(self) as p:
            p.setRenderHint(QPainter.Antialiasing)
            card = QRectF(self.contentsRect())
            p.setPen(Qt.NoPen)
            for spread, alpha in enumerate((8, 7, 6, 5, 4, 3, 2, 1)):
                p.setBrush(QColor(10, 32, 25, alpha))
                rect = card.translated(0, 2).adjusted(-spread, -spread, spread, spread)
                p.drawRoundedRect(rect, self.radius + spread, self.radius + spread)
            p.setPen(QPen(QColor("#d8e2dc"), 1))
            p.setBrush(QColor("white"))
            p.drawRoundedRect(card.adjusted(0.5, 0.5, -0.5, -0.5), self.radius, self.radius)

            for action in self.actions():
                row = self.actionGeometry(action)
                if not row.intersects(event.rect()):
                    continue
                if action.isSeparator():
                    p.setPen(QPen(QColor("#dfe7e1"), 0))
                    p.drawLine(row.left() + 8, row.center().y(), row.right() - 8, row.center().y())
                    continue
                selected = action == self.activeAction()
                if selected:
                    p.setPen(Qt.NoPen)
                    p.setBrush(QColor("#e2efe7"))
                    p.drawRoundedRect(row, 7, 7)
                mark = QRectF(row.left() + 9, QRectF(row).center().y() - 8, 16, 16)
                if action.isChecked():
                    draw_mark(p, "check", GREEN, mark, 2.6)
                elif not action.icon().isNull():
                    action.icon().paint(p, mark.toRect())
                p.setPen(QColor(GREEN if selected else INK))
                p.drawText(row.adjusted(34, 0, -10, 0), Qt.AlignLeft | Qt.AlignVCenter, action.text())


class Divider(QWidget):
    """A cosmetic pen stays one physical pixel thick at fractional display scales."""

    def __init__(self):
        super().__init__()
        self.setFixedHeight(1)

    def paintEvent(self, event):
        with QPainter(self) as p:
            p.setPen(QPen(QColor("#dfe7e1"), 0))
            p.drawLine(QPointF(0, 0.5), QPointF(self.width(), 0.5))


class RowText(QTextEdit):
    """Selectable plain text that wraps even unbroken terms and leaves scrolling to the list."""

    def __init__(self, text, color=INK):
        super().__init__()
        self.setReadOnly(True)
        self.setFocusPolicy(Qt.NoFocus)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setVerticalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Fixed)
        self.setStyleSheet(f"QTextEdit {{ border: 0; background: transparent; color: {color}; font-size: 15px; }}")
        self.document().setDocumentMargin(0)
        self.document().documentLayout().documentSizeChanged.connect(self.fit)
        self.setPlainText(text)

    def fit(self, size):
        self.setFixedHeight(ceil(size.height()))

    def wheelEvent(self, event):
        event.ignore()


class Switch(QCheckBox):
    def __init__(self, title, checked):
        super().__init__()
        self.setAccessibleName(title)
        self.setChecked(checked)
        self.setFixedSize(44, 30)
        self.setCursor(Qt.PointingHandCursor)
        self.setFocusPolicy(Qt.TabFocus)

    def hitButton(self, pos):
        return self.rect().contains(pos)

    def paintEvent(self, event):
        with QPainter(self) as p:
            p.setRenderHint(QPainter.Antialiasing)
            p.setPen(Qt.NoPen)
            if not self.isEnabled():
                p.setOpacity(0.52)
            if self.hasFocus():
                p.setBrush(Qt.NoBrush)
                p.setPen(QPen(QColor("#478f76"), 1.25))
                p.drawRoundedRect(QRectF(1, 1, 42, 28), 14, 14)
                p.setPen(Qt.NoPen)
            color = QColor(GREEN if self.isChecked() else "#93a59d")
            p.setBrush(color.darker(114) if self.underMouse() else color)
            p.drawRoundedRect(QRectF(4, 4, 36, 22), 11, 11)
            p.setBrush(QColor("white"))
            p.drawEllipse(QRectF(21 if self.isChecked() else 7, 7, 16, 16))


def choice_parts(text):
    """Keep the exact device identifier in the model, including truncated MME names."""
    name, _, driver = text.rpartition("  ·  ")
    if not name:
        return text, "", ""
    name, _, hardware = name.partition(" (")
    return name.strip(), driver, hardware.strip().removesuffix(")")


def draw_choice(p, area, text, color):
    p.setPen(QColor(color))
    text = p.fontMetrics().elidedText(text, Qt.ElideRight, area.width())
    p.drawText(area, Qt.AlignLeft | Qt.AlignVCenter, text)


class ChoiceDelegate(QStyledItemDelegate):
    """Distinguish the saved value from the highlighted keyboard or mouse row."""

    def __init__(self, combo):
        super().__init__(combo)
        self.combo = combo
        self.check = icon("check", GREEN)

    def sizeHint(self, option, index):
        _, driver, _ = choice_parts(index.data())
        return QSize(0, 54 if driver else 38)

    def paint(self, p, option, index):
        p.save()
        p.setRenderHint(QPainter.Antialiasing)
        row = option.rect.adjusted(0, 1, 0, -1)
        current = index.row() == self.combo.currentIndex()
        if option.state & (QStyle.State_Selected | QStyle.State_MouseOver) or current:
            p.setPen(Qt.NoPen)
            p.setBrush(QColor("#e1efe6" if current else "#eef4f0"))
            p.drawRoundedRect(row, 6, 6)
        p.setFont(option.font)
        area = row.adjusted(10, 0, -32, 0)
        name, driver, hardware = choice_parts(index.data())
        title = area.adjusted(0, 0, 0, -18) if driver else area
        draw_choice(p, title, name, GREEN if current else INK)
        if driver:
            font = p.font()
            font.setPixelSize(12)
            p.setFont(font)
            detail = f"{driver}  ·  {hardware}" if hardware else driver
            draw_choice(p, area.adjusted(0, 20, 0, 0), detail, MUTED)
        if current:
            self.check.paint(p, row.right() - 24, row.center().y() - 7, 16, 16)
        p.restore()


class Combo(QComboBox):
    def __init__(self, names, current, title):
        super().__init__()
        self.setAccessibleName(title)
        self.addItems(names)
        self.setCurrentText(current)
        self.setFixedSize(FIELD_WIDTH, 38)
        self.setCursor(Qt.PointingHandCursor)
        self.arrow = icon("down", MUTED)
        self.setView(QListView())
        self.view().setMouseTracking(True)
        self.view().setCursor(Qt.PointingHandCursor)
        self.view().setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setMaxVisibleItems(8)
        self.setItemDelegate(ChoiceDelegate(self))
        popup = self.view().window()
        popup.setFrameShape(QFrame.NoFrame)
        # Windows shadows follow the full rectangular window, including transparent margins.
        popup.setWindowFlags(popup.windowFlags() | Qt.FramelessWindowHint | Qt.NoDropShadowWindowHint)
        popup.setAttribute(Qt.WA_TranslucentBackground)
        popup.setObjectName("choicePopup")
        popup.setStyleSheet("QFrame#choicePopup { background: transparent; border: 0; }")
        popup.setContentsMargins(0, 5, 0, 5)
        for i in range(self.count()):
            text = self.itemText(i)
            if choice_parts(text)[1]:
                self.setItemData(i, text, Qt.ToolTipRole)
        self.currentTextChanged.connect(self.update_hint)
        self.update_hint()

    def update_hint(self):
        text = self.currentText()
        self.setToolTip(text if choice_parts(text)[1] else "")

    def wheelEvent(self, event):
        event.ignore()

    def showPopup(self):
        # Let Qt choose above or below the field before the popup becomes visible.
        super().showPopup()
        self.update()

    def hidePopup(self):
        super().hidePopup()
        self.update()

    def paintEvent(self, event):
        with QPainter(self) as p:
            p.setRenderHint(QPainter.Antialiasing)
            opened = self.view().isVisible()
            color = "#a5bbb0" if self.underMouse() else "#d2ded7"
            if opened or self.hasFocus():
                color = "#478f76"
            p.setPen(QPen(QColor(color), 1))
            p.setBrush(QColor("white" if self.isEnabled() else "#f5f7f5"))
            p.drawRoundedRect(QRectF(self.rect()).adjusted(0.5, 0.5, -0.5, -0.5), 9, 9)
            area = self.rect().adjusted(12, 0, -36, 0)
            name, driver, _ = choice_parts(self.currentText())
            if driver:
                p.save()
                font = p.font()
                font.setPixelSize(12)
                p.setFont(font)
                p.setPen(QColor(MUTED))
                p.drawText(area, Qt.AlignRight | Qt.AlignVCenter, driver)
                area.adjust(0, 0, -p.fontMetrics().horizontalAdvance(driver) - 12, 0)
                p.restore()
            draw_choice(p, area, name, INK if self.isEnabled() else MUTED)
            p.translate(self.width() - 19, self.height() / 2)
            if opened:
                p.rotate(180)
            self.arrow.paint(p, -8, -8, 16, 16)
