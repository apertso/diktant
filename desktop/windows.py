"""Windows hotkeys and guarded, one-shot delivery to the original text editor."""

import ctypes as c
import os
from concurrent.futures import ThreadPoolExecutor
from ctypes import wintypes as w
from dataclasses import dataclass
from time import monotonic, sleep

import comtypes
import win32api
import win32clipboard as cb
import win32con as wc
import win32gui
import win32process
from comtypes.client import CreateObject, GetModule
from PySide6.QtCore import QAbstractNativeEventFilter, Qt, QTimer

user = c.WinDLL("user32", use_last_error=True)
kernel = c.WinDLL("kernel32", use_last_error=True)
kernel.GlobalSize.argtypes = [w.HANDLE]
kernel.GlobalSize.restype = c.c_size_t
kernel.GlobalLock.argtypes = [w.HANDLE]
kernel.GlobalLock.restype = c.c_void_p
kernel.GlobalUnlock.argtypes = [w.HANDLE]
kernel.GlobalAlloc.argtypes = [w.UINT, c.c_size_t]
kernel.GlobalAlloc.restype = w.HANDLE
kernel.GlobalFree.argtypes = [w.HANDLE]
user.SetClipboardData.argtypes = [w.UINT, w.HANDLE]
user.SetClipboardData.restype = w.HANDLE

_HookProc = c.WINFUNCTYPE(c.c_ssize_t, c.c_int, w.WPARAM, w.LPARAM)
user.SetWindowsHookExW.argtypes = [c.c_int, _HookProc, w.HINSTANCE, w.DWORD]
user.SetWindowsHookExW.restype = w.HHOOK
user.CallNextHookEx.argtypes = [w.HHOOK, c.c_int, w.WPARAM, w.LPARAM]
user.CallNextHookEx.restype = c.c_ssize_t
user.UnhookWindowsHookEx.argtypes = [w.HHOOK]

CTRL_WIN = "Ctrl + Win"
KEYS = {
    CTRL_WIN: (wc.MOD_CONTROL | wc.MOD_WIN, 0),
    "Ctrl + Alt + D": (3, ord("D")),
    "Ctrl + Shift + Space": (6, wc.VK_SPACE),
    "Ctrl + Alt + Space": (3, wc.VK_SPACE),
    "F8": (0, wc.VK_F8),
    "F9": (0, wc.VK_F9),
}
HOTKEY, CANCEL = 0x6411, 0x6412


def down(key):
    return win32api.GetAsyncKeyState(key) & 0x8000 != 0


def modifiers_down():
    return any(down(key) for key in (wc.VK_CONTROL, wc.VK_MENU, wc.VK_SHIFT, wc.VK_LWIN, wc.VK_RWIN))


def ctrl_win_down():
    return down(wc.VK_CONTROL) and (down(wc.VK_LWIN) or down(wc.VK_RWIN))


class Hotkeys(QAbstractNativeEventFilter):
    def __init__(self, toggle, cancel, release):
        super().__init__()
        self.toggle, self.cancel = toggle, cancel
        self.release = release
        self.key = None
        self.esc = False
        self.chord = QTimer(interval=8, timerType=Qt.PreciseTimer)
        self.chord.timeout.connect(self.check_chord)
        self.win_hook = self.held_win = None
        self.win_proc = _HookProc(self._filter_win_repeat)
        self.reset_chord()

    def _guard_win(self):
        # If Ctrl comes up first, auto-repeat can turn the still-held Win
        # into a standalone press. Keep the guard until that Win key comes up.
        self.held_win = next((vk for vk in (wc.VK_LWIN, wc.VK_RWIN) if down(vk)), None)
        if self.held_win and not self.win_hook:
            self.win_hook = user.SetWindowsHookExW(
                wc.WH_KEYBOARD_LL, self.win_proc, win32api.GetModuleHandle(None), 0
            )

    def _filter_win_repeat(self, code, message, data):
        # vkCode is the first DWORD in KBDLLHOOKSTRUCT. The initial Win down
        # already reached Windows before we installed the hook.
        if code == wc.HC_ACTION and w.DWORD.from_address(data).value == self.held_win:
            if message in (wc.WM_KEYDOWN, wc.WM_SYSKEYDOWN):
                return 1
            self.held_win = None  # Pass the release and any fresh press through immediately.
        return user.CallNextHookEx(None, code, message, data)

    def _unguard_win(self):
        self.held_win = None
        if self.win_hook:
            user.UnhookWindowsHookEx(self.win_hook)
            self.win_hook = None

    def reset_chord(self):
        self.since = None
        self.triggered = False
        self.started_take = False
        self.released = None

    def check_chord(self):
        # Also clean up if the release was missed, e.g. on a desktop switch.
        if self.win_hook and (not self.held_win or not down(self.held_win)):
            self._unguard_win()
        # A registered modifier-only shortcut sends WM_HOTKEY on release.
        # Sample only these modifiers to start capturing while they are held.
        now = monotonic()
        if ctrl_win_down():
            self.released = None
            if self.since is None:
                self.since = now
            if down(wc.VK_MENU) or down(wc.VK_SHIFT):
                return
            if not self.triggered:
                self._guard_win()
                self.triggered = True
                self.started_take = self.toggle()
        elif self.since is not None:
            if self.released is None:
                self.released = now
            elif now - self.released >= 0.08:
                # Another Windows shortcut used the chord. No matching release.
                if self.started_take:
                    self.cancel()
                self.reset_chord()

    def chord_up(self):
        if self.key != CTRL_WIN:  # The shortcut changed while WM_HOTKEY was queued.
            return
        triggered, started, since = self.triggered, self.started_take, self.since
        self.reset_chord()
        if not triggered:
            self._guard_win()  # A tap can fall entirely between timer ticks.
            self.toggle()
        elif started and monotonic() - since >= 0.36:
            self.release()

    def choose(self, label):
        if label == self.key:
            return True
        old = self.key
        if old:
            win32gui.UnregisterHotKey(None, HOTKEY)
        self.chord.stop()
        self._unguard_win()
        self.reset_chord()
        self.key = None
        if label not in KEYS:
            return False
        mods, vk = KEYS[label]
        try:
            win32gui.RegisterHotKey(None, HOTKEY, mods | 0x4000, vk)
        except win32gui.error:
            if old:
                self.choose(old)
            return False
        self.key = label
        if label == CTRL_WIN:
            self.chord.start()
        return True

    def cancel_key(self, active):
        if active == self.esc:
            return
        try:
            if active:
                win32gui.RegisterHotKey(None, CANCEL, 0x4000, wc.VK_ESCAPE)
            else:
                win32gui.UnregisterHotKey(None, CANCEL)
            self.esc = active
        except win32gui.error:
            pass

    def close(self):
        self.cancel_key(False)
        self.choose(None)

    def nativeEventFilter(self, kind, message):
        msg = w.MSG.from_address(int(message))
        if msg.message == wc.WM_HOTKEY and msg.wParam in (HOTKEY, CANCEL):
            action = self.chord_up if self.key == CTRL_WIN else self.toggle
            QTimer.singleShot(0, action if msg.wParam == HOTKEY else self.cancel)
            return True, 0
        return False, 0


class _GuiInfo(c.Structure):
    _fields_ = (
        [("size", w.DWORD), ("flags", w.DWORD)]
        + [(x, w.HWND) for x in ("active", "focus", "capture", "menu", "move", "caret")]
        + [("position", w.RECT)]
    )


def focus():
    """Only handles and cursor coordinates. Never get the title or editor contents."""
    try:
        hwnd = win32gui.GetForegroundWindow()
        if not hwnd:
            return None
        tid, pid = win32process.GetWindowThreadProcessId(hwnd)
        if pid == os.getpid():
            return None
        gui = _GuiInfo()
        gui.size = c.sizeof(gui)
        if not user.GetGUIThreadInfo(tid, c.byref(gui)) or not gui.focus or gui.menu:
            return None
        cursor = (gui.caret, gui.position.left, gui.position.top) if gui.caret else None
        return hwnd, gui.focus, cursor
    except win32gui.error:
        return None


@dataclass(frozen=True)
class Field:
    focus: tuple
    runtime_id: tuple


_FOCUS_PENDING = object()


class Destination:
    """Query UI Automation in a worker, never in the window message loop."""

    def __init__(self):
        self.automation = None
        self.pool = ThreadPoolExecutor(
            max_workers=1, initializer=comtypes.CoInitializeEx, initargs=(comtypes.COINIT_MULTITHREADED,)
        )
        self.pool.submit(self._initialize)

    def _initialize(self):
        self.uia = GetModule("UIAutomationCore.dll")
        self.automation = CreateObject(self.uia.CUIAutomation, interface=self.uia.IUIAutomation)

    def _read(self, expected, deadline):
        # Electron can briefly expose the containing document while the
        # terminal textarea acquires focus. Never select a child ourselves.
        while expected and focus() == expected:
            result = self._read_once(expected)
            if result is not _FOCUS_PENDING:
                return result
            if monotonic() + 0.02 > deadline:
                break
            sleep(0.02)
        return None

    def _read_once(self, expected):
        try:
            if not self.automation:
                self._initialize()
            item = self.automation.GetFocusedElement()
            uia = self.uia
            if not item:
                return _FOCUS_PENDING
            if (
                item.CurrentIsPassword
                or not item.CurrentIsEnabled
                or item.CurrentProcessId == os.getpid()
            ):
                return None
            kind = item.CurrentControlType
            if not item.CurrentHasKeyboardFocus or kind in (
                uia.UIA_PaneControlTypeId, uia.UIA_WindowControlTypeId
            ):
                return _FOCUS_PENDING
            if kind not in (
                uia.UIA_EditControlTypeId,
                uia.UIA_DocumentControlTypeId,
                uia.UIA_ComboBoxControlTypeId,
            ):
                return None
            get = item.GetCurrentPropertyValue
            read_only = get(uia.UIA_ValueIsReadOnlyPropertyId)
            if kind == uia.UIA_DocumentControlTypeId and read_only is not False:
                if read_only is True:
                    return _FOCUS_PENDING
                # A browser page is also a Document. Require an editable selection.
                pattern = item.GetCurrentPattern(uia.UIA_TextPatternId)
                if not pattern:
                    return _FOCUS_PENDING
                text = pattern.QueryInterface(uia.IUIAutomationTextPattern)
                selection = text.GetSelection()
                if (
                    not selection.Length
                    or selection.GetElement(0).GetAttributeValue(uia.UIA_IsReadOnlyAttributeId) is not False
                ):
                    return _FOCUS_PENDING
            elif read_only is True or (kind == uia.UIA_ComboBoxControlTypeId and read_only is not False):
                return None
            identity = tuple(item.GetRuntimeId())
            if not identity:
                return _FOCUS_PENDING
            if focus() == expected:
                return Field(expected, identity)
        except (comtypes.COMError, OSError):
            return _FOCUS_PENDING
        except (TypeError, ValueError, AttributeError, ImportError):
            # Unknown or inaccessible controls always get the recovery path.
            return None
        return None

    def inspect(self, expected):
        return self.pool.submit(self._read, expected, monotonic() + 0.16)

    def close(self):
        self.pool.shutdown(wait=False, cancel_futures=True)


class _Keyboard(c.Structure):
    _fields_ = [
        ("vk", w.WORD),
        ("scan", w.WORD),
        ("flags", w.DWORD),
        ("time", w.DWORD),
        ("extra", c.c_size_t),
    ]


class _Event(c.Union):
    _fields_ = [("keyboard", _Keyboard), ("mouse", c.c_byte * (32 if c.sizeof(c.c_void_p) == 8 else 24))]


class _Input(c.Structure):
    _fields_ = [("kind", w.DWORD), ("event", _Event)]


def _paste():
    # A single Ctrl+V also handles lists. No Enter key, even for multiline drafts.
    events = (_Input * 4)()
    for event, vk, flags in zip(events, (wc.VK_CONTROL, ord("V"), ord("V"), wc.VK_CONTROL), (0, 0, 2, 2)):
        event.kind = 1
        event.event.keyboard = _Keyboard(vk, 0, flags, 0, 0)
    return user.SendInput(4, events, c.sizeof(_Input)) == 4


def _snapshot():
    # Preserve the original native formats, including HTML, RTF, file lists and DIBs.
    # Skip conversions Windows synthesizes automatically. Decline non-memory formats.
    formats = []
    fmt = cb.EnumClipboardFormats(0)
    while fmt:
        formats.append(fmt)
        fmt = cb.EnumClipboardFormats(fmt)
    skip = {wc.CF_TEXT, wc.CF_OEMTEXT} if wc.CF_UNICODETEXT in formats else set()
    if wc.CF_DIB in formats or wc.CF_DIBV5 in formats:
        skip.add(wc.CF_BITMAP)
    saved = []
    size = 0
    for fmt in formats:
        if fmt in skip:
            continue
        if fmt in (2, 3, 9, 14) or 0x80 <= fmt < 0x400:
            raise ValueError("Non-memory clipboard format")
        handle = cb.GetClipboardDataHandle(fmt)
        count = kernel.GlobalSize(handle)
        size += count
        if not count or size > 32 * 1024 * 1024:
            raise ValueError("Unsupported clipboard size")
        address = kernel.GlobalLock(handle)
        if not address:
            raise ValueError("Clipboard unavailable")
        try:
            saved.append((fmt, c.string_at(address, count)))
        finally:
            kernel.GlobalUnlock(handle)
    return saved


def _put(fmt, data):
    # pywin32 appends a byte to byte strings, including binary clipboard data.
    block = kernel.GlobalAlloc(0x0002, len(data))
    if not block:
        raise c.WinError(c.get_last_error())
    try:
        address = kernel.GlobalLock(block)
        if not address:
            raise c.WinError(c.get_last_error())
        try:
            c.memmove(address, data, len(data))
        finally:
            kernel.GlobalUnlock(block)
        if not user.SetClipboardData(fmt, block):
            raise c.WinError(c.get_last_error())
    except Exception:
        kernel.GlobalFree(block)
        raise


def _replace(formats):
    cb.EmptyClipboard()
    if not formats:
        return
    # Do not publish either the draft or the restored data to Windows history or sync.
    exclude = cb.RegisterClipboardFormat("ExcludeClipboardContentFromMonitorProcessing")
    _put(exclude, b"\x01\x00\x00\x00")
    for fmt, data in formats:
        if fmt != exclude:
            _put(fmt, data)


class ClipboardBusy(Exception):
    """No clipboard change or keystroke has occurred. Safe to try again."""


class Paste:
    def __init__(self, handle):
        self.handle = handle
        self.pending = None

    def insert(self, target, text):
        if not target or modifiers_down() or focus() != target.focus:
            return False
        if self.pending:
            raise ClipboardBusy
        normalized = text.replace("\r\n", "\n").replace("\r", "\n").replace("\n", "\r\n")
        payload = (normalized + "\0").encode("utf-16-le")
        try:
            cb.OpenClipboard(self.handle)
        except win32gui.error as exc:
            raise ClipboardBusy from exc
        try:
            try:
                backup = _snapshot()
                if focus() != target.focus or modifiers_down():
                    return False
                try:
                    _replace([(wc.CF_UNICODETEXT, payload)])
                except Exception:
                    _replace(backup)
                    raise
            finally:
                cb.CloseClipboard()
            # Windows can add synthesized text formats on CloseClipboard.
            sequence = cb.GetClipboardSequenceNumber()
            if cb.GetClipboardOwner() != self.handle:
                return False
            self.pending = (sequence, backup)
        except (ValueError, OSError, win32gui.error, TypeError):
            return False
        QTimer.singleShot(600, self.restore)
        if focus() != target.focus or modifiers_down() or not _paste():
            self.restore()
            return False
        return True

    def restore(self, attempt=0):
        if not self.pending:
            return
        sequence, backup = self.pending
        try:
            cb.OpenClipboard(self.handle)
            try:
                # A user Copy made during the paste always wins.
                if cb.GetClipboardSequenceNumber() == sequence:
                    _replace(backup)
                self.pending = None
            finally:
                cb.CloseClipboard()
        except (win32gui.error, OSError):
            if attempt < 15:
                QTimer.singleShot(100, lambda: self.restore(attempt + 1))
            else:
                self.pending = None
