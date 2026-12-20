"""Glue between the desktop controls, field guard and local speech model."""

import json
from time import monotonic

from PySide6.QtCore import QObject, QSettings, QTimer
from PySide6.QtGui import QCursor
from PySide6.QtWidgets import QApplication, QSystemTrayIcon

from . import recordings, startup
from .art import GREEN, MUTED, icon, logo
from .bar import FloatingBar
from .controls import ActionMenu
from .engine import Loader, Microphone, Recorder, Take, devices
from .home import DEFAULT_CLEANUP, DEFAULT_RECOGNIZER, Home
from .windows import (
    CTRL_WIN,
    KEYS,
    ClipboardBusy,
    Destination,
    Hotkeys,
    Paste,
    down,
    focus,
    modifiers_down,
)


class Desktop(QObject):
    def __init__(self, settings=None, microphone=None, *, start_in_tray=False):
        super().__init__()
        self.settings = settings or QSettings("Diktant", "Desktop")
        self.microphone = microphone or Microphone()
        self.devices = devices()
        self.destination = Destination()
        self.stage = "loading"
        self.model = self.worker = self.take = None
        self.initial = self.final = None
        self.draft = None
        self.pressed = None
        self.closing = False
        options = {
            "key": self.settings.value("key", next(iter(KEYS))),
            "device": self.settings.value("device", "System default"),
            "cleanup": self.settings.value("cleanup", DEFAULT_CLEANUP),
            "recognizer": self.settings.value("recognizer", DEFAULT_RECOGNIZER),
            "azureResource": self.settings.value("azureResource", ""),
            "bar": self.settings.value("bar", True, type=bool),
            "prepare": self.settings.value("prepare", True, type=bool),
            "saveRecordings": self.settings.value("saveRecordings", False, type=bool),
        }
        try:
            terms = json.loads(self.settings.value("terms", "{}"))
        except (ValueError, TypeError):
            terms = {}
        self.home = Home(options, self.devices, terms)
        self.refresh_startup()
        self.home.autostart.clicked.connect(self.set_startup)
        self.home.pages.currentChanged.connect(self.refresh_startup)
        edge = self.settings.value("barDock", "Bottom")
        self.bar = FloatingBar(edge)
        if self.bar.edge != edge:
            self.settings.setValue("barDock", self.bar.edge)
        self.bar.clicked.connect(self.toggle)
        self.bar.cancelled.connect(self.cancel)
        self.bar.moved.connect(self.remember_edge)
        self.home.toggle.connect(self.toggle)
        self.home.cancel.connect(self.cancel)
        self.home.changed.connect(self.configure)
        self.home.quit_app.connect(self.quit)
        self.paste = Paste(int(self.home.winId()))
        self.hotkeys = Hotkeys(self.hotkey, self.escape, self.release)
        self.bar.dragging.connect(self.dragging)
        QApplication.instance().installNativeEventFilter(self.hotkeys)
        self.monitor = QTimer(self, interval=20)
        self.monitor.timeout.connect(self.poll)
        self.tray = QSystemTrayIcon(logo(), self)
        self.tray.setToolTip("Diktant")
        self.tray.activated.connect(self.tray_activated)
        self.menu = ActionMenu()
        self.menu.addAction(icon("mic", GREEN), "Open Diktant", self.home.reveal)
        self.menu.addAction(icon("gear", MUTED), "Settings", self.show_settings)
        self.visibility = self.menu.addAction("Show floating bar")
        self.visibility.setCheckable(True)
        self.visibility.toggled.connect(self.home.bar.setChecked)
        self.menu.addSeparator()
        self.menu.addAction(icon("power", MUTED), "Quit Diktant", self.quit)
        self.tray.setContextMenu(self.menu)
        self.bar.menu.connect(self.show_menu)
        self.tray.show()
        self.configure()
        if not start_in_tray:
            self.home.reveal()
        self.load()

    def refresh_startup(self):
        switch = self.home.autostart
        warning = self.home.startup_warning
        try:
            switch.setChecked(startup.enabled())
            switch.setEnabled(True)
            warning.hide()
        except OSError:
            switch.setEnabled(False)
            warning.setText("Check the Diktant shortcut in your Windows Startup folder.")
            warning.show()

    def set_startup(self, start):
        try:
            startup.set_enabled(start)
            self.home.startup_warning.hide()
        except OSError:
            self.home.autostart.setChecked(not start)
            self.home.startup_warning.setText("Windows couldn’t update the startup shortcut. Try again.")
            self.home.startup_warning.show()

    def load(self):
        self.set_stage("loading")
        self.loader = Loader()
        self.loader.loaded.connect(self.loaded)
        self.loader.start()

    def loaded(self, model):
        self.model = model
        if self.closing:
            return
        self.set_stage(self.ready_stage())
        if self.stage == "failed":
            self.notice("Configure Azure in Settings or run diktant.cmd --setup")

    def ready_stage(self):
        return "idle" if self.model is not None or self.home.azure_resource else "failed"

    def configure(self):
        label = self.home.shortcut.currentText()
        if label == "Off":
            self.hotkeys.choose(None)
            ok = True
        else:
            ok = self.hotkeys.choose(label)
        self.home.warning.setVisible(not ok)
        if not ok:
            self.home.warning.setText(f"{label} is in use. Choose another shortcut.")
            self.home.shortcut.setCurrentText(self.hotkeys.key or "Off")
            if self.stage == "loading":
                self.tray.showMessage("Diktant", "Shortcut in use. Pick another in Settings.")
        self.bar.show_idle = self.home.bar.isChecked()
        self.home.banner.shortcut(self.hotkeys.key, self.bar.show_idle)
        self.visibility.setChecked(self.bar.show_idle)
        if self.stage in ("idle", "loading", "failed"):
            self.bar.set_stage(self.stage if self.stage != "failed" else "idle")
        if ok:
            self.settings.setValue("key", self.home.shortcut.currentText())
        self.settings.setValue("device", self.home.microphone.currentText())
        prepare = self.home.prepare.isChecked()
        self.settings.setValue("prepare", prepare)
        self.settings.setValue("saveRecordings", self.home.save_recordings.isChecked())
        if self.stage in ("loading", "idle", "failed"):
            self.microphone.prepare(self.devices.get(self.home.microphone.currentText()), prepare)
        self.settings.setValue("cleanup", self.home.cleanup.currentData())
        self.settings.setValue("recognizer", self.home.recognizer.currentData())
        self.settings.setValue("azureResource", self.home.azure_settings.resource)
        if self.stage in ("idle", "failed") and self.stage != self.ready_stage():
            self.set_stage(self.ready_stage())
        self.settings.setValue("terms", json.dumps(self.home.terms, ensure_ascii=False))
        self.settings.setValue("bar", self.bar.show_idle)

    def remember_edge(self, edge):
        self.settings.setValue("barDock", edge)

    def dragging(self, active):
        self.hotkeys.cancel_key(active or self.stage in ("starting", "recording", "processing"))

    def escape(self):
        if self.bar.preview:
            self.bar.cancel_drag()
        else:
            self.cancel()

    def tray_activated(self, reason):
        if reason == QSystemTrayIcon.Trigger:
            self.home.reveal()

    def show_menu(self):
        if self.stage in ("idle", "failed"):
            self.menu.popup(QCursor.pos())

    def show_settings(self):
        self.home.reveal()
        self.home.select(2)

    def notice(self, text):
        self.home.flash(text)
        self.bar.set_stage("notice", text)

    def set_stage(self, stage):
        self.stage = stage
        self.home.state(stage)
        self.bar.set_stage("idle" if stage == "failed" else stage)
        self.hotkeys.cancel_key(stage in ("starting", "recording", "processing"))

    def hotkey(self):
        if not self.hotkeys.key:
            return False
        starting = self.stage == "idle"
        if starting and self.hotkeys.key != CTRL_WIN:
            self.pressed = (monotonic(), KEYS[self.hotkeys.key][1])
        self.toggle()
        return starting

    def release(self):
        if self.stage in ("starting", "recording"):
            self.toggle()

    def toggle(self):
        if self.closing:
            return
        if self.stage == "failed":
            self.load()
        elif self.stage == "idle":
            self.original_focus = focus()
            self.initial = self.destination.inspect(self.original_focus)
            self.changed_field = False
            self.final = self.draft = None
            self.take = Take(
                self.devices.get(self.home.microphone.currentText()),
                self.home.cleanup.currentData(),
                self.home.terms.copy(),
                audio=bytearray() if self.home.save_recordings.isChecked() else None,
                azure_resource=self.home.azure_resource,
            )
            self.worker = Recorder(self.model, self.take, self.microphone)
            self.worker.opened.connect(self.opened)
            self.worker.progress.connect(self.progress)
            self.worker.finishing.connect(self.finishing)
            self.worker.result.connect(self.finished)
            # Start audio before restyling the dashboard or moving the overlay.
            self.worker.start()
            self.set_stage("starting")
            self.monitor.start()
        elif self.stage in ("starting", "recording"):
            self.take.request_stop()
            self.finishing()

    def opened(self):
        if self.stage == "starting" and not self.take.stop.is_set():
            self.set_stage("recording")

    def progress(self, seconds, level):
        if self.stage == "recording":
            self.bar.progress(seconds, level)
            elapsed = int(seconds)
            self.home.status.setText(f"Recording   {elapsed // 60}:{elapsed % 60:02}")

    def finishing(self):
        if self.stage in ("recording", "starting"):
            self.pressed = None
            self.set_stage("processing")

    def cancel(self):
        if self.take:
            self.take.discard.set()
            self.take.stop.set()
            self.finishing()
            if self.draft:
                self.done("Cancelled")

    def finished(self, draft, error):
        # The result signal is the final action of Recorder.run().
        self.worker.wait()
        if self.closing:
            return
        if self.take.discard.is_set():
            return self.done("Cancelled")
        if draft is None:
            return self.done(error)
        self.draft = draft
        self.deadline = monotonic() + 1.3
        self.clipboard_deadline = None
        self.poll()

    def poll(self):
        if self.pressed:
            start, key = self.pressed
            if not down(key):
                self.pressed = None
                if monotonic() - start >= 0.36:
                    self.toggle()
        if self.original_focus and self.original_focus != focus():
            self.changed_field = True
        if not self.draft:
            return
        if self.draft.lost:
            return self.done("Audio skipped. Check Home")
        if not self.original_focus:
            return self.undelivered("No focused editor at start")
        if self.changed_field:
            return self.undelivered("Focus or cursor moved")
        if self.clipboard_deadline is not None and monotonic() >= self.clipboard_deadline:
            return self.undelivered("Clipboard busy")
        if modifiers_down():
            self.final = None
            if monotonic() < self.deadline:
                return
            return self.undelivered("Shortcut keys still held")

        # Recheck the field after key release and before each clipboard retry.
        if not self.final:
            self.final = self.destination.inspect(self.original_focus)
        if not self.initial.done() or not self.final.done():
            if monotonic() < self.deadline:
                return
            return self.undelivered("Editor check timed out")
        target = self.initial.result()
        if not target:
            return self.undelivered("Could not verify the input at recording start")
        if not self.final.result():
            return self.undelivered("Could not verify the input before paste")
        if target != self.final.result():
            return self.undelivered("Editor changed")
        try:
            if not self.paste.insert(target, self.draft.text):
                return self.undelivered("Could not prepare or send paste")
        except ClipboardBusy:
            if self.clipboard_deadline is None:
                self.clipboard_deadline = min(monotonic() + 0.2, self.deadline)
            self.final = None
            return
        self.done("Draft inserted · Check Home" if self.draft.review else
                  self.draft.recognition_issue or self.draft.fallback_note)

    def undelivered(self, reason):
        self.draft.delivery_issue = f"Not inserted · {reason}"
        self.done("Not inserted · Copy from Home")

    def done(self, message):
        self.monitor.stop()
        self.pressed = None
        # Wait until even a cancellation during the field check can no longer
        # discard this take. The recorder retains its Take until the next start.
        audio, self.take.audio = self.take.audio, None
        if not self.take.discard.is_set():
            if audio:
                try:
                    path = recordings.save(audio)
                    if self.draft:
                        self.draft.recording = path
                except OSError:
                    issue = "Couldn’t save recording"
                    if self.draft:
                        self.draft.recording_issue = issue
                    message = " · ".join(filter(None, (message, issue)))
            if self.draft:
                self.home.add_entry(self.draft)
        self.initial = self.final = self.draft = self.take = None
        self.set_stage(self.ready_stage())
        if message and message != "Cancelled":
            self.notice(message)

    def quit(self):
        self.close()
        QApplication.instance().quit()

    def close(self):
        if self.closing:
            return
        self.closing = True
        self.monitor.stop()
        self.bar.cancel_drag()
        self.hotkeys.close()
        QApplication.instance().removeNativeEventFilter(self.hotkeys)
        self.paste.restore()
        self.tray.hide()
        self.bar.hide()
        self.home.hide()
        for _, draft in self.home.entries:
            draft.cancel_review()
        if self.take:
            self.take.discard.set()
            self.take.stop.set()
        if self.worker:
            self.worker.wait()
        self.microphone.close()
        self.loader.wait()
        self.destination.close()
        self.settings.sync()
