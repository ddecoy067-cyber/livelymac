"""Launch at Login, through ServiceManagement.

SMAppService needs a real .app bundle.  When it is not there, the switch in
the page is disabled and the app keeps working.
"""

from __future__ import annotations

from Foundation import NSBundle

try:
    from ServiceManagement import SMAppService
except ImportError:          # older macOS, or a Python without the wrapper
    SMAppService = None


class LoginItem:
    """Asks the system to start this app when the user logs in."""

    @staticmethod
    def is_supported() -> bool:
        return SMAppService is not None and NSBundle.mainBundle().bundleIdentifier() is not None

    @staticmethod
    def is_enabled() -> bool:
        if not LoginItem.is_supported():
            return False
        try:
            return int(SMAppService.mainAppService().status()) == 1
        except Exception:
            return False

    @staticmethod
    def set(enabled: bool) -> bool:
        if not LoginItem.is_supported():
            return False
        try:
            service = SMAppService.mainAppService()
            if enabled:
                result, error = service.registerAndReturnError_(None)
            else:
                result, error = service.unregisterAndReturnError_(None)
            return bool(result) and error is None
        except Exception:
            return False
