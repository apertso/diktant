"""Manage this installation's shortcut in the current user's Windows Startup folder."""

from pathlib import Path

import pythoncom
from win32com.shell import shell, shellcon

ROOT = Path(__file__).resolve().parents[1]
PYTHONW = ROOT / ".venv" / "Scripts" / "pythonw.exe"
ENTRY = ROOT / "diktant_desktop.pyw"
ARGUMENTS = f'"{ENTRY}" --tray'


def shortcut_path():
    folder = shell.SHGetFolderPath(0, shellcon.CSIDL_STARTUP, 0, 0)
    return Path(folder) / "Diktant.lnk"


def _link():
    return pythoncom.CoCreateInstance(
        shell.CLSID_ShellLink, None, pythoncom.CLSCTX_INPROC_SERVER, shell.IID_IShellLink
    )


def enabled():
    """Read the actual shortcut so external removal is respected."""
    try:
        path = shortcut_path()
        if not path.exists():
            return False
        link = _link()
        link.QueryInterface(pythoncom.IID_IPersistFile).Load(str(path))
        target, _ = link.GetPath(0)
        if Path(target) != PYTHONW or link.GetArguments() != ARGUMENTS:
            raise FileExistsError("Another shortcut already uses Diktant.lnk in Startup.")
        return True
    except pythoncom.com_error as error:
        raise OSError("Could not read the Windows startup shortcut.") from error


def set_enabled(start):
    if start == enabled():
        return
    try:
        path = shortcut_path()
        if not start:
            path.unlink()
            return
        if not PYTHONW.is_file() or not ENTRY.is_file():
            raise FileNotFoundError("Diktant's launcher is missing.")
        link = _link()
        link.SetPath(str(PYTHONW))
        link.SetArguments(ARGUMENTS)
        link.SetWorkingDirectory(str(ROOT))
        link.SetIconLocation(str(ROOT / "desktop" / "diktant.ico"), 0)
        link.SetDescription("Start Diktant in the system tray")
        link.QueryInterface(pythoncom.IID_IPersistFile).Save(str(path), True)
    except pythoncom.com_error as error:
        raise OSError("Could not change the Windows startup shortcut.") from error
