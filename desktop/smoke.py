"""Opt-in Windows desktop check. Uses a disposable external editor and synthetic speech."""

import subprocess
import sys
import tempfile
import threading
import time
import wave
from contextlib import contextmanager
from pathlib import Path

import win32api
import win32con as wc
import win32gui as gui

SWITCH = wc.WM_APP + 1
OPEN = wc.WM_APP + 2


def editor():
    fields = []

    def handler(hwnd, msg, wparam, lparam):
        if msg == SWITCH:
            gui.SetFocus(fields[wparam])
            return 0
        if msg == OPEN:
            gui.ShowWindow(hwnd, wc.SW_SHOW)
            if gui.GetForegroundWindow() != hwnd:
                try:
                    gui.SetForegroundWindow(hwnd)
                except gui.error:
                    pass
            gui.SetFocus(fields[0])
            return 0
        if msg == wc.WM_DESTROY:
            gui.PostQuitMessage(0)
            return 0
        return gui.DefWindowProc(hwnd, msg, wparam, lparam)

    wcx = gui.WNDCLASS()
    wcx.lpfnWndProc = handler
    wcx.lpszClassName = "DiktantFixture"
    wcx.hbrBackground = wc.COLOR_WINDOW + 1
    cls = gui.RegisterClass(wcx)
    parent = gui.CreateWindow(
        cls, "Diktant · Synthetic speech test", wc.WS_OVERLAPPEDWINDOW, 250, 250, 560, 400, 0, 0, 0, None
    )
    for i, style in enumerate([wc.ES_MULTILINE, wc.ES_MULTILINE, wc.ES_PASSWORD]):
        fields.append(
            gui.CreateWindowEx(
                wc.WS_EX_CLIENTEDGE,
                "Edit",
                "",
                wc.WS_CHILD | wc.WS_VISIBLE | style,
                20,
                20 + 115 * i,
                490,
                98,
                parent,
                200 + i,
                0,
                None,
            )
        )
    print(parent, *fields, flush=True)
    gui.PumpMessages()


@contextmanager
def external_editor():
    cmd = [sys.executable, "-m", "desktop.smoke", "--editor"]
    with subprocess.Popen(cmd, stdout=subprocess.PIPE, text=True) as proc:
        parent, first, second, password = map(int, proc.stdout.readline().strip().split())
        try:
            yield parent, first, second, password
        finally:
            gui.PostMessage(parent, wc.WM_CLOSE, 0, 0)
            proc.wait(5)


def exercise():
    import ctypes

    from PySide6.QtCore import QSettings
    from PySide6.QtWidgets import QApplication

    from desktop.app import Desktop
    from desktop.engine import Microphone
    from desktop.home import apply_style
    from desktop.windows import HOTKEY, _replace, _snapshot, cb, focus, modifiers_down

    app = QApplication([])
    app.setQuitOnLastWindowClosed(False)
    apply_style(app)

    def wait(check, timeout=5):
        end = time.monotonic() + timeout
        while not check():
            if time.monotonic() > end:
                raise TimeoutError("Desktop did not reach expected state")
            app.processEvents()
            time.sleep(0.01)
        app.processEvents()

    def text(hwnd):
        data = ctypes.create_unicode_buffer(250)
        gui.SendMessage(hwnd, wc.WM_GETTEXT, len(data), ctypes.addressof(data))
        return data.value.replace("\r\n", "\n")

    ready = threading.Event()

    class Clip:
        def __init__(self, **kwargs):
            with wave.open("golden/audio/en-list-spoken.wav", "rb") as wav:
                data = wav.readframes(wav.getnframes())
            # Start in the very first frame with an audible sample.
            onset = next(i for i, sample in enumerate(memoryview(data).cast("h")) if abs(sample) > 150)
            self.pcm = data[2 * onset :]
            self.active = False

        def start(self):
            assert not self.active
            ready.clear()
            self.active = True
            self.at = 0

        def abort(self):
            self.active = False

        def close(self):
            assert not self.active

        def read(self, samples):
            assert self.active
            data = self.pcm[self.at : self.at + samples * 2]
            self.at += samples * 2
            if not data:
                ready.set()
            time.sleep(0.004)
            return data.ljust(samples * 2, b"\0"), False

    def snapshot():
        cb.OpenClipboard(0)
        try:
            return {
                fmt: data
                for fmt, data in _snapshot()
                if fmt
                not in (
                    cb.RegisterClipboardFormat("ExcludeClipboardContentFromMonitorProcessing"),
                    wc.CF_LOCALE,
                )
            }
        finally:
            cb.CloseClipboard()

    def clicked(cancel=False):
        hwnd = int(d.bar.winId())
        x, y = d.bar.width() // 2, d.bar.height() // 2
        scale = d.bar.devicePixelRatioF()
        pt = int(x * scale) | (int(y * scale) << 16)
        if cancel:
            gui.SendMessage(hwnd, wc.WM_RBUTTONDOWN, wc.MK_RBUTTON, pt)
            gui.SendMessage(hwnd, wc.WM_RBUTTONUP, 0, pt)
        else:
            gui.SendMessage(hwnd, wc.WM_LBUTTONDOWN, wc.MK_LBUTTON, pt)
            gui.SendMessage(hwnd, wc.WM_LBUTTONUP, 0, pt)
        app.processEvents()

    def hotkey():
        assert d.hotkeys.key and not modifiers_down()
        win32api.PostThreadMessage(win32api.GetCurrentThreadId(), wc.WM_HOTKEY, HOTKEY, 0)
        app.processEvents()

    with tempfile.TemporaryDirectory() as temp, external_editor() as (hwnd, first, second, password):
        cfg = QSettings(str(Path(temp) / "prefs.ini"), QSettings.IniFormat)
        d = Desktop(cfg, Microphone(Clip))
        before = None
        try:
            wait(lambda: d.stage != "loading", 40)
            assert d.stage == "idle"
            assert d.bar.width() == 56 and not d.microphone.stream.active
            gui.SendMessage(hwnd, OPEN, 0, 0)
            d.home.hide()
            if gui.GetForegroundWindow() != hwnd:
                gui.SetWindowPos(hwnd, wc.HWND_TOPMOST, 0, 0, 0, 0, wc.SWP_NOSIZE | wc.SWP_NOMOVE)
                old = win32api.GetCursorPos()
                try:
                    win32api.SetCursorPos(gui.ClientToScreen(first, (10, 10)))
                    if gui.WindowFromPoint(win32api.GetCursorPos()) != first:
                        raise RuntimeError("Test editor obscured")
                    win32api.mouse_event(wc.MOUSEEVENTF_LEFTDOWN, 0, 0)
                    win32api.mouse_event(wc.MOUSEEVENTF_LEFTUP, 0, 0)
                finally:
                    win32api.SetCursorPos(old)
                gui.SetWindowPos(hwnd, wc.HWND_NOTOPMOST, 0, 0, 0, 0, wc.SWP_NOSIZE | wc.SWP_NOMOVE)
            wait(lambda: focus() and focus()[1] == first)
            before = snapshot()
            cb.OpenClipboard(int(d.home.winId()))
            try:
                _replace([(wc.CF_UNICODETEXT, "Clipboard restore check\0".encode("utf-16-le"))])
            finally:
                cb.CloseClipboard()
            control = snapshot()
            gui.SendMessage(first, wc.WM_SETTEXT, 0, "Replace me")
            gui.SendMessage(first, wc.EM_SETSEL, 0, -1)
            clicked()
            wait(lambda: d.stage == "recording" and ready.is_set())
            assert focus()[1] == first, "The floating bar took focus"
            assert d.initial.result(), "Editor not recognized"
            assert d.bar.stage == "recording"
            assert d.bar.width() == 96
            clicked()
            wait(lambda: d.stage == "idle")
            wait(lambda: not d.paste.pending)
            expected = "1. List\n2. List\n3. List."
            assert d.home.entries[0][1].text == expected, "Transcript mismatch"
            assert not d.microphone.stream.active
            assert text(first) == expected, f"Paste failed, status {d.home.status.text()}"
            assert control == snapshot(), "Clipboard changed"
            print("PASS  Floating mic, GigaAM, spoken list, selected text, clipboard restore", flush=True)
            hotkey()
            wait(lambda: d.stage == "recording")
            gui.SendMessage(hwnd, SWITCH, 1, 0)
            wait(lambda: ready.is_set())
            hotkey()
            wait(lambda: d.stage == "idle")
            assert text(first) == expected and not text(second) and len(d.home.entries) == 2
            print("PASS  Hotkey messages and field switch recovery", flush=True)
            gui.SendMessage(hwnd, SWITCH, 2, 0)
            hotkey()
            wait(lambda: d.stage == "recording")
            assert d.initial.result() is None
            clicked(cancel=True)
            wait(lambda: d.stage == "idle")
            assert not text(password) and len(d.home.entries) == 2
            assert not d.microphone.stream.active
            print("PASS  Password exclusion and cancellation", flush=True)
        finally:
            if before is not None and cb.GetClipboardOwner() == int(d.home.winId()):
                cb.OpenClipboard(int(d.home.winId()))
                try:
                    _replace(list(before.items()))
                finally:
                    cb.CloseClipboard()
            d.close()


if __name__ == "__main__":
    if "--editor" in sys.argv:
        editor()
    else:
        exercise()
