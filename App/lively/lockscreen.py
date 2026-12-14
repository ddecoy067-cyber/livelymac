"""The lock screen shows the selected screen saver, so this installs ours.

macOS gives an app no way to draw on the lock screen.  The saver bundle is
written in Objective-C, because the system loads it into its own process.
"""

from __future__ import annotations

import os
import plistlib
import shutil
import subprocess

SAVER_NAME = "LiveMac.saver"
SAVER_ID = "com.livelymac.saver"


def saver_folder() -> str:
    return os.path.join(
        os.path.expanduser("~"), "Library", "Screen Savers", SAVER_NAME
    )


def is_installed() -> bool:
    """True only for our own saver, not for a bundle with the same name.

    The plist is small, so it is read each time.  A time stamp would let a
    replaced saver look like ours.
    """
    folder = saver_folder()
    return os.path.isdir(folder) and _identifier(folder) == SAVER_ID


def _identifier(folder: str) -> str | None:
    """The bundle identifier of a .saver, or None when it cannot be read."""
    try:
        with open(os.path.join(folder, "Contents", "Info.plist"), "rb") as handle:
            return plistlib.load(handle).get("CFBundleIdentifier")
    except (OSError, ValueError, plistlib.InvalidFileException):
        return None


def bundled_saver() -> str | None:
    """The saver inside this app, and only when the identifier is ours."""
    resources = os.environ.get("LIVEMAC_RESOURCES") or os.environ.get("LIVELY_RESOURCES")
    if not resources:
        return None
    candidate = os.path.join(resources, SAVER_NAME)
    if os.path.isdir(candidate) and _identifier(candidate) == SAVER_ID:
        return candidate
    return None


def _copy_library(saver: str, support_dir: str) -> None:
    source = os.path.join(support_dir, "library.json")
    target = os.path.join(saver, "Contents", "Resources", "library.json")
    if not os.path.exists(source):
        return
    os.makedirs(os.path.dirname(target), exist_ok=True)
    shutil.copy2(source, target)


def _sign(saver: str) -> None:
    """A changed bundle needs a new signature, or macOS may refuse to load it."""
    try:
        subprocess.run(
            ["/usr/bin/codesign", "--force", "--deep", "--sign", "-", saver],
            check=False,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=60,
        )
    except (OSError, subprocess.SubprocessError):
        pass


def install(support_dir: str) -> str | None:
    """Copy the saver into place.  Returns an error text, or None."""
    source = bundled_saver()
    if not source:
        return "The screen saver is not inside this app. Run Scripts/build.sh again."

    target = saver_folder()
    # Copy next to the target first.  A copy that fails leaves no half saver
    # behind, so the next try is not refused.
    temp = target + ".tmp"
    try:
        os.makedirs(os.path.dirname(target), exist_ok=True)
        if os.path.islink(target):
            return "A different screen saver already uses this name."
        if os.path.exists(target):
            identifier = _identifier(target)
            # Remove only our own saver, never another app's.  A folder with
            # no readable bundle is a broken leftover, so a new copy replaces
            # it.  A plain file is not ours either.
            if identifier is not None and identifier != SAVER_ID:
                return "A different screen saver already uses this name."
            if identifier is None and not os.path.isdir(target):
                return "A different screen saver already uses this name."
        shutil.rmtree(temp, ignore_errors=True)
        shutil.copytree(source, temp, symlinks=True)
        if os.path.exists(target):
            shutil.rmtree(target)
        os.replace(temp, target)
    except OSError as error:
        shutil.rmtree(temp, ignore_errors=True)
        return f"Could not copy the saver: {error}"

    try:
        _copy_library(target, support_dir)
    except OSError:
        pass          # the saver also reads the library from Application Support
    _sign(target)
    return None
