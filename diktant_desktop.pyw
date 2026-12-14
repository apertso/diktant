"""Launch Diktant for Windows without opening a terminal."""

import ctypes
import sys
from pathlib import Path


def main():
    from PySide6.QtNetwork import QLocalServer, QLocalSocket
    from PySide6.QtWidgets import QApplication

    from desktop.art import logo
    from desktop.home import apply_style

    ctypes.windll.shell32.SetCurrentProcessExplicitAppUserModelID("Diktant.Desktop")
    app = QApplication(sys.argv)
    app.setApplicationName("Diktant")
    app.setQuitOnLastWindowClosed(False)
    apply_style(app)
    app.setWindowIcon(logo())

    server = QLocalServer()
    server.setSocketOptions(QLocalServer.UserAccessOption)
    name = "Diktant-desktop-" + Path.home().name
    start_in_tray = "--tray" in sys.argv
    client = QLocalSocket()
    client.connectToServer(name)
    if client.waitForConnected(250):
        if not start_in_tray:
            client.write(b"show")
            client.waitForBytesWritten(250)
        client.disconnectFromServer()
        return 0
    if not server.listen(name):
        raise RuntimeError("Cannot create desktop instance")

    from desktop.app import Desktop

    desktop = Desktop(start_in_tray=start_in_tray)

    def handle_launch():
        conn = server.nextPendingConnection()
        if not conn:
            return

        def receive():
            if conn.readAll() == b"show":
                desktop.home.reveal()
            conn.close()

        conn.disconnected.connect(conn.deleteLater)
        conn.readyRead.connect(receive)
        if conn.bytesAvailable():
            receive()
        elif conn.state() == QLocalSocket.UnconnectedState:
            conn.deleteLater()

    server.newConnection.connect(handle_launch)
    while server.hasPendingConnections():
        handle_launch()
    app.aboutToQuit.connect(desktop.close)
    return app.exec()


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception as error:
        if sys.stderr is not None:
            raise
        ctypes.windll.user32.MessageBoxW(None, f"Diktant couldn't open.\n\n{error}", "Diktant", 16)
