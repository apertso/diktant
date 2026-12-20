"""Diktant home, dictionary and desktop preferences."""

import ctypes
import getpass
from datetime import datetime

from PySide6.QtCore import QPoint, QSize, Qt, QTimer, QUrl, Signal
from PySide6.QtGui import QDesktopServices, QPainter
from PySide6.QtWidgets import (
    QApplication,
    QFrame,
    QHBoxLayout,
    QLabel,
    QLineEdit,
    QPushButton,
    QScrollArea,
    QSizePolicy,
    QStackedWidget,
    QVBoxLayout,
    QWidget,
)

import groq_editor
from cloud_keys import CloudError

from . import azure_speech, recordings
from .art import GREEN, INK, MUTED, EmptyArt, icon, landscape, logo
from .controls import FIELD_WIDTH, ActionMenu, Combo, Divider, RowText, Switch
from .windows import KEYS

# Keep stored identifiers stable across changes to the displayed editor names.
DEFAULT_CLEANUP = "Polished"
DEFAULT_RECOGNIZER = "azure"
CLEANUP_MODES = {
    "Polished": "On-device AI",
    "Groq (cloud)": "Groq (cloud)",
}

STYLE = """
QWidget { color: #172f28; font-family: 'Segoe UI'; font-size: 14px; }
QWidget#main { background: #fdfefd; border: 1px solid #d5dcd6; }
QWidget#rail { background: #f3f6f2; border-right: 1px solid #e3ebe5; }
QScrollArea, QScrollArea > QWidget > QWidget { background: transparent; border: none; }
QPushButton { background: transparent; border: 1px solid transparent; border-radius: 8px; padding: 5px 9px; }
QPushButton:hover { background: #eaf1ec; }
QPushButton:pressed { background: #dfebe4; }
QPushButton:focus { border-color: #478f76; }
QPushButton:disabled { color: #91a099; }
QPushButton#nav { text-align: left; padding-left: 13px; font-size: 15px; }
QPushButton#nav:checked { color: #0c5844; font-weight: 600; background: #dcece3; }
QPushButton#nav:hover:!checked { background: #e8eee8; }
QPushButton#primary { background: #105b48; color: white; font-weight: 600;
    padding: 7px 17px; border-radius: 9px; }
QPushButton#primary:hover { background: #074a3b; }
QPushButton#primary:pressed { background: #053f32; }
QPushButton#primary:disabled { background: #e5ede8; color: #526a5e; }
QPushButton#stop { background: #923d2c; color: white; font-weight: 600;
    padding: 7px 17px; border-radius: 9px; }
QPushButton#stop:hover { background: #823224; }
QPushButton#small, QPushButton#remove { padding: 0; }
QPushButton#remove:hover, QPushButton#close:hover { background: #fbe4df; }
QPushButton#remove:pressed, QPushButton#close:pressed { background: #f5ccc3; }
QPushButton#close, QPushButton#caption { border-radius: 7px; padding: 0; }
QPushButton#quiet { color: #536961; font-size: 13px; }
QPushButton#quiet:hover { color: #923d2c; background: #fbefec; }
QLineEdit { background: white; padding: 6px 11px; border: 1px solid #d2ded7; border-radius: 9px;
    selection-background-color: #c9e6d6; selection-color: #133529; placeholder-text-color: #74857d; }
QLineEdit:hover:!focus { border-color: #a5bbb0; }
QLineEdit:focus { border-color: #478f76; }
QComboBox { combobox-popup: 0; }
QComboBox QAbstractItemView { background: white; border: 1px solid #d2ded7; padding: 5px;
    border-radius: 10px; outline: 0; }
QMenu { background: white; color: #172f28; border: 1px solid #d2ded7; padding: 5px; }
QMenu::item { padding: 6px 12px; border-radius: 6px; }
QMenu::icon { padding-left: 12px; }
QMenu::item:selected:enabled { background: #e2efe7; color: #105b48; }
QMenu::item:disabled { color: #77877f; }
QMenu::separator { background: #dfe7e1; height: 1px; margin: 4px 8px; }
ActionMenu { background: transparent; border: none; }
ActionMenu::item { padding: 6px 16px; }
QToolTip { color: #f5fff8; background: #183c31; border: none; padding: 5px 8px; font-size: 13px; }
QScrollBar:vertical { width: 6px; background: transparent; margin: 0; }
QScrollBar::handle:vertical { background: #d3ded7; border-radius: 3px; min-height: 36px; }
QScrollBar::handle:vertical:hover { background: #9cb5a7; }
QScrollBar::add-line:vertical, QScrollBar::sub-line:vertical { height: 0; }
QScrollBar::add-page:vertical, QScrollBar::sub-page:vertical { background: transparent; }
"""


def apply_style(app):
    # Windows chooses the standard edit icons from Qt's color scheme.
    # Keep them dark on Diktant's light menus even in Windows dark mode.
    app.styleHints().setColorScheme(Qt.ColorScheme.Light)
    app.setStyle("Fusion")
    app.setStyleSheet(STYLE)


def box(parent=None, horizontal=False, margins=(0, 0, 0, 0), gap=0):
    layout = QHBoxLayout(parent) if horizontal else QVBoxLayout(parent)
    layout.setContentsMargins(*margins)
    layout.setSpacing(gap)
    return layout


def label(text, size=14, color=INK, bold=False, family="Segoe UI"):
    w = QLabel(text)
    w.setTextFormat(Qt.PlainText)
    w.setStyleSheet(
        f"font-family: '{family}'; font-size: {size}px; color: {color}; "
        f"font-weight: {600 if bold else 400}; background: transparent;"
    )
    return w


def button(text, mark=None, action=None, style="", tip="", size=18, color=INK):
    b = QPushButton(text)
    b.setObjectName(style)
    b.setCursor(Qt.PointingHandCursor)
    b.setFocusPolicy(Qt.TabFocus)
    if mark:
        b.setIcon(icon(mark, color))
        b.setIconSize(QSize(size, size))
    if action:
        b.clicked.connect(action)
    if tip:
        b.setAccessibleName(tip)
        if style not in ("caption", "close"):
            b.setToolTip(tip)
    if style in ("small", "remove"):
        b.setFixedSize(32, 32)
    if style == "primary":
        b.setFixedHeight(39)
    return b


def clear_layout(layout):
    while layout.count():
        entry = layout.takeAt(0)
        if entry.widget():
            entry.widget().hide()
            entry.widget().deleteLater()
        elif entry.layout():
            clear_layout(entry.layout())


def wrapped(text, size=14, color=INK):
    w = label(text, size, color)
    # Set the policy first. Replacing it after setWordWrap loses height-for-width.
    w.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
    w.setWordWrap(True)
    return w


def show_actions(menu, anchor):
    margin = menu.shadow_margin
    pos = anchor.mapToGlobal(
        QPoint(anchor.width() - menu.sizeHint().width() + margin, anchor.height() + 4 - margin)
    )
    action = menu.exec(pos)
    menu.deleteLater()
    return action


class Banner(QWidget):
    def __init__(self):
        super().__init__()
        self.setFixedHeight(195)
        self.art = None
        layout = box(self, margins=(29, 0, 20, 0))
        layout.addStretch()
        self.title = label("Dictate anywhere", 32, "#143b2e", family="Georgia")
        layout.addWidget(self.title)
        layout.addSpacing(10)
        self.help = box(horizontal=True, gap=5)
        layout.addLayout(self.help)
        layout.addSpacing(22)
        actions = box(horizontal=True, gap=7)
        self.start = button("  Start dictation", "mic", style="primary", color="#ffffff")
        self.cancel = button("Cancel", style="")
        actions.addWidget(self.start)
        actions.addWidget(self.cancel)
        actions.addStretch()
        layout.addLayout(actions)
        layout.addStretch()

    def shortcut(self, shortcut, show_bar=True):
        clear_layout(self.help)
        if shortcut:
            self.help.addWidget(label("Hold", 15))
            for i, key in enumerate(shortcut.split(" + ")):
                if i:
                    self.help.addWidget(label("+", 13, MUTED))
                cap = label(key)
                cap.setAlignment(Qt.AlignCenter)
                cap.setStyleSheet(
                    "background: #f8fcf6; border: 1px solid #c5d5c9; "
                    "border-bottom: 2px solid #bdcec1; border-radius: 5px; "
                    "padding: 1px 6px 2px; font-size: 13px; font-weight: 600;"
                )
                cap.setFixedHeight(25)
                self.help.addWidget(cap)
            self.help.addWidget(label("to speak", 15))
        elif show_bar:
            self.help.addWidget(label("Click the floating bar to speak.", 15))
        else:
            self.help.addWidget(label("Set a shortcut in Settings to dictate anywhere.", 14))
        self.help.addStretch()

    def paintEvent(self, event):
        if self.art is None or self.art.size() != self.size() * self.devicePixelRatioF():
            self.art = landscape(self.size(), self.devicePixelRatioF())
        with QPainter(self) as p:
            p.drawPixmap(0, 0, self.art)


def scroll(layout, columns=None):
    s = QScrollArea()
    s.setWidgetResizable(True)
    s.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
    s.setFrameShape(QFrame.NoFrame)
    s.setWidget(QWidget())
    s.setFocusPolicy(Qt.NoFocus)
    layout.addWidget(s, 1)
    body = box(s.widget(), margins=(0, 0, 0, 1))
    scrollbar = s.verticalScrollBar()

    def align_columns(low, high):
        gap = 8 if high > low else 0
        body.setContentsMargins(0, 0, gap, 1)
        if columns:
            gutter = gap + scrollbar.sizeHint().width() if gap else 0
            columns.setContentsMargins(0, 0, gutter, 0)

    scrollbar.rangeChanged.connect(align_columns)
    return body


class TitleBar(QWidget):
    def __init__(self, window):
        super().__init__()
        self.host = window
        self.setFixedHeight(42)
        bar = box(self, True, margins=(0, 6, 7, 0), gap=2)
        bar.addStretch()
        self.maximize = button("", "max", self.toggle, "caption", "Maximize", 16)
        for b in (
            button("", "min", window.showMinimized, "caption", "Minimize", 17),
            self.maximize,
            button("", "close", window.close, "close", "Hide in system tray", 18),
        ):
            b.setFixedSize(39, 30)
            bar.addWidget(b, 0, Qt.AlignTop)

    def toggle(self):
        if self.host.isMaximized():
            self.host.showNormal()
        else:
            self.host.showMaximized()

    def mousePressEvent(self, event):
        if event.button() == Qt.LeftButton:
            self.host.windowHandle().startSystemMove()

    def mouseDoubleClickEvent(self, event):
        if event.button() == Qt.LeftButton:
            self.toggle()


class CloudSettings(QWidget):
    removed = Signal()
    saved = Signal()

    def __init__(self, keys, url, resource=None):
        super().__init__()
        self.keys = keys
        self.resource = resource
        self.available = False
        row = box(self, horizontal=True, margins=(0, 4, 0, 12), gap=22)
        info = box(gap=4)
        info.addStretch()
        title = "Azure resource and API key" if resource is not None else f"{keys.name} API key"
        info.addWidget(label(title, 15, INK, True))
        if resource is not None:
            info.addWidget(wrapped("Use the resource name or paste your Foundry project URL.", 13, MUTED))
        self.status = wrapped("", 13, MUTED)
        info.addWidget(self.status)
        self.error = wrapped("", 13, "#97432f")
        self.error.hide()
        info.addWidget(self.error)
        info.addStretch()
        row.addLayout(info, 1)

        controls = box(gap=5)
        if resource is not None:
            self.endpoint = QLineEdit(resource)
            self.endpoint.setFixedSize(FIELD_WIDTH, 38)
            self.endpoint.setAccessibleName("Azure resource name or project URL")
            self.endpoint.setPlaceholderText("Resource name or project URL")
            controls.addWidget(self.endpoint)
        self.key = QLineEdit()
        self.key.setFixedSize(FIELD_WIDTH, 38)
        self.key.setAccessibleName(f"{keys.name} API key")
        self.key.setEchoMode(QLineEdit.Password)
        self.key.setMaxLength(512)
        controls.addWidget(self.key)
        actions = box(horizontal=True, gap=4)
        actions.addWidget(button("Get API key", action=lambda: QDesktopServices.openUrl(QUrl(url))))
        actions.addStretch()
        local = "GigaAM" if resource is not None else CLEANUP_MODES[DEFAULT_CLEANUP]
        self.remove = button("Remove", action=self.remove_key, style="quiet",
                             tip=f"Remove key and switch to {local}")
        actions.addWidget(self.remove)
        self.save = button("Save key", action=self.save_key, style="primary")
        actions.addWidget(self.save)
        controls.addLayout(actions)
        row.addLayout(controls)
        self.save.setEnabled(False)
        self.key.textChanged.connect(lambda value: self.save.setEnabled(bool(value.strip())))
        self.key.returnPressed.connect(self.save.click)

    def refresh(self):
        self.key.clear()
        self.available = False
        if self.resource is not None:
            self.endpoint.setText(self.resource)
        self.error.hide()
        try:
            saved = bool(self.keys.saved_key())
        except CloudError as exc:
            self.status.setText(str(exc))
            self.remove.hide()
            return
        self.remove.setVisible(saved)
        self.key.setPlaceholderText("Replace saved key" if saved else f"Paste {self.keys.name} API key")
        fallback = "GigaAM" if self.resource is not None else "the original transcript"
        if self.resource == "" and (saved or self.keys.environment_key()):
            self.status.setText("Using GigaAM. Enter the resource and save its Azure key to enable cloud recognition.")
        elif saved:
            self.available = True
            self.status.setText(f"Key saved in Windows Credential Manager. Falls back to {fallback}.")
        elif self.keys.environment_key():
            self.available = True
            self.status.setText(f"Using {self.keys.variable}. Saving a key here overrides it in Diktant.")
        else:
            self.status.setText(f"Using {fallback} until you save a key in Windows Credential Manager.")

    def save_key(self):
        try:
            if self.resource is not None:
                resource = azure_speech.resource_name(self.endpoint.text())
                if not resource:
                    raise CloudError("Enter an Azure resource name or a valid Foundry project URL.")
            self.keys.save_key(self.key.text())
            if self.resource is not None:
                self.resource = resource
        except CloudError as exc:
            self.error.setText(str(exc))
            self.error.show()
            return
        self.refresh()
        self.saved.emit()

    def remove_key(self):
        try:
            self.keys.remove_key()
        except CloudError as exc:
            self.error.setText(str(exc))
            self.error.show()
            return
        self.removed.emit()

    def hideEvent(self, event):
        self.key.clear()
        if self.resource is not None:
            self.endpoint.setText(self.resource)
        super().hideEvent(event)


class Home(QWidget):
    toggle = Signal()
    cancel = Signal()
    changed = Signal()
    quit_app = Signal()

    def __init__(self, options, devices, terms):
        super().__init__(None, Qt.Window | Qt.FramelessWindowHint | Qt.WindowMinMaxButtonsHint)
        self.setWindowTitle("Diktant")
        self.setWindowIcon(logo())
        self.setObjectName("main")
        # Qt's temporary animation windows can clip popups or expose square corners.
        QApplication.setEffectEnabled(Qt.UI_AnimateCombo, False)
        QApplication.setEffectEnabled(Qt.UI_AnimateMenu, False)
        QApplication.setEffectEnabled(Qt.UI_FadeMenu, False)
        self.setMinimumSize(820, 556)
        self.resize(988, 664)
        self.terms = terms
        self.entries = []
        self.ready_text = "Loading speech model…"
        self.feedback = QTimer(self, singleShot=True, interval=2800)
        self.feedback.timeout.connect(lambda: self.status.setText(self.ready_text))
        layout = box(self, True, (1, 1, 1, 1))
        rail = QWidget()
        rail.setObjectName("rail")
        rail.setFixedWidth(193)
        nav = box(rail, margins=(13, 25, 13, 22), gap=5)
        brand = box(horizontal=True, margins=(12, 0, 0, 0), gap=10)
        mark = QLabel()
        mark.setPixmap(logo().pixmap(QSize(33, 33), self.devicePixelRatioF()))
        brand.addWidget(mark)
        brand.addWidget(label("Diktant", 22, INK, True))
        brand.addStretch()
        nav.addLayout(brand)
        nav.addSpacing(28)
        self.nav = []
        for i, (name, glyph) in enumerate([("Home", "home"), ("Dictionary", "book"), ("Settings", "gear")]):
            if i == 2:
                nav.addStretch()
            b = button("  " + name, glyph, lambda _, page=i: self.select(page), "nav", size=19)
            b.setFixedHeight(41)
            b.setCheckable(True)
            nav.addWidget(b)
            self.nav.append(b)
        nav.addSpacing(8)
        nav.addWidget(Divider())
        nav.addSpacing(9)
        private = box(horizontal=True, margins=(14, 0, 0, 0), gap=9)
        self.privacy_icon = QLabel()
        self.privacy_text = label("", 13, MUTED)
        private.addWidget(self.privacy_icon)
        private.addWidget(self.privacy_text)
        private.addStretch()
        nav.addLayout(private)
        layout.addWidget(rail)
        main = box()
        self.chrome = TitleBar(self)
        main.addWidget(self.chrome)
        self.pages = QStackedWidget()
        self.pages.setMaximumWidth(930)
        center = box(horizontal=True)
        center.addStretch(1)
        center.addWidget(self.pages, 100)
        center.addStretch(1)
        main.addLayout(center, 1)
        layout.addLayout(main, 1)

        page = self.page()
        heading = box(horizontal=True)
        self.greeting = label("", 25, INK, True)
        self.greeting.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
        self.greet()
        heading.addWidget(self.greeting, 1)
        heading.addSpacing(10)
        self.status = QLabel()
        self.status.setFixedHeight(28)
        self.status.setTextFormat(Qt.PlainText)
        self.status.setAlignment(Qt.AlignCenter)
        self.status.setAccessibleName("Dictation status")
        heading.addWidget(self.status, 0, Qt.AlignVCenter)
        page.addLayout(heading)
        page.addSpacing(24)
        self.banner = Banner()
        self.banner.start.clicked.connect(self.toggle)
        self.banner.cancel.clicked.connect(self.cancel)
        page.addWidget(self.banner)
        page.addSpacing(27)
        history = box(horizontal=True)
        title = label("Recent dictations", 17, INK, True)
        title.setMinimumHeight(32)
        history.addWidget(title)
        history.addStretch()
        self.clear = button("Clear all", action=self.clear_entries, style="quiet")
        history.addWidget(self.clear)
        page.addLayout(history)
        page.addSpacing(9)
        page.addWidget(Divider())
        self.empty = QWidget()
        empty = box(self.empty)
        empty.addStretch()
        empty.addWidget(EmptyArt(), 0, Qt.AlignHCenter)
        empty.addSpacing(9)
        empty.addWidget(label("No dictations yet", 16, INK, True), 0, Qt.AlignHCenter)
        empty.addSpacing(5)
        empty.addWidget(
            label("Your transcripts stay here until you quit Diktant.", 14, MUTED), 0, Qt.AlignHCenter
        )
        empty.addStretch()
        page.addWidget(self.empty, 1)
        self.list_panel = QWidget()
        page.addWidget(self.list_panel, 1)
        self.listing = scroll(box(self.list_panel))
        self.listing.addStretch()
        self.update_history()
        self.dictionary()
        self.preferences(options, devices)
        self.select(0)
        self.state("loading")
        self.setFocus(Qt.OtherFocusReason)
        if QApplication.platformName() == "windows":
            hwnd = ctypes.c_void_p(int(self.winId()))
            # Windows 11 rounded window frame.
            ctypes.windll.dwmapi.DwmSetWindowAttribute(hwnd, 33, ctypes.byref(ctypes.c_int(2)), 4)

    def greet(self):
        hour = datetime.now().hour
        greeting = "Good morning" if hour < 12 else ("Good afternoon" if hour < 18 else "Good evening")
        name = getpass.getuser().split(".")[0].split(" ")[0]
        self.greeting.setText(
            greeting + (", " + name.capitalize() if name.isalpha() and len(name) < 18 else "")
        )

    def page(self, title=""):
        w = QWidget()
        self.pages.addWidget(w)
        layout = box(w, margins=(40, 12, 40, 24))
        if title:
            layout.addWidget(label(title, 26, INK, True))
            layout.addSpacing(14)
        return layout

    def select(self, index):
        self.pages.setCurrentIndex(index)
        for i, b in enumerate(self.nav):
            b.setChecked(i == index)
        if index == 0:
            self.greet()

    def reveal(self):
        self.select(0)
        if self.isMinimized():
            self.showNormal()
        self.show()
        self.raise_()
        self.activateWindow()

    def closeEvent(self, event):
        event.ignore()
        self.hide()

    def changeEvent(self, event):
        if event.type() == event.Type.WindowStateChange and hasattr(self, "chrome"):
            self.chrome.maximize.setIcon(icon("restore" if self.isMaximized() else "max"))
            self.chrome.maximize.setAccessibleName("Restore" if self.isMaximized() else "Maximize")
        super().changeEvent(event)

    def state(self, name):
        self.feedback.stop()
        text, action = {
            "loading": ("Loading speech model…", "Loading…"),
            "idle": ("Ready", "Start dictation"),
            "failed": ("Speech model unavailable", "Retry"),
            "starting": ("Opening microphone…", "Starting…"),
            "recording": ("Recording", "Stop dictation"),
            "processing": ("Polishing…", "Finishing…"),
        }[name]
        self.ready_text = text
        if name in ("failed", "recording"):
            background, color = "#fbece7", "#963d2a"
        elif name == "idle":
            background, color = "#e3f3e8", GREEN
        else:
            background, color = "#eef2ef", "#536961"
        self.status.setStyleSheet(
            f"background: {background}; color: {color}; border-radius: 14px; "
            "font-size: 13px; font-weight: 600; padding: 0 12px;"
        )
        self.status.setText(text)
        record = name == "recording"
        b = self.banner.start
        b.setObjectName("stop" if record else "primary")
        b.setIcon(icon("stop" if record else "mic", "#ffffff"))
        b.setText("  " + action)
        b.style().unpolish(b)
        b.style().polish(b)
        b.setEnabled(name in ("idle", "recording", "failed"))
        self.banner.cancel.setVisible(name in ("starting", "processing", "recording"))
        self.pages.widget(2).setEnabled(name in ("loading", "idle", "failed"))

    def flash(self, text):
        self.status.setText(text)
        self.feedback.start()

    def add_entry(self, draft):
        entry = (datetime.now(), draft)
        self.entries.insert(0, entry)
        self.listing.insertWidget(0, self.history_row(entry))
        if len(self.entries) > 40:
            self.remove_entry(40, delete_recording=False)
        self.update_history()
        self.list_panel.findChild(QScrollArea).verticalScrollBar().setValue(0)

    def remove_entry(self, index, *, delete_recording=True):
        _, draft = self.entries[index]
        if delete_recording and draft.recording:
            try:
                draft.recording.unlink(missing_ok=True)
            except OSError:
                self.flash("Couldn’t delete recording")
                return
        self.entries.pop(index)
        draft.cancel_review()
        row = self.listing.takeAt(index).widget()
        row.hide()
        row.deleteLater()

    def clear_entries(self):
        menu = ActionMenu(self)
        prompt = "Delete this session’s dictations and recordings" if any(
            draft.recording for _, draft in self.entries
        ) else "Delete all dictations from this session"
        action = menu.addAction(icon("trash", MUTED), prompt)
        if show_actions(menu, self.clear) == action:
            for index in reversed(range(len(self.entries))):
                self.remove_entry(index)
            self.update_history()

    def copy(self, text):
        QApplication.clipboard().setText(text)
        self.flash("Copied")

    def open_recordings(self):
        self.recordings_warning.hide()
        try:
            if QDesktopServices.openUrl(QUrl.fromLocalFile(str(recordings.folder()))):
                return
        except OSError:
            pass
        self.recordings_warning.show()

    def options(self, entry, anchor):
        menu = ActionMenu(self)
        copy = menu.addAction(icon("copy", MUTED), "Copy original")
        path = entry[1].available_recording
        audio = menu.addAction(icon("wave", MUTED), "Open recording") if path else None
        menu.addSeparator()
        prompt = "Delete dictation and recording" if path else "Delete dictation"
        delete = menu.addAction(icon("trash", MUTED), prompt)
        action = show_actions(menu, anchor)
        if action == copy:
            self.copy(entry[1].original)
        if audio and action == audio:
            if not QDesktopServices.openUrl(QUrl.fromLocalFile(str(path))):
                self.flash("Couldn’t open recording")
        if action == delete and entry in self.entries:
            self.remove_entry(self.entries.index(entry))
            self.update_history()

    def update_history(self):
        self.empty.setVisible(not self.entries)
        self.list_panel.setVisible(bool(self.entries))
        self.clear.setVisible(bool(self.entries))

    def history_row(self, entry):
        stamp, draft = entry
        item = QWidget()
        layout = box(item)
        row = box(horizontal=True, margins=(1, 12, 0, 12), gap=6)
        time = label(stamp.strftime("%H:%M"), 13, MUTED)
        time.setFixedSize(54, 32)
        row.addWidget(time, 0, Qt.AlignTop)
        text = box(margins=(0, 6, 0, 5))
        text.addWidget(RowText(draft.text))
        if draft.history_note:
            text.addSpacing(5)
            text.addWidget(wrapped(draft.history_note, 13, MUTED))
        if draft.review:
            text.addSpacing(6)
            text.addWidget(self.review_panel(draft))
        row.addLayout(text, 1)
        copy = button("", "copy", lambda: self.copy(draft.text), "small", "Copy", 17, MUTED)
        row.addWidget(copy, 0, Qt.AlignTop)
        more = button("", "dots", None, "small", "More actions", 18, MUTED)
        more.clicked.connect(lambda: self.options(entry, more))
        row.addWidget(more, 0, Qt.AlignTop)
        layout.addLayout(row)
        layout.addWidget(Divider())
        return item

    def review_panel(self, draft):
        # A row owns its timer. No worker thread touches Qt or the clipboard.
        panel = QWidget()
        layout = box(panel, gap=4)
        header = box(horizontal=True, gap=6)
        status = wrapped("Checking for a Groq suggestion…", 13, MUTED)
        header.addWidget(status, 1)
        layout.addLayout(header)
        timer = QTimer(panel, interval=80)

        def update():
            if not draft.review:
                timer.stop()
                return
            reply = draft.poll_review()
            if reply is None:
                return
            timer.stop()
            suggestion, issue = reply
            if issue:
                status.setText(issue)
                return
            status.setText("Groq suggestion")
            header.addWidget(button("Copy suggestion", "copy", lambda: self.copy(suggestion),
                                    size=15, color=GREEN))
            layout.addWidget(RowText(suggestion, GREEN))

        timer.timeout.connect(update)
        timer.start()
        update()
        return panel

    def dictionary(self):
        page = self.page("Dictionary")
        desc = wrapped("Set how Diktant writes names, terms and phrases after transcription.", 14, MUTED)
        page.addWidget(desc)
        page.addSpacing(24)
        row = box(horizontal=True, gap=12)
        self.heard, self.written = QLineEdit(), QLineEdit()
        for field, title, hint in [
            (self.heard, "What Diktant hears", "git hub"),
            (self.written, "How to write it", "GitHub"),
        ]:
            column = box(gap=8)
            column.addWidget(label(title, 14, INK, True))
            field.setAccessibleName(title)
            field.setPlaceholderText(hint)
            field.setMaxLength(100)
            field.setFixedHeight(39)
            field.textChanged.connect(self.validate_term)
            field.returnPressed.connect(self.save_term)
            column.addWidget(field)
            row.addLayout(column, 1)
            if field is self.heard:
                row.addSpacing(28)
        self.add = button(" Add", "plus", self.save_term, "primary", color="#ffffff")
        self.add.setFixedWidth(108)
        self.add.setEnabled(False)
        row.addWidget(self.add, 0, Qt.AlignBottom)
        page.addLayout(row)
        page.addSpacing(28)
        page.addWidget(Divider())
        self.words = scroll(page, row)
        self.render_words()

    def validate_term(self):
        key = self.heard.text().strip().lower()
        self.add.setEnabled(bool(key and self.written.text().strip()))
        update = key in self.terms
        title = " Update" if update else " Add"
        if self.add.text() != title:
            self.add.setText(title)
            self.add.setIcon(icon("check" if update else "plus", "#ffffff"))

    def save_term(self):
        if not self.add.isEnabled():
            return
        self.terms[self.heard.text().strip().lower()] = self.written.text().strip()
        self.heard.clear()
        self.written.clear()
        self.heard.setFocus()
        self.render_words()
        self.changed.emit()

    def remove_term(self, key):
        self.terms.pop(key, None)
        self.render_words()
        self.validate_term()
        self.changed.emit()

    def render_words(self):
        clear_layout(self.words)
        if not self.terms:
            self.words.addSpacing(66)
            book = QLabel()
            book.setPixmap(icon("book", GREEN).pixmap(QSize(26, 26), self.devicePixelRatioF()))
            book.setAlignment(Qt.AlignCenter)
            book.setFixedSize(54, 54)
            book.setStyleSheet("background: #e6f1e7; border-radius: 17px;")
            self.words.addWidget(book, 0, Qt.AlignHCenter)
            self.words.addSpacing(14)
            self.words.addWidget(label("No custom phrases yet", 16, INK, True), 0, Qt.AlignHCenter)
            self.words.addSpacing(5)
            self.words.addWidget(
                label("Try adding a name you often have to correct.", 14, MUTED), 0, Qt.AlignHCenter
            )
        for key, value in sorted(self.terms.items()):
            row = box(horizontal=True, gap=12, margins=(0, 12, 0, 12))
            row.addWidget(RowText(key, MUTED), 1)
            arrow = QLabel()
            arrow.setFixedWidth(16)
            arrow.setPixmap(icon("arrow", MUTED).pixmap(QSize(16, 16), self.devicePixelRatioF()))
            row.addWidget(arrow)
            row.addWidget(RowText(value), 1)
            remove = button("", "trash", None, "remove", "Remove phrase", 17, MUTED)
            remove.clicked.connect(lambda _, term=key: self.remove_term(term))
            row.addSpacing(self.add.width() - remove.width())
            row.addWidget(remove)
            self.words.addLayout(row)
            self.words.addWidget(Divider())
        self.words.addStretch()

    @property
    def azure_resource(self):
        if self.recognizer.currentData() == "azure" and self.azure_settings.available:
            return self.azure_settings.resource
        return ""

    def privacy(self):
        azure = bool(self.azure_resource)
        groq = self.cleanup.currentData() == "Groq (cloud)"
        self.privacy_icon.setPixmap(icon("cloud" if azure or groq else "shield", GREEN).pixmap(
            QSize(18, 18), self.devicePixelRatioF()))
        if azure:
            self.privacy_text.setText("Azure + Groq" if groq else "Azure · Cloud")
        else:
            self.privacy_text.setText("Groq · Cloud" if groq else "On-device")

    def recognition_changed(self):
        azure = self.recognizer.currentData() == "azure"
        self.recognition_help.setText(
            "Azure supports 65 languages and detects yours automatically. Audio goes to Microsoft after Stop. "
            "API charges may apply." if azure else
            "GigaAM recognizes Russian and English on this PC. Audio stays on your device."
        )
        self.azure_settings.setVisible(azure)
        if azure:
            self.azure_settings.refresh()
        self.privacy()

    def azure_saved(self):
        self.privacy()
        self.changed.emit()

    def azure_removed(self):
        self.azure_settings.resource = ""
        self.recognizer.setCurrentIndex(self.recognizer.findData("gigaam"))
        self.changed.emit()

    def cleanup_changed(self):
        mode = self.cleanup.currentData()
        cloud = mode == "Groq (cloud)"
        self.privacy()
        self.cleanup_help.setText({
            "Polished": "Ollama makes your message more concise with Gemma 4 and uses LFM3 "
                        "for likely Russian self-corrections. This can take a few seconds.",
            "Groq (cloud)": "Groq receives the transcript for editing with Qwen 3.8 27B. "
                            "Diktant aims for one second. "
                            "Review late edits in Recent dictations. API charges may apply.",
        }[mode])
        self.groq_settings.setVisible(cloud)
        if cloud:
            self.groq_settings.refresh()

    def use_local_fallback(self):
        self.cleanup.setCurrentIndex(self.cleanup.findData(DEFAULT_CLEANUP))
        self.changed.emit()

    def preferences(self, options, devices):
        page = self.page("Settings")
        pane = scroll(page)

        def setting(title, description, control):
            row = box(horizontal=True, gap=22, margins=(0, 8, 0, 8))
            info = box(gap=4)
            info.addWidget(label(title, 15, INK, True))
            if description:
                info.addWidget(wrapped(description, 13, MUTED))
            row.addLayout(info, 1)
            row.addWidget(control, 0, Qt.AlignVCenter)
            pane.addLayout(row)
            return info

        self.shortcut = Combo(list(KEYS) + ["Off"], options["key"], "Dictation shortcut")
        shortcut = setting(
            "Keyboard shortcut",
            "Hold to dictate, or tap to start and stop hands-free.",
            self.shortcut,
        )
        self.warning = wrapped("", 13, "#97432f")
        self.warning.hide()
        shortcut.addWidget(self.warning)
        pane.addWidget(Divider())

        self.microphone = Combo(["System default"] + list(devices), options["device"], "Microphone")
        setting("Microphone", "Choose the input for dictation.", self.microphone)
        self.prepare = Switch("Prepare microphone for faster starts", options.get("prepare", True))
        setting(
            "Prepare microphone for faster starts",
            "Keeps the device open. Recording starts only when you dictate.",
            self.prepare,
        )
        pane.addWidget(Divider())

        self.save_recordings = Switch("Save recordings", options.get("saveRecordings", False))
        storage = setting(
            "Save recordings",
            "Keep the last 40 WAV files on this PC after you quit. Turning this off keeps existing files.",
            self.save_recordings,
        )
        open_folder = button("Open recordings folder", "wave", self.open_recordings, color=GREEN)
        storage.addWidget(open_folder, 0, Qt.AlignLeft)
        self.recordings_warning = wrapped("Couldn’t open recordings folder.", 13, "#97432f")
        self.recordings_warning.hide()
        storage.addWidget(self.recordings_warning)
        pane.addWidget(Divider())

        self.cleanup = Combo([], "", "Text cleanup")
        self.recognizer = Combo([], "", "Speech recognition")
        self.recognizer.addItem("Azure MAI 2.5 Clean (cloud)", "azure")
        self.recognizer.addItem("GigaAM v4 (on device)", "gigaam")
        mode = options.get("recognizer", DEFAULT_RECOGNIZER)
        self.recognizer.setCurrentIndex(0 if mode == "azure" else 1)
        self.recognition_help = wrapped("", 13, MUTED)
        setting("Speech recognition", "", self.recognizer).addWidget(self.recognition_help)
        self.azure_settings = CloudSettings(azure_speech.keys, "https://ai.azure.com/",
                                            azure_speech.resource_name(options.get("azureResource") or ""))
        pane.addWidget(self.azure_settings)
        self.azure_settings.saved.connect(self.azure_saved)
        self.azure_settings.removed.connect(self.azure_removed)
        self.recognizer.currentIndexChanged.connect(self.recognition_changed)
        self.recognition_changed()
        pane.addWidget(Divider())

        self.groq_settings = CloudSettings(groq_editor.keys, "https://console.groq.com/keys")
        for mode, title in CLEANUP_MODES.items():
            self.cleanup.addItem(title, mode)
        # Retired modes always return to local editing, never to another provider.
        selected = options["cleanup"] if options["cleanup"] in CLEANUP_MODES else DEFAULT_CLEANUP
        self.cleanup.setCurrentIndex(self.cleanup.findData(selected))
        self.cleanup_help = wrapped("", 13, MUTED)
        setting("Text cleanup", "", self.cleanup).addWidget(self.cleanup_help)
        pane.addWidget(self.groq_settings)
        self.groq_settings.removed.connect(self.use_local_fallback)
        self.cleanup.currentIndexChanged.connect(self.cleanup_changed)
        self.cleanup_changed()
        pane.addWidget(Divider())

        self.bar = Switch("Show floating bar", options["bar"])
        setting("Show floating bar", "Keep it visible between dictations. Drag it to a screen edge to move it.", self.bar)
        pane.addWidget(Divider())

        self.autostart = Switch("Start with Windows", False)
        startup = setting(
            "Start with Windows", "Launch Diktant in the system tray when you sign in.", self.autostart
        )
        self.startup_warning = wrapped("", 13, "#97432f")
        self.startup_warning.hide()
        startup.addWidget(self.startup_warning)
        pane.addWidget(Divider())

        for combo in (self.shortcut, self.microphone, self.recognizer, self.cleanup):
            combo.activated.connect(lambda _: self.changed.emit())
        self.bar.toggled.connect(self.changed)
        self.prepare.toggled.connect(self.changed)
        self.save_recordings.toggled.connect(self.changed)
        actions = box(horizontal=True, margins=(0, 12, 0, 4))
        actions.addWidget(label("Closing the window keeps Diktant in the tray.", 13, MUTED))
        actions.addStretch()
        actions.addWidget(button("Quit Diktant", action=self.quit_app.emit, style="quiet"))
        pane.addLayout(actions)
        pane.addStretch()
