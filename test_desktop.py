"""Desktop regression checks using mocks and offscreen Qt widgets."""

import importlib.util
import json
import os
import sys
import unittest
from unittest.mock import ANY, patch

enabled = sys.platform == "win32" and importlib.util.find_spec("PySide6") is not None


@unittest.skipUnless(enabled, "Requires requirements-windows.txt")
class DesktopWidgetTests(unittest.TestCase):
    def test_history_socket_reads_only_current_entries(self):
        import subprocess
        from time import monotonic, sleep
        from types import SimpleNamespace
        from uuid import uuid4

        from PySide6.QtNetwork import QLocalServer

        from desktop.engine import Draft
        from desktop.history import serve

        home = self.home()
        home.add_entry(Draft("Расписание готово.", "Расписание готово.", 1))
        home.add_entry(Draft("Bring two chairs.", "Bring three, sorry, two chairs.", 2,
                             delivery_issue="Editor changed"))
        server = QLocalServer()
        server.setSocketOptions(QLocalServer.UserAccessOption)
        name = "Diktant-test-" + uuid4().hex
        self.assertTrue(server.listen(name))
        self.addCleanup(server.close)
        desktop = SimpleNamespace(home=home, stage="idle", paste=SimpleNamespace(pending=None))
        server.newConnection.connect(lambda: serve(server.nextPendingConnection(), desktop))

        def fetch(limit=None):
            query = f"read_history({limit}, {name!r})" if limit else f"read_status({name!r})"
            script = f"from desktop.history import read_history, read_status; import json; print(json.dumps({query}))"
            with subprocess.Popen([sys.executable, "-c", script], stdout=subprocess.PIPE) as reply:
                deadline = monotonic() + 5
                while reply.poll() is None and monotonic() < deadline:
                    self.app.processEvents()
                    sleep(0.005)
                data, _ = reply.communicate(timeout=1)
                self.assertEqual(reply.returncode, 0)
                return json.loads(data)

        self.assertEqual(fetch(), {"ready": True, "save_recordings": False, "recognition": "GigaAM"})
        home.save_recordings.click()
        desktop.paste.pending = (1, [])
        self.assertEqual(fetch(), {"ready": False, "save_recordings": True, "recognition": "GigaAM"})
        desktop.paste.pending = None
        desktop.stage = "recording"
        self.assertFalse(fetch()["ready"])
        latest, = fetch(1)
        self.assertEqual(latest["original"], "Bring three, sorry, two chairs.")
        self.assertEqual(latest["text"], "Bring two chairs.")
        self.assertFalse(latest["paste_sent"])
        self.assertEqual(latest["issue"], "Editor changed")
        self.assertIsNone(latest["recording"])
        home.remove_entry(0)
        remaining, = fetch(40)
        self.assertEqual(remaining["original"], "Расписание готово.")
        home.remove_entry(0)
        self.assertEqual(fetch(40), [])

    @classmethod
    def setUpClass(cls):
        from PySide6.QtWidgets import QApplication

        from desktop.home import apply_style

        with patch.dict(os.environ, QT_QPA_FONTDIR=os.path.join(os.environ["WINDIR"], "Fonts")):
            cls.app = QApplication.instance() or QApplication(["test", "-platform", "offscreen"])
        apply_style(cls.app)

    def show(self, widget):
        widget.show()
        self.addCleanup(widget.deleteLater)
        self.addCleanup(widget.hide)
        self.app.processEvents()
        return widget

    def home(self, cleanup="Polished"):
        from desktop.home import Home

        options = {
            "key": "Ctrl + Win",
            "device": "System default",
            "cleanup": cleanup,
            "bar": True,
        }
        return self.show(Home(options, [], {}))

    def test_drag_preview_drop_and_cancel_do_not_dictate(self):
        from PySide6.QtCore import QPoint, Qt
        from PySide6.QtTest import QTest

        from desktop.bar import FloatingBar

        bar = FloatingBar("Top")
        bar.set_stage("idle")
        self.show(bar)
        self.assertEqual(bar.edge, "Bottom")
        events = []
        bar.clicked.connect(lambda: events.append("click"))
        bar.moved.connect(events.append)
        work = bar.screen().availableGeometry()
        for cancel in (True, False):
            left = bar.mapFromGlobal(QPoint(work.left() + 10, work.center().y()))
            QTest.mousePress(bar, Qt.LeftButton)
            QTest.mouseMove(bar, left)
            self.assertEqual(bar.preview.selected, "Left")
            self.assertTrue(bar.preview.rect().contains(bar.preview.badge))
            preview = bar.grab().toImage()
            self.assertEqual(preview.pixelColor(preview.rect().center()).alpha(), 0)
            if cancel:
                bar.cancel_drag()
            QTest.mouseRelease(bar, Qt.LeftButton, pos=left)
            self.assertIsNone(bar.preview)
            self.assertEqual(bar.edge, "Bottom" if cancel else "Left")
        self.assertEqual(events, ["Left"])
        QTest.mouseClick(bar, Qt.LeftButton)
        self.assertEqual(events, ["Left", "click"])

    def test_hover_reveals_mic_without_moving_hit_area(self):
        from PySide6.QtCore import QEvent
        from PySide6.QtGui import QEnterEvent
        from PySide6.QtTest import QTest

        from desktop.bar import EDGES, FloatingBar

        bar = FloatingBar()
        bar.set_stage("idle")
        self.show(bar)
        for edge in EDGES:
            bar.dock(edge)
            bounds = bar.geometry()
            point = bar.rect().center()
            self.app.sendEvent(bar, QEnterEvent(point, point, bar.mapToGlobal(point)))
            QTest.qWait(bar.expand.duration() + 60)
            self.assertEqual(bar.expand.currentValue(), 1)
            hovered = bar.grab().toImage()
            self.assertEqual(bar.geometry(), bounds)
            self.app.sendEvent(bar, QEvent(QEvent.Leave))
            QTest.qWait(bar.expand.duration() + 60)
            self.assertEqual(bar.expand.currentValue(), 0)
            idle = bar.grab().toImage()
            self.assertNotEqual(hovered, idle)
            center = idle.rect().center()
            self.assertEqual(hovered.pixelColor(center).alpha(), 255)
            graphite = idle.pixelColor(center)
            self.assertEqual(graphite.alpha(), 145)
            # Premultiplied alpha can round a channel by one level.
            for value, expected in zip(graphite.getRgb()[:3], (80, 87, 91)):
                self.assertAlmostEqual(value, expected, delta=1)
            self.assertEqual(bar.geometry(), bounds)

    def test_idle_rim_sits_outside_the_full_fill(self):
        from PySide6.QtGui import QImage

        from desktop.bar import FloatingBar

        bar = FloatingBar()
        self.addCleanup(bar.deleteLater)
        bar.show_idle = False  # Keep the pointer from triggering the hover animation.
        bar.set_stage("idle")
        # Render at 1x regardless of the desktop scale.
        image = QImage(bar.size(), QImage.Format_ARGB32_Premultiplied)
        image.fill(0)
        bar.render(image)
        x, y = image.width() // 2, image.height() // 2
        fill = image.pixelColor(x, y).getRgb()
        rim = (255, 255, 255, 85)
        # Antialiasing mixes the rim and fill at the rounded ends.
        threshold = (fill[3] + rim[3]) / 2
        self.assertEqual(sum(image.pixelColor(i, y).alpha() > threshold for i in range(image.width())), 38)
        column = [image.pixelColor(x, j).getRgb() for j in range(y - 3, y + 4)]
        self.assertEqual(column, [rim] + [fill] * 5 + [rim])

    @patch("desktop.azure_speech.keys")
    @patch("groq_editor.keys.saved_key", return_value="mocked")
    def test_azure_default_key_and_independent_local_fallback(self, groq_key, keys):
        from PySide6.QtWidgets import QLineEdit

        keys.saved_key.return_value = keys.environment_key.return_value = ""
        h = self.home("Groq (cloud)")
        h.select(2)
        panel = h.azure_settings
        self.assertEqual(h.recognizer.currentData(), "azure")
        self.assertEqual(h.privacy_text.text(), "Groq · Cloud")
        self.assertFalse(h.azure_resource)
        self.assertEqual(panel.key.echoMode(), QLineEdit.Password)
        panel.endpoint.setText("https://example.com/api/projects/test")
        panel.key.setText("test-key")
        panel.save.click()
        keys.save_key.assert_not_called()
        panel.endpoint.setText("https://test-resource.services.ai.azure.com/api/projects/test")
        keys.saved_key.return_value = "test-key"
        panel.save.click()
        keys.save_key.assert_called_once_with("test-key")
        self.assertEqual(h.azure_resource, "test-resource")
        self.assertEqual(panel.key.text(), "")
        self.assertEqual(h.privacy_text.text(), "Azure + Groq")
        h.recognizer.setCurrentIndex(1)
        self.assertFalse(h.azure_resource)
        self.assertEqual(h.privacy_text.text(), "Groq · Cloud")
        h.recognizer.setCurrentIndex(0)
        self.assertEqual(h.azure_resource, "test-resource")
        panel.remove.click()
        keys.remove_key.assert_called_once()
        self.assertEqual(h.recognizer.currentData(), "gigaam")
        self.assertFalse(h.azure_resource)
        self.assertEqual(h.cleanup.currentData(), "Groq (cloud)")

    @patch("groq_editor.keys.saved_key", return_value="mocked")
    def test_cleanup_keyboard_dropdown_and_microphone_switch(self, saved):
        from PySide6.QtCore import Qt
        from PySide6.QtTest import QTest
        from PySide6.QtWidgets import QPushButton

        h = self.home()
        self.assertTrue(
            all(b.accessibleName() and not b.toolTip() for b in h.chrome.findChildren(QPushButton))
        )
        h.select(2)
        self.app.processEvents()
        self.assertFalse(any(b.objectName() == "position" for b in h.findChildren(QPushButton)))
        self.assertTrue(h.prepare.isVisible())
        self.assertTrue(h.prepare.isChecked())
        self.assertEqual(h.cleanup.currentText(), "On-device AI")
        for name in ("Ollama", "Gemma 4", "LFM3"):
            self.assertIn(name, h.cleanup_help.text())
        self.assertEqual(h.cleanup.currentData(), "Polished")
        self.assertEqual(h.privacy_text.text(), "On-device")
        h.state("processing")
        self.assertEqual(h.status.text(), "Polishing…")
        h.state("idle")
        for key, value in ((Qt.Key_Escape, "Polished"), (Qt.Key_Return, "Groq (cloud)")):
            combo = h.cleanup
            QTest.mouseClick(combo, Qt.LeftButton)
            self.assertTrue(combo.view().isVisible())
            QTest.keyClick(combo.view(), Qt.Key_Home)
            for _ in range(combo.findData("Groq (cloud)")):
                QTest.keyClick(combo.view(), Qt.Key_Down)
            QTest.keyClick(combo.view(), key)
            self.assertEqual(combo.currentData(), value)
            self.assertFalse(combo.view().isVisible())
        self.assertEqual(h.privacy_text.text(), "Groq · Cloud")
        saved.assert_called()

    @patch("groq_editor.keys.saved_key", return_value="mocked")
    @patch("gemini.keys.saved_key", return_value="mocked")
    def test_only_whole_message_editors_are_offered(self, gemini_key, groq_key):
        labels = {
            "Polished": "On-device AI",
            "Groq (cloud)": "Groq (cloud)",
        }
        for mode, title in labels.items():
            with self.subTest(mode=mode):
                h = self.home(mode)
                self.assertEqual(h.cleanup.currentData(), mode)
                self.assertEqual(h.cleanup.currentText(), title)
                self.assertEqual(h.cleanup.count(), len(labels))
                self.assertEqual(h.privacy_text.text(), "On-device" if mode == "Polished" else "Groq · Cloud")
                h.state("processing")
                self.assertEqual(h.status.text(), "Polishing…")
        groq_key.assert_called_once()
        gemini_key.assert_not_called()

    @patch("groq_editor.keys.saved_key")
    @patch("gemini.keys.saved_key")
    def test_retired_modes_use_local_polishing_without_accessing_cloud_keys(self, gemini_key, groq_key):
        for mode in ("Instant", "Smart", "Gemini (cloud)", "unknown"):
            with self.subTest(mode=mode):
                h = self.home(mode)
                self.assertEqual(h.cleanup.currentData(), "Polished")
                self.assertEqual(h.cleanup.currentText(), "On-device AI")
                self.assertEqual(h.privacy_text.text(), "On-device")
        groq_key.assert_not_called()
        gemini_key.assert_not_called()

    def test_gemini_preference_migrates_on_startup_without_touching_keys(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory
        from unittest.mock import Mock

        from PySide6.QtCore import QSettings
        from PySide6.QtWidgets import QLineEdit

        from desktop.app import Desktop

        with (
            TemporaryDirectory() as folder,
            patch("desktop.app.startup.enabled", return_value=False),
            patch("desktop.app.QSystemTrayIcon"),
            patch("desktop.app.Loader"),
            patch("desktop.app.Destination"),
            patch("desktop.app.Paste"),
            patch("desktop.app.devices", return_value={}),
            patch("gemini.keys") as gemini,
            patch("groq_editor.keys") as groq,
        ):
            settings = QSettings(str(Path(folder) / "test.ini"), QSettings.IniFormat)
            settings.setValue("key", "Off")
            settings.setValue("cleanup", "Gemini (cloud)")
            settings.setValue("recognizer", "retired")
            desktop = Desktop(settings, Mock(), start_in_tray=True)
            try:
                desktop.show_settings()
                self.assertEqual(settings.value("cleanup"), "Polished")
                self.assertEqual(settings.value("recognizer"), "gigaam")
                self.assertEqual(desktop.home.privacy_text.text(), "On-device")
                self.assertFalse(desktop.home.groq_settings.isVisible())
                fields = desktop.home.pages.widget(2).findChildren(QLineEdit)
                azure = desktop.home.azure_settings
                self.assertCountEqual(fields, [azure.endpoint, azure.key, desktop.home.groq_settings.key])
            finally:
                desktop.close()
            self.assertFalse(gemini.method_calls)
            self.assertFalse(groq.method_calls)

    @patch("gemini.keys.saved_key")
    @patch("groq_editor.keys.environment_key", return_value="")
    @patch("groq_editor.keys.saved_key", return_value="")
    @patch("groq_editor.keys.save_key")
    @patch("groq_editor.keys.remove_key")
    def test_groq_key_is_separate_and_remove_restores_local_editor(self, remove, save, saved, env, gemini_key):
        from PySide6.QtWidgets import QLineEdit

        h = self.home()
        h.select(2)
        h.state("idle")
        saved.assert_not_called()
        env.assert_not_called()
        h.cleanup.setCurrentText("Groq (cloud)")
        panel = h.groq_settings
        self.assertTrue(panel.isVisible())
        self.assertEqual(h.privacy_text.text(), "Groq · Cloud")
        self.assertEqual(panel.key.echoMode(), QLineEdit.Password)
        self.assertFalse(panel.save.isEnabled())
        self.assertIn("original transcript", panel.status.text())
        panel.key.setText("test-groq-key")
        saved.return_value = "test-groq-key"
        panel.save.click()
        save.assert_called_once_with("test-groq-key")
        self.assertFalse(panel.key.text())
        self.assertNotIn("test-groq-key", panel.status.text())
        self.assertTrue(panel.remove.isVisible())
        panel.key.setText("unsaved")
        h.select(0)
        self.assertFalse(panel.key.text())
        h.select(2)
        panel.remove.click()
        remove.assert_called_once()
        self.assertFalse(panel.isVisible())
        self.assertEqual(h.cleanup.currentText(), "On-device AI")
        self.assertEqual(h.cleanup.currentData(), "Polished")
        self.assertEqual(h.privacy_text.text(), "On-device")
        gemini_key.assert_not_called()

    def test_microphone_list_scrolls_to_saved_device(self):
        h = self.home()
        h.select(2)
        mic = h.microphone
        mic.addItems([f"Audio input {n}  ·  WASAPI" for n in range(16)])
        mic.setCurrentIndex(15)
        self.app.processEvents()
        mic.showPopup()
        self.addCleanup(mic.hidePopup)
        self.app.processEvents()
        view = mic.view()
        self.assertGreater(view.verticalScrollBar().maximum(), 0)
        self.assertTrue(view.viewport().rect().intersects(view.visualRect(view.currentIndex())))

    def test_dropdowns_fit_the_field_and_show_complete_rows(self):
        from PySide6.QtCore import QPoint, Qt
        from PySide6.QtWidgets import QApplication

        h = self.home()
        h.select(2)
        mic = h.microphone
        devices = [
            "Primary Sound Capture Driver  ·  DirectSound",
            "Microphone Array (Intel® Smart Sound Technology for Digital Microphones)  ·  WASAPI",
        ]
        mic.addItems(devices)
        mic.setCurrentText(devices[-1])
        self.app.processEvents()
        for combo in (mic, h.shortcut, h.cleanup):
            # At 200% the offscreen display is only 400 logical pixels tall.
            # Put the field in view with enough room below for every option.
            h.move(QPoint(10, 10) - combo.mapTo(h, QPoint()))
            combo.showPopup()
            self.app.processEvents()
            view = combo.view()
            self.assertTrue(view.window().windowFlags() & Qt.NoDropShadowWindowHint)
            self.assertEqual(view.window().width(), combo.width())
            self.assertEqual(view.window().x(), combo.mapToGlobal(QPoint()).x())
            self.assertFalse(QApplication.isEffectEnabled(Qt.UI_AnimateCombo))
            self.assertEqual(view.verticalScrollBar().maximum(), 0)
            for i in range(combo.count()):
                self.assertTrue(view.viewport().rect().contains(view.visualRect(combo.model().index(i, 0))))
            combo.hidePopup()
        self.assertEqual(mic.currentText(), devices[-1])

    def test_dictionary_update_keeps_columns_aligned(self):
        from PySide6.QtCore import QPoint

        from desktop.controls import RowText

        h = self.home()
        h.select(1)
        self.app.processEvents()
        column = h.written.mapTo(h, QPoint()).x()
        h.heard.setText("git hub")
        h.written.setText("GitHub")
        h.save_term()
        h.heard.setText("git hub")
        self.app.processEvents()
        self.assertEqual(h.add.text().strip(), "Update")
        self.assertEqual(h.written.mapTo(h, QPoint()).x(), column)
        cells = h.words.parentWidget().findChildren(RowText)
        written = next(cell for cell in cells if cell.toPlainText() == "GitHub")
        self.assertEqual(written.mapTo(h, QPoint()).x(), column)

    def test_standard_text_menus_have_an_opaque_background_and_visible_selection(self):
        from PySide6.QtGui import QColor

        from desktop.controls import RowText

        h = self.home()
        for field in (h.groq_settings.key, h.heard, RowText("Recent dictation")):
            with self.subTest(field=field.accessibleName()):
                menu = field.createStandardContextMenu()
                menu.ensurePolished()
                menu.resize(menu.sizeHint())
                action = next(a for a in menu.actions() if not a.isSeparator())
                # Exercise a highlighted row without depending on clipboard contents.
                action.setEnabled(True)
                menu.setActiveAction(action)
                row = menu.actionGeometry(action)
                image = menu.grab().toImage()
                scale = image.devicePixelRatio()
                y = round(row.center().y() * scale)
                self.assertEqual(image.pixelColor(round(3 * scale), y), QColor("white"))
                self.assertEqual(image.pixelColor(round((row.right() - 3) * scale), y), QColor("#e2efe7"))
                menu.deleteLater()

    def test_action_menu_clips_all_four_native_corners(self):
        from PySide6.QtCore import Qt

        from desktop.controls import ActionMenu

        menu = ActionMenu()
        menu.addAction("Open Diktant")
        menu.addAction("Settings")
        self.show(menu)
        self.assertTrue(menu.windowFlags() & Qt.NoDropShadowWindowHint)
        for width in (160, 240):
            menu.resize(width, menu.height())
            bounds = menu.rect()
            mask = menu.mask()
            self.assertTrue(mask.contains(bounds.center()))
            self.assertEqual(mask.boundingRect(), bounds)
            for corner in (bounds.topLeft(), bounds.topRight(), bounds.bottomLeft(), bounds.bottomRight()):
                self.assertFalse(mask.contains(corner))

    def test_action_menu_soft_shadow_and_checkmark_click(self):
        from PySide6.QtCore import QPoint, Qt
        from PySide6.QtTest import QTest

        from desktop.art import icon
        from desktop.controls import ActionMenu

        menu = ActionMenu()
        menu.addAction(icon("mic"), "Open Diktant")
        toggle = menu.addAction("Show floating bar")
        toggle.setCheckable(True)
        toggle.setChecked(True)
        self.show(menu)
        image = menu.grab().toImage()
        inset = round(menu.shadow_margin * image.devicePixelRatio())
        y = image.height() // 2
        self.assertEqual(image.pixelColor(0, y).alpha(), 0)
        self.assertTrue(0 < image.pixelColor(inset - 2, y).alpha() < 60)
        self.assertEqual(image.pixelColor(inset + 2, y).alpha(), 255)
        row = menu.actionGeometry(toggle)
        QTest.mouseClick(menu, Qt.LeftButton, pos=QPoint(row.left() + 17, row.center().y()))
        self.assertFalse(toggle.isChecked())

    def test_tray_launch_and_startup_switch(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory
        from unittest.mock import Mock

        from PySide6.QtCore import QSettings

        from desktop import startup
        from desktop.app import Desktop

        with (
            TemporaryDirectory() as folder,
            patch.object(startup, "shortcut_path", return_value=Path(folder) / "Diktant.lnk"),
            patch("desktop.app.QSystemTrayIcon"),
            patch("desktop.app.Loader"),
            patch("desktop.app.Destination"),
            patch("desktop.app.Paste"),
            patch("desktop.app.devices", return_value={}),
        ):
            settings = QSettings(str(Path(folder) / "test.ini"), QSettings.IniFormat)
            settings.setValue("key", "Off")
            settings.setValue("barDock", "Left")
            desktop = Desktop(settings, Mock(), start_in_tray=True)
            try:
                self.assertEqual(desktop.home.cleanup.currentText(), "On-device AI")
                self.assertEqual(settings.value("cleanup"), "Polished")
                self.assertEqual(desktop.bar.edge, "Left")
                desktop.bar.dock("Right")
                desktop.bar.moved.emit("Right")
                self.assertEqual(settings.value("barDock"), "Right")
                self.assertFalse(desktop.home.isVisible())
                desktop.tray.show.assert_called_once()
                self.assertFalse(desktop.menu.actions()[0].icon().isNull())
                desktop.visibility.trigger()
                self.assertFalse(desktop.home.bar.isChecked())
                desktop.visibility.trigger()
                self.assertTrue(desktop.home.bar.isChecked())
                desktop.show_settings()
                self.assertFalse(desktop.home.save_recordings.isChecked())
                desktop.home.save_recordings.click()
                self.assertTrue(settings.value("saveRecordings", type=bool))
                switch = desktop.home.autostart
                self.assertFalse(switch.isChecked())
                switch.click()
                self.assertTrue(startup.enabled())
                with patch.object(startup, "set_enabled", side_effect=PermissionError):
                    switch.click()
                    self.assertTrue(switch.isChecked())
                    self.assertTrue(desktop.home.startup_warning.isVisible())
                switch.click()
                self.assertFalse(startup.enabled())
                self.assertFalse(desktop.home.startup_warning.isVisible())
            finally:
                desktop.close()

    def test_saved_audio_history_open_delete_and_clear(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory

        from desktop import recordings
        from desktop.engine import Draft
        from desktop.history import snapshot

        home = self.home()
        with TemporaryDirectory() as root, patch.dict(os.environ, LOCALAPPDATA=root):
            earlier = recordings.save(bytes(640))
            draft = Draft("Tea.", "Tea.", 0.02, recording=recordings.save(bytes(640)))
            home.add_entry(draft)
            self.assertEqual(snapshot(home.entries, 1)[0]["recording"], str(draft.recording))
            with (
                patch("desktop.home.show_actions", side_effect=lambda menu, _: menu.actions()[1]),
                patch("desktop.home.QDesktopServices.openUrl", return_value=True) as opened,
            ):
                home.options(home.entries[0], None)
                self.assertEqual(Path(opened.call_args.args[0].toLocalFile()), draft.recording)
                home.open_recordings()
                self.assertEqual(Path(opened.call_args.args[0].toLocalFile()), earlier.parent)
            with patch.object(Path, "unlink", side_effect=PermissionError):
                home.remove_entry(0)
                self.assertEqual(len(home.entries), 1)
                self.assertIn("delete", home.status.text())
            missing = recordings.save(bytes(640))
            home.add_entry(Draft("Coffee.", "Coffee.", 0.02, recording=missing))
            missing.unlink()
            self.assertIsNone(snapshot(home.entries, 1)[0]["recording"])
            with patch("desktop.home.show_actions", side_effect=lambda menu, _: menu.actions()[0]):
                home.clear_entries()
            self.assertFalse(home.entries)
            self.assertFalse(draft.recording.exists())
            self.assertTrue(earlier.exists())

    def test_fallback_reason_stays_with_draft_until_removed(self):
        from PySide6.QtWidgets import QLabel

        from desktop.controls import RowText
        from desktop.engine import Draft

        h = self.home()
        draft = Draft("Please check the file.", "Please check. The file.", 3, notice="Rewrite rejected · request changed")
        h.add_entry(draft)
        h.add_entry(Draft("Done.", "Done.", 1, edit_summary="Groq returned no changes"))
        h.state("idle")
        row = h.listing.itemAt(1).widget()
        self.assertIn("Kept draft · request changed", [v.text() for v in row.findChildren(QLabel)])
        self.assertEqual(row.findChild(RowText).toPlainText(), draft.text)
        self.assertFalse(h.entries[0][1].fallback_note)
        first = h.listing.itemAt(0).widget()
        self.assertIn("Groq returned no changes", [v.text() for v in first.findChildren(QLabel)])
        self.assertEqual(first.findChild(RowText).toPlainText(), "Done.")
        h.remove_entry(1)
        self.assertEqual(len(h.entries), 1)

    def test_long_transcripts_wrap_and_history_remains_bounded(self):
        from desktop.controls import RowText
        from desktop.engine import Draft

        h = self.home()
        for n in range(41):
            h.add_entry(Draft(f"{n} " + "x" * 250, "", 1))
        for _ in range(3):
            self.app.processEvents()
        self.assertEqual(len(h.entries), 40)
        for i in (0, 39):
            row = h.listing.itemAt(i).widget().findChild(RowText)
            self.assertEqual(row.toPlainText(), h.entries[i][1].text)
            self.assertGreater(row.height(), 2 * row.fontMetrics().height())
            self.assertGreaterEqual(row.viewport().height(), row.document().size().height())

    def test_suggestion_follows_its_row_and_copy_is_manual(self):
        from concurrent.futures import Future
        from time import perf_counter

        from PySide6.QtTest import QTest
        from PySide6.QtWidgets import QPushButton

        from desktop.controls import RowText
        from desktop.engine import Draft
        from smart import GroqReview

        h = self.home()
        review = GroqReview(perf_counter())
        review.job = Future()
        raw = "Those lights is on in the lodge."
        draft = Draft(raw, raw, 3, notice="Polish timed out", review=review, review_terms={"lodge": "Lodge"})
        with patch.object(h, "copy") as copy:
            h.add_entry(draft)
            h.add_entry(Draft("Следующая запись.", "Следующая запись.", 1))
            review.job.set_result(("Those lights are on in the lodge.", ""))
            QTest.qWait(170)
            self.assertIsNone(draft.review)
            self.assertEqual((draft.original, draft.text), (raw, raw))
            first = h.listing.itemAt(0).widget()
            second = h.listing.itemAt(1).widget()
            self.assertEqual(len(first.findChildren(RowText)), 1)
            expected = "Those lights are on in the Lodge."
            self.assertEqual([w.toPlainText() for w in second.findChildren(RowText)], [raw, expected])
            copy.assert_not_called()
            next(b for b in second.findChildren(QPushButton) if b.text() == "Copy suggestion").click()
            copy.assert_called_once_with(expected)
            next(b for b in second.findChildren(QPushButton) if b.accessibleName() == "Copy").click()
            copy.assert_called_with(raw)

    def test_removed_unchanged_or_rejected_reviews_never_add_a_suggestion(self):
        from concurrent.futures import Future
        from time import perf_counter

        from PySide6.QtWidgets import QPushButton

        from desktop.controls import RowText
        from desktop.engine import Draft
        from smart import GroqReview

        h = self.home()
        raw = "Please wait."
        for outcome in [(raw, ""), ("Please leave.", "Rewrite rejected · missing details"), None]:
            review = GroqReview(perf_counter())
            review.job = Future()
            if outcome:
                review.job.set_result(outcome)
            draft = Draft(raw, raw, 1, review=review)
            h.add_entry(draft)
            row = h.listing.itemAt(0).widget()
            self.assertEqual(len(row.findChildren(RowText)), 1)
            self.assertFalse(any(b.text() == "Copy suggestion" for b in row.findChildren(QPushButton)))
            h.remove_entry(0)
            self.assertIsNone(draft.review)
            if not outcome:
                self.assertTrue(review.abort.is_set())
                review.job.set_result(("Please wait for me.", ""))
                self.app.processEvents()
                self.assertFalse(h.entries)


@unittest.skipUnless(enabled, "Requires requirements-windows.txt")
class DesktopTests(unittest.TestCase):
    def test_recording_matches_full_input_even_when_paste_fails(self):
        import wave
        from contextlib import nullcontext
        from tempfile import TemporaryDirectory
        from unittest.mock import Mock

        from desktop import recordings
        from desktop.app import Desktop
        from desktop.engine import Take, record
        from speech import FRAME_BYTES, RATE

        with wave.open("golden/audio/en-brief.wav", "rb") as wav:
            speech = wav.readframes(wav.getnframes())
        # Include silence that the recognizer normally trims.
        pcm = bytes(RATE * 2) + speech + bytes((-len(speech)) % FRAME_BYTES + RATE * 2)
        take = Take(None, "Polished", {}, audio=bytearray())
        frames = iter(range(0, len(pcm), FRAME_BYTES))

        def read(samples):
            start = next(frames)
            if start + FRAME_BYTES == len(pcm):
                take.request_stop()
            return pcm[start:start + FRAME_BYTES], False

        with (
            TemporaryDirectory() as root,
            patch.dict(os.environ, LOCALAPPDATA=root),
            patch("desktop.engine.polish_message", side_effect=lambda text, **kw: (text, "")),
        ):
            model = Mock()
            model.recognize.return_value = "Bring a jacket."
            draft = record(model, take, Mock(), Mock(), Mock(), lambda **kw: nullcontext(Mock(read=read)))
            self.assertFalse(list(recordings.folder().iterdir()))
            desktop = Mock(take=take, draft=draft)
            desktop.done = lambda message: Desktop.done(desktop, message)
            Desktop.undelivered(desktop, "Editor changed")
            desktop.home.add_entry.assert_called_once_with(draft)
            self.assertIsNone(take.audio)
            self.assertIn("Editor changed", draft.delivery_issue)
            with wave.open(str(draft.recording), "rb") as saved:
                self.assertEqual(saved.getparams()[:3], (1, 2, RATE))
                self.assertEqual(saved.readframes(saved.getnframes()), pcm)

    def test_recording_disabled_cancelled_empty_and_failed(self):
        from unittest.mock import Mock

        from desktop.app import Desktop
        from desktop.engine import Draft, Take

        with patch("desktop.app.recordings.save") as save:
            for audio, discard in [(None, False), (bytearray(), False), (bytearray(640), True)]:
                take = Take(None, "Polished", {}, audio=audio)
                if discard:
                    take.discard.set()
                desktop = Mock(take=take, draft=Draft("Rain.", "Rain.", 0.02))
                Desktop.done(desktop, "")
                self.assertIsNone(take.audio)
                if discard:
                    desktop.home.add_entry.assert_not_called()
            save.assert_not_called()
            take = Take(None, "Polished", {}, audio=bytearray(640))
            desktop = Mock(take=take, draft=None)
            Desktop.done(desktop, "No speech detected")
            save.assert_called_once_with(bytes(640))
            desktop.home.add_entry.assert_not_called()
            save.side_effect = PermissionError
            draft = Draft("Rain.", "Rain.", 0.02)
            desktop = Mock(take=Take(None, "Polished", {}, audio=bytearray(640)), draft=draft)
            Desktop.done(desktop, "")
            desktop.home.add_entry.assert_called_once_with(draft)
            self.assertIn("save recording", draft.history_note)
            self.assertFalse(draft.delivery_issue)
            self.assertEqual(draft.text, "Rain.")
            self.assertIsNone(draft.recording)

    def test_recording_rotation_and_incomplete_writes(self):
        from tempfile import TemporaryDirectory

        from desktop import recordings

        with TemporaryDirectory() as root, patch.dict(os.environ, LOCALAPPDATA=root):
            folder = recordings.folder()
            unrelated = folder / "Diktant-imported.wav"
            unrelated.write_bytes(b"keep")
            oldest = recordings.save(bytes(640))
            os.utime(oldest, (1, 1))
            saved = [recordings.save(bytes(640)) for _ in range(40)]
            self.assertFalse(oldest.exists())
            with patch("wave.Wave_write.writeframes", side_effect=OSError):
                with self.assertRaises(OSError):
                    recordings.save(bytes(640))
            self.assertEqual(set(folder.iterdir()), {unrelated, *saved})

    def test_startup_shortcut_round_trip(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory

        from desktop import startup

        with TemporaryDirectory() as folder:
            path = Path(folder) / "Diktant.lnk"
            with patch.object(startup, "shortcut_path", return_value=path):
                self.assertFalse(startup.enabled())
                startup.set_enabled(True)
                self.assertTrue(startup.enabled())
                self.assertIn("--tray", startup.ARGUMENTS)
                with patch.object(startup, "ARGUMENTS", '"another app"'):
                    for enabled in (False, True):
                        with self.assertRaises(FileExistsError):
                            startup.set_enabled(enabled)
                self.assertTrue(startup.enabled())
                startup.set_enabled(False)
                self.assertFalse(path.exists())

    def test_three_fixed_docks_on_each_work_area(self):
        from PySide6.QtCore import QPoint, QRect, QSize

        from desktop.bar import EDGES, SIDES, dock_position, nearest_edge

        for work in (QRect(0, 0, 1536, 816), QRect(-1920, 40, 1920, 1040), QRect(1536, -120, 1440, 900)):
            cx, cy = work.left() + work.width() // 2, work.top() + work.height() // 2
            centers = {
                "Bottom": QPoint(cx, work.bottom() - 17),
                "Left": QPoint(work.left() + 18, cy),
                "Right": QPoint(work.right() - 17, cy),
            }
            self.assertEqual(set(EDGES), set(centers))
            for edge, center in centers.items():
                for length in (56, 96):
                    size = QSize(36, length) if edge in SIDES else QSize(length, 36)
                    bar = QRect(dock_position(work, size, edge), size)
                    self.assertEqual(bar.topLeft() + QPoint(bar.width() // 2, bar.height() // 2), center)
                    self.assertTrue(work.contains(bar))
                    self.assertEqual(nearest_edge(work, center), edge)
            self.assertEqual(nearest_edge(work, QPoint(work.left() + 20, cy - 100)), "Left")
            self.assertEqual(nearest_edge(work, QPoint(cx + 235, work.top() + 45)), "Right")
            self.assertEqual(nearest_edge(work, QPoint(cx - 235, work.top() + 45)), "Left")
            self.assertEqual(dock_position(work, size, "Top"), dock_position(work, size, "Bottom"))

    def test_prepared_microphone_captures_only_during_take(self):
        from unittest.mock import Mock

        from desktop.engine import Microphone

        factory = Mock()
        mic = Microphone(factory)
        mic.prepare(None, True)
        stream = factory.return_value
        stream.start.assert_not_called()
        stream.read.assert_not_called()
        for _ in range(2):
            with mic(device=None) as current:
                self.assertIs(current, stream)
        factory.assert_called_once()
        self.assertEqual(stream.start.call_count, 2)
        self.assertEqual(stream.abort.call_count, 2)
        mic.prepare(None, False)
        stream.close.assert_called_once()
        self.assertIsNone(mic.stream)

    def test_ctrl_win_tap_hold_and_other_shortcuts(self):
        from unittest.mock import Mock

        from desktop.windows import CTRL_WIN, Hotkeys

        toggle, cancel, release = Mock(return_value=True), Mock(), Mock()
        hotkeys = Hotkeys(toggle, cancel, release)
        hotkeys.key = CTRL_WIN
        with (
            patch("desktop.windows.monotonic") as clock,
            patch("desktop.windows.ctrl_win_down") as held,
            patch("desktop.windows.down", return_value=False),
        ):
            # A very short tap may be reported by Windows between timer ticks.
            hotkeys.chord_up()
            toggle.assert_called_once()
            release.assert_not_called()
            toggle.reset_mock()
            held.return_value = True
            clock.return_value = 1
            hotkeys.check_chord()
            toggle.assert_called_once()  # No grace period before requesting audio.
            for clock.return_value in (1.10, 1.65):
                hotkeys.check_chord()
            hotkeys.chord_up()
            toggle.assert_called_once()
            release.assert_called_once()
            cancel.assert_not_called()
            # A longer shortcut like Ctrl + Win + Arrow consumes the release.
            for clock.return_value in (2, 2.12):
                hotkeys.check_chord()
            held.return_value = False
            for clock.return_value in (2.24, 2.37):
                hotkeys.check_chord()
            cancel.assert_called_once()
            release.assert_called_once()

    def test_ctrl_win_filters_repeats_until_the_same_win_key_is_released(self):
        import ctypes
        from unittest.mock import Mock

        import win32con as wc

        from desktop import windows

        for win, other in ((wc.VK_LWIN, wc.VK_RWIN), (wc.VK_RWIN, wc.VK_LWIN)):
            held = {win}
            hotkeys = windows.Hotkeys(Mock(return_value=True), Mock(), Mock())
            hotkeys.key = windows.CTRL_WIN
            with (
                self.subTest(win=win),
                patch.object(windows, "down", held.__contains__),
                patch.object(windows, "monotonic", return_value=1) as clock,
                patch.object(windows, "user") as user,
            ):
                user.SetWindowsHookExW.return_value = 123
                user.CallNextHookEx.return_value = 0
                hotkeys.check_chord()
                user.SetWindowsHookExW.assert_not_called()  # Win alone opens Start.
                held.add(wc.VK_CONTROL)
                hotkeys.check_chord()
                hotkeys.check_chord()
                user.SetWindowsHookExW.assert_called_once()
                callback = user.SetWindowsHookExW.call_args.args[1]

                def event(key, message, callback=callback):
                    vk = ctypes.c_ulong(key)
                    return callback(wc.HC_ACTION, message, ctypes.addressof(vk))

                self.assertEqual(event(win, wc.WM_KEYDOWN), 1)
                self.assertEqual(event(other, wc.WM_KEYDOWN), 0)
                self.assertEqual(event(wc.VK_LEFT, wc.WM_KEYDOWN), 0)
                self.assertEqual(event(wc.VK_LCONTROL, wc.WM_KEYUP), 0)
                held.remove(wc.VK_CONTROL)
                clock.return_value = 2
                hotkeys.chord_up()
                hotkeys.check_chord()
                hotkeys.release.assert_called_once()
                user.UnhookWindowsHookEx.assert_not_called()
                self.assertEqual(event(win, wc.WM_KEYDOWN), 1)
                self.assertEqual(event(win, wc.WM_SYSKEYDOWN), 1)
                self.assertEqual(event(win, wc.WM_KEYUP), 0)
                # Another press before the next timer tick is a new gesture.
                self.assertEqual(event(win, wc.WM_KEYDOWN), 0)
                hotkeys.check_chord()
                user.UnhookWindowsHookEx.assert_called_once_with(123)

    def test_win_repeat_guard_handles_win_first_release_and_shortcut_change(self):
        from unittest.mock import Mock

        import win32con as wc

        from desktop import windows

        held = {wc.VK_CONTROL, wc.VK_LWIN}
        hotkeys = windows.Hotkeys(Mock(return_value=True), Mock(), Mock())
        hotkeys.key = windows.CTRL_WIN
        with (
            patch.object(windows, "down", held.__contains__),
            patch.object(windows, "user") as user,
            patch.object(windows.win32gui, "UnregisterHotKey"),
        ):
            user.SetWindowsHookExW.side_effect = [123, 456]
            hotkeys.check_chord()
            held.remove(wc.VK_LWIN)
            hotkeys.chord_up()
            hotkeys.check_chord()  # Polling also recovers a missed key-up.
            user.UnhookWindowsHookEx.assert_called_once_with(123)
            held.clear()
            held.add(wc.VK_RWIN)
            hotkeys.chord_up()  # Ctrl was tapped between polls.
            hotkeys.close()
            user.UnhookWindowsHookEx.assert_called_with(456)
            hotkeys.chord_up()  # Ignore any release queued before closing.
            self.assertEqual(user.SetWindowsHookExW.call_count, 2)
            self.assertEqual(hotkeys.toggle.call_count, 2)

    def test_voice_sample_accept_retry_and_resume(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory
        import voice_samples

        with TemporaryDirectory() as tmp, patch("voice_samples.devices", return_value={}), \
                patch("voice_samples.sd.query_devices", return_value={"name": "Test"}), \
                patch("voice_samples.capture", side_effect=[b"retry", b"accepted"]) as capture, \
                patch("builtins.input", side_effect=["", "r", "e", "Проверь почту.", "", "", "q", "q"]), \
                patch("builtins.print"):
            folder = Path(tmp)
            voice_samples.collect(folder)
            voice_samples.collect(folder)
            self.assertEqual(capture.call_count, 2)
            self.assertEqual((folder / "01.wav").read_bytes(), b"accepted")
            self.assertEqual((folder / "01.txt").read_text(encoding="utf-8"), "Проверь почту.")
            self.assertFalse((folder / "02.wav").exists())

    def test_dictionary_order_and_boundaries(self):
        from desktop.engine import substitute

        terms = {"git": "Git", "git hub": "GitHub", "диктант": "Diktant", "github": "other"}
        self.assertEqual(substitute("Диктант, git hub, Git. Digit.", terms), "Diktant, GitHub, Git. Digit.")

    def test_polished_take_preserves_original_and_applies_dictionary_last(self):
        from contextlib import nullcontext
        from unittest.mock import Mock

        from desktop.engine import Take, record

        raw = "Um, can you check the tracker? I can help with that."
        rewrite = "Could you check the tracker? I can help with that."
        take = Take(None, "Polished", {"tracker": "TrackIt"})
        take.stop.set()
        with patch("desktop.engine.Session") as session, patch("smart.polish", return_value=rewrite) as edit:
            session.return_value.finish.return_value = (raw, 0)
            session.return_value.count = 150
            draft = record(None, take, Mock(), Mock(), Mock(), lambda **kw: nullcontext())
        session.assert_called_once_with(None)
        edit.assert_called_once()
        self.assertEqual(edit.call_args.args, ("Can you check the tracker? I can help with that.", "gemma"))
        self.assertEqual(draft.text, rewrite.replace("tracker", "TrackIt"))
        self.assertEqual(draft.original, raw)
        self.assertFalse(draft.notice)

    def test_stale_gemini_take_only_uses_local_editor(self):
        from contextlib import nullcontext
        from unittest.mock import Mock

        from desktop.engine import Take, record

        raw = "Um, can you check the tracker?"
        clean = "Can you check the tracker?"
        take = Take(None, "Gemini (cloud)", {"tracker": "TrackIt"})
        take.stop.set()
        with patch("desktop.engine.Session") as session, patch("desktop.engine.polish_message") as edit:
            session.return_value.finish.return_value = (raw, 0)
            session.return_value.count = 150
            edit.return_value = ("Could you check the tracker?", "")
            draft = record(None, take, Mock(), Mock(), Mock(), lambda **kw: nullcontext())
        session.assert_called_once_with(None)
        edit.assert_called_once_with(clean, discard=take.discard)
        self.assertEqual(draft.text, "Could you check the TrackIt?")
        self.assertEqual(draft.original, raw)
        self.assertFalse(draft.fallback_note)

    @patch("groq_editor.client.preconnect")
    def test_groq_budget_starts_on_stop_and_dictionary_is_applied_afterwards(self, preconnect):
        from contextlib import nullcontext
        from unittest.mock import Mock

        from desktop.engine import Take, record

        raw = "Um, can you check the tracker?"
        take = Take(None, "Groq (cloud)", {"tracker": "TrackIt"})
        with patch("desktop.engine.perf_counter", return_value=123.4):
            take.request_stop()
        with patch("desktop.engine.perf_counter", return_value=125.0):
            take.request_stop()
        with patch("desktop.engine.Session") as session, patch("desktop.engine.polish_message") as edit:
            session.return_value.finish.return_value = (raw, 0)
            session.return_value.count = 150
            edit.return_value = ("Could you check the tracker?", "")
            with patch("desktop.engine.perf_counter", side_effect=[123.6, 123.85]):
                draft = record(None, take, Mock(), Mock(), Mock(), lambda **kw: nullcontext())
        edit.assert_called_once_with(raw, "groq", stopped=123.4, discard=take.discard, review=ANY)
        preconnect.assert_called_once_with(123.4, take.discard)
        self.assertEqual(draft.text, "Could you check the TrackIt?")
        self.assertEqual(draft.original, raw)
        self.assertFalse(draft.fallback_note)
        self.assertEqual(draft.history_note, "Groq edited · 200 ms to draft · 250 ms editing")

    @patch("groq_editor.client.preconnect")
    def test_slow_groq_returns_draft_then_checked_suggestion_with_same_dictionary(self, preconnect):
        from contextlib import nullcontext
        from threading import Event
        from time import perf_counter
        from unittest.mock import Mock

        from desktop.engine import Take, record

        raw = "Проверь проверь фото в альбоме."
        fixed = "Проверь фото в альбоме."
        take = Take(None, "Groq (cloud)", {"фото": "снимки"})
        take.stop.set()
        release = Event()
        self.addCleanup(release.set)

        def delayed(*args, **kwargs):
            release.wait(2)
            return json.dumps({"text": fixed})

        with patch("desktop.engine.Session") as session, patch("groq_editor.client.rewrite", side_effect=delayed) as edit:
            session.return_value.finish.return_value = (raw, 0)
            session.return_value.count = 150
            take.stopped_at = perf_counter() - .78
            draft = record(None, take, Mock(), Mock(), Mock(), lambda **kw: nullcontext())
            self.assertIn("deadline", draft.history_note)
            self.assertEqual(draft.text, "Проверь проверь снимки в альбоме.")
            self.assertEqual(draft.original, raw)
            self.assertIsNone(draft.poll_review())
            release.set()
            draft.review.job.result(timeout=1)
            self.assertEqual(draft.poll_review(), ("Проверь снимки в альбоме.", ""))
            self.assertIsNone(draft.review)
            self.assertEqual(draft.text, "Проверь проверь снимки в альбоме.")
            self.assertEqual(draft.original, raw)
            edit.assert_called_once()

    @patch("groq_editor.client.preconnect")
    def test_groq_distinguishes_unchanged_from_fallback_before_dictionary(self, preconnect):
        from contextlib import nullcontext
        from unittest.mock import Mock

        from desktop.engine import Take, record

        take = Take(None, "Groq (cloud)", {"tracker": "TrackIt"})
        take.request_stop()
        with patch("desktop.engine.Session") as session, patch("desktop.engine.polish_message") as edit:
            session.return_value.finish.return_value = ("Um, please check the tracker.", 0)
            session.return_value.count = 150
            for notice in ("", "Polish timed out", "Rewrite rejected · missing question"):
                edit.return_value = ("Um, please check the tracker.", notice)
                draft = record(None, take, Mock(), Mock(), Mock(), lambda **kw: nullcontext())
                self.assertEqual(draft.text, "Um, please check the TrackIt.")
                self.assertEqual("Groq returned no changes" in draft.history_note, not notice)
                self.assertEqual("Kept draft" in draft.history_note, bool(notice))
                self.assertEqual(bool(draft.fallback_note), bool(notice))
        self.assertEqual(preconnect.call_count, 3)

    @patch("groq_editor.client.preconnect")
    @patch("groq_editor.client.rewrite")
    def test_groq_interprets_correction_and_rejection_preserves_the_original(self, rewrite, preconnect):
        from contextlib import nullcontext
        from unittest.mock import Mock

        from desktop.engine import Take, record

        raw = ("Hi Sam, are you free for tea on Friday at 2 p.m. "
               "Actually no make it Make that 4:30 p.m. At the park.")
        expected = "Hi Sam, are you free for tea on Friday at 4:30 p.m. at the park?"
        with patch("desktop.engine.Session") as session:
            session.return_value.finish.return_value = (raw, 0)
            session.return_value.count = 150
            for candidate in (expected, expected.replace("4:30", "2"), expected.replace("p.m.", "a.m.")):
                take = Take(None, "Groq (cloud)", {})
                take.request_stop()
                rewrite.return_value = json.dumps({"text": candidate, "changes": [["2 p.m.", "4:30 p.m."]]})
                with patch("desktop.engine.clean", side_effect=AssertionError), patch("smart.clean", side_effect=AssertionError):
                    draft = record(None, take, Mock(), Mock(), Mock(), lambda **kw: nullcontext())
                self.assertEqual(rewrite.call_args.args[0], raw)
                self.assertEqual((draft.original, draft.text), (raw, candidate if candidate == expected else raw))
                self.assertIn("Groq edited" if candidate == expected else "numbers changed", draft.history_note)

    def test_discard_during_polish_does_not_return_a_draft(self):
        from contextlib import nullcontext
        from unittest.mock import Mock

        from desktop.engine import Take, record

        take = Take(None, "Polished", {})
        take.stop.set()

        def cancel(draft, *, discard):
            discard.set()
            return draft, "Cancelled"

        with patch("desktop.engine.Session") as session, patch("desktop.engine.polish_message", side_effect=cancel):
            session.return_value.finish.return_value = ("Keep private.", 0)
            session.return_value.count = 150
            self.assertIsNone(record(None, take, Mock(), Mock(), Mock(), lambda **kw: nullcontext()))

    def test_silence_and_discard(self):
        from desktop.engine import Take, record

        take = Take(None, "Polished", {})

        class Silence:
            def __init__(self, **kwargs):
                pass

            def __enter__(self):
                return self

            def __exit__(self, *args):
                pass

            def read(self, samples):
                take.stop.set()
                return bytes(samples * 2), False

        def noop():
            pass

        for discard in (False, True):
            take.stop.clear()
            if discard:
                take.discard.set()
            self.assertIsNone(record(None, take, noop, noop, noop, Silence))

    def test_terminal_focus_settles_without_accepting_the_container(self):
        from unittest.mock import Mock

        from desktop.windows import Destination, Field

        dest = Destination.__new__(Destination)
        dest.uia = Mock(UIA_EditControlTypeId=50004, UIA_DocumentControlTypeId=50030)
        dest.automation = Mock()
        focused = dest.automation.GetFocusedElement
        expected = (7, 7, None)

        def control(kind=50004, readonly=False, password=False):
            item = Mock(CurrentControlType=kind, CurrentIsPassword=password,
                        CurrentIsEnabled=True, CurrentHasKeyboardFocus=True, CurrentProcessId=-1)
            item.GetCurrentPropertyValue.return_value = readonly
            item.GetRuntimeId.return_value = (42, 8)
            return item

        document = control(50030, readonly=True)
        edit = control()
        with (
            patch("desktop.windows.focus", return_value=expected) as focus,
            patch("desktop.windows.monotonic", return_value=1),
            patch("desktop.windows.sleep") as sleep,
        ):
            focused.side_effect = [document, None, OSError(), edit]
            self.assertEqual(dest._read(expected, 1.16), Field(expected, (42, 8)))
            self.assertEqual(sleep.call_count, 3)
            for blocked in (control(password=True), control(readonly=True), control(50000)):
                focused.reset_mock()
                focused.side_effect = [blocked, edit]
                self.assertIsNone(dest._read(expected, 1.16))
                focused.assert_called_once()
            focused.side_effect = [document]
            self.assertIsNone(dest._read(expected, 1))
            focused.side_effect = [document, edit]
            focus.side_effect = [expected, (8, 8, None)]
            self.assertIsNone(dest._read(expected, 1.16))

    def test_busy_clipboard_rechecks_editor_before_pasting_unpolished_draft(self):
        from unittest.mock import Mock

        from desktop.app import Desktop
        from desktop.engine import Draft
        from desktop.windows import Field, Paste

        field = Field((4, 2, None), (1,))
        for text, changed, busy in (
            ("The library opens at noon.", False, False),
            ("Поезд прибудет вечером.", False, False),
            ("Check the invoice.", True, False),
            ("Закрой окно.", False, True),
        ):
            with (
                self.subTest(text=text),
                patch("desktop.app.focus", return_value=field.focus),
                patch("desktop.windows.focus", return_value=field.focus),
                patch("desktop.app.modifiers_down", return_value=False),
                patch("desktop.windows.modifiers_down", return_value=False),
                patch("desktop.app.monotonic", side_effect=[1, 1.04, 1.21]),
                patch("desktop.windows.cb") as cb,
                patch("desktop.windows._snapshot", return_value=[]),
                patch("desktop.windows._replace") as replace,
                patch("desktop.windows._paste", return_value=True) as send,
                patch("desktop.windows.QTimer"),
            ):
                import win32gui

                d = Mock(pressed=None, original_focus=field.focus, changed_field=False,
                         deadline=2, clipboard_deadline=None, paste=Paste(7))
                d.draft = Draft(text, text, 1, notice="Rewrite rejected")
                d.undelivered = lambda reason: Desktop.undelivered(d, reason)
                d.initial.result.return_value = d.final.result.return_value = field
                cb.GetClipboardOwner.return_value = 7
                locked = win32gui.error(5, "OpenClipboard", "Access denied")
                cb.OpenClipboard.side_effect = [locked, locked if busy else None]
                Desktop.poll(d)
                d.done.assert_not_called()
                replace.assert_not_called()
                d.destination.inspect.return_value.result.return_value = (
                    Field(field.focus, (2,)) if changed else field
                )
                Desktop.poll(d)
                d.destination.inspect.assert_called_once()
                if busy:
                    d.done.assert_not_called()
                    Desktop.poll(d)
                if changed or busy:
                    send.assert_not_called()
                    replace.assert_not_called()
                    d.done.assert_called_once_with("Not inserted · Copy from Home")
                    self.assertIn("Editor changed" if changed else "Clipboard busy", d.draft.history_note)
                    self.assertIn("Rewrite rejected", d.draft.history_note)
                else:
                    send.assert_called_once()
                    self.assertEqual(replace.call_args.args[0][0][1].decode("utf-16-le"), text + "\0")
                    self.assertFalse(d.draft.delivery_issue)

    def test_new_copy_wins(self):
        from desktop.windows import Paste

        with patch("desktop.windows.cb") as cb, patch("desktop.windows._replace") as replace:
            cb.GetClipboardSequenceNumber.return_value = 5
            paste = Paste(1)
            paste.pending = (4, [])
            paste.restore()
            replace.assert_not_called()
            self.assertIsNone(paste.pending)
            cb.CloseClipboard.assert_called_once()

    def test_wrong_window_no_clipboard(self):
        from desktop.windows import Field, Paste

        with (
            patch("desktop.windows.cb") as cb,
            patch("desktop.windows.focus", return_value=(5, 2, None)),
            patch("desktop.windows.modifiers_down", return_value=False),
        ):
            self.assertFalse(Paste(1).insert(Field((4, 2, None), (1,)), "test"))
            cb.OpenClipboard.assert_not_called()

    def test_press_and_hold(self):
        from unittest.mock import Mock

        from desktop.app import Desktop

        desktop = Mock()
        desktop.original_focus = None
        desktop.draft = None
        with patch("desktop.app.monotonic", return_value=10), patch("desktop.app.down", return_value=False):
            desktop.pressed = (9.85, 68)
            Desktop.poll(desktop)
            desktop.toggle.assert_not_called()
            desktop.pressed = (9.0, 68)
            Desktop.poll(desktop)
            desktop.toggle.assert_called_once()
