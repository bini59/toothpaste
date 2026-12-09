"""Process-wide paths, Docker mode detection, and launchd PATH bootstrap."""
from __future__ import annotations

import os
from pathlib import Path

ROOT: Path = Path(__file__).resolve().parent.parent
DATA: Path = ROOT / "data"
DB_PATH: Path = Path(os.environ.get("TP_DB", DATA / "tp.db"))
CONFIG: Path = ROOT / "config"
DOCKER_OFF: str = "Docker 모드에서는 쓰지 않아요"


def docker() -> bool:
    """Docker mode (TP-164): the image sets TP_MODE=docker. Every visitor logs in (lan.py), host install steps are off."""
    return os.environ.get("TP_MODE") == "docker"


# launchd (tick, dashboard) starts with a thin PATH.
os.environ["PATH"] = ":".join(
    ["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin", os.environ.get("PATH", "")]
)
