"""Optional, per-user WAVs for reviewing Windows dictation."""

import os
import re
import wave
from datetime import datetime
from pathlib import Path
from uuid import uuid4

from speech import RATE

LIMIT = 40
_NAME = re.compile(r"Diktant-[0-9]{8}-[0-9]{6}-[0-9]{6}-[a-f0-9]{12}\.wav")


def folder():
    root = Path(os.environ.get("LOCALAPPDATA", ""))
    if not root.is_absolute():
        raise OSError("Local application data unavailable")
    directory = root / "Diktant" / "Recordings"
    directory.mkdir(parents=True, exist_ok=True)
    return directory


def save(pcm):
    directory = folder()
    prefix = datetime.now().strftime("Diktant-%Y%m%d-%H%M%S-%f-")
    temp = directory / f"{prefix}{uuid4().hex[:12]}.tmp"
    stream = temp.open("xb")
    try:
        with stream, wave.open(stream, "wb") as wav:
            wav.setparams((1, 2, RATE, 0, "NONE", "not compressed"))
            wav.writeframes(pcm)
        previous = sorted(
            (p for p in directory.iterdir() if _NAME.fullmatch(p.name) and p.is_file()),
            key=lambda p: (p.stat().st_mtime_ns, p.name),
            reverse=True,
        )
        for old in previous[LIMIT - 1:]:
            old.unlink(missing_ok=True)
        return temp.rename(temp.with_suffix(".wav"))
    except Exception:
        temp.unlink(missing_ok=True)
        raise
