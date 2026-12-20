"""Read recent dictations over the desktop app's user-only local socket."""

import json
from pathlib import Path
from time import monotonic

from PySide6.QtCore import QCoreApplication, QTimer
from PySide6.QtNetwork import QLocalSocket

SERVER_NAME = "Diktant-desktop-" + Path.home().name


def snapshot(entries, limit):
    return [
        {
            "time": stamp.isoformat(timespec="seconds"),
            "seconds": round(draft.seconds, 2),
            "recording": str(path) if (path := draft.available_recording) else None,
            "recording_issue": draft.recording_issue,
            "original": draft.original,
            "recognition": draft.recognition,
            "recognition_issue": draft.recognition_issue,
            "gigaam": draft.original if draft.recognition == "GigaAM" else None,
            "text": draft.text,
            "paste_sent": not (draft.lost or draft.delivery_issue),
            "issue": "Audio lost" if draft.lost else draft.delivery_issue,
            "polish": draft.fallback_note,
            "editing": draft.edit_summary,
        }
        for stamp, draft in entries[:limit]
    ]


def serve(conn, desktop):
    home = desktop.home
    # Keep the existing four-byte launch request compatible with old launchers.
    conn.setReadBufferSize(32)
    timer = QTimer(conn)
    timer.setSingleShot(True)
    timer.timeout.connect(conn.abort)
    timer.start(3000)

    def receive():
        if conn.peek(4) == b"show":
            conn.read(4)
            home.reveal()
        elif conn.canReadLine():
            command = bytes(conn.readLine()).strip().split()
            if command == [b"status"]:
                data = {
                    "ready": desktop.stage == "idle" and not desktop.paste.pending,
                    "recognition": "Azure MAI 2.5 Clean" if home.azure_resource else "GigaAM",
                    "save_recordings": home.save_recordings.isChecked(),
                }
                conn.write(json.dumps(data).encode("ascii") + b"\n")
            elif len(command) == 2 and command[0] == b"history" and command[1].isdigit():
                limit = int(command[1])
                if 1 <= limit <= 40:
                    data = snapshot(home.entries, limit)
                    conn.write(json.dumps(data, ensure_ascii=False).encode("utf-8") + b"\n")
        else:
            return
        conn.disconnectFromServer()

    conn.disconnected.connect(conn.deleteLater)
    conn.readyRead.connect(receive)
    if conn.bytesAvailable():
        receive()
    elif conn.state() == QLocalSocket.UnconnectedState:
        conn.deleteLater()


def read_history(limit, name=SERVER_NAME):
    return _request(f"history {limit}", name)


def read_status(name=SERVER_NAME):
    return _request("status", name)


def _request(command, name):
    app = QCoreApplication.instance() or QCoreApplication([])
    conn = QLocalSocket(app)
    try:
        conn.connectToServer(name)
        if not conn.waitForConnected(500):
            raise OSError("Open Diktant desktop first.")
        conn.write(f"{command}\n".encode("ascii"))
        conn.flush()
        deadline = monotonic() + 3
        while not conn.canReadLine():
            remaining = int((deadline - monotonic()) * 1000)
            if remaining <= 0 or not conn.waitForReadyRead(remaining):
                if not conn.canReadLine():
                    raise OSError("No reply. Check that Diktant desktop is up to date.")
        return json.loads(bytes(conn.readLine()))
    finally:
        conn.abort()
        conn.deleteLater()
