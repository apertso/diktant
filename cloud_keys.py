"""Per-provider Windows credentials, with environment variables for terminal use."""

import os

try:
    import pywintypes
    import win32cred
except ImportError:  # Terminal installations can run without pywin32.
    win32cred = None


class CloudError(Exception):
    """Fixed messages only. Never include a key, response or transcript."""


class KeyStore:
    def __init__(self, name):
        self.name = name
        self.variable = name.upper() + "_API_KEY"
        self.target = "Diktant/" + name

    def load(self):
        value = self.saved_key() or self.environment_key()
        if not value:
            raise CloudError(f"{self.name} key missing")
        self.validate(value)
        return value

    def saved_key(self):
        if win32cred is None:
            return ""
        try:
            entry = win32cred.CredRead(self.target, win32cred.CRED_TYPE_GENERIC)
            return entry["CredentialBlob"].decode("utf-16-le")
        except pywintypes.error as exc:
            if exc.winerror == 1168:  # ERROR_NOT_FOUND
                return ""
        except (KeyError, UnicodeError, AttributeError):
            pass
        raise CloudError(f"Can’t read saved {self.name} key")

    def environment_key(self):
        return os.environ.get(self.variable, "").strip()

    def validate(self, value):
        if not value or not value.isascii() or not value.isprintable() or " " in value:
            raise CloudError(f"Enter a valid {self.name} API key")

    def save_key(self, value):
        value = value.strip()
        self.validate(value)
        if win32cred is None:
            raise CloudError("Windows Credential Manager unavailable")
        try:
            win32cred.CredWrite({
                "Type": win32cred.CRED_TYPE_GENERIC,
                "TargetName": self.target,
                "UserName": "Diktant",
                # pywin32 takes a string on write and returns UTF-16 bytes on read.
                "CredentialBlob": value,
                "Persist": win32cred.CRED_PERSIST_LOCAL_MACHINE,
            })
        except pywintypes.error:
            raise CloudError(f"Can’t save {self.name} key") from None

    def remove_key(self):
        if win32cred is None:
            raise CloudError("Windows Credential Manager unavailable")
        try:
            win32cred.CredDelete(self.target, win32cred.CRED_TYPE_GENERIC)
        except pywintypes.error as exc:
            if exc.winerror != 1168:
                raise CloudError(f"Can’t remove {self.name} key") from None
