"""Find command-line tools such as FFmpeg when the app was opened from Finder or the Dock.

On macOS an app opened from Finder or the Dock gets launchd's PATH
(``/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin``), not the PATH of the user's shell, so
FFmpeg installed with Homebrew on Apple silicon (``/opt/homebrew/bin``) or with MacPorts
(``/opt/local/bin``) was not found and a cover failed with "FFmpeg is required to read audio
files". The same PATH serves this process's own lookups and every process it starts.
Other systems keep their PATH. The service names the folder where the automatic SheetSage2
setup puts FFmpeg in ``ACEMUSIC_TOOLS``; it is added last, once it exists.
"""

import os
import sys


# Homebrew on Apple silicon, Homebrew on Intel, MacPorts.
MACOS_TOOL_DIRECTORIES = ("/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin")


def tool_path(path=None):
    """``path`` (default: this process's PATH) with the macOS package managers' folders and the service's
    own tools added.

    Only folders that exist and are not already listed are added, after the user's own
    entries, so a tool the user put first on PATH still wins.
    """
    if path is None:
        path = os.environ.get("PATH", "")
    entries = path.split(os.pathsep) if path else []
    folders = [*(MACOS_TOOL_DIRECTORIES if sys.platform == "darwin" else ()), os.environ.get("ACEMUSIC_TOOLS")]
    missing = [folder for folder in folders if folder and folder not in entries and os.path.isdir(folder)]
    return os.pathsep.join([*entries, *missing]) if missing else path
