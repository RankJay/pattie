"""The exceptions: Error and one subclass per SDK error."""

class Error(Exception):
    """Base class of every Pattie error."""

class DriverNotInstalled(Error):
    """The Pattie driver isn't installed."""

class AudioServerUnavailable(Error):
    """Linux: PipeWire isn't running or reachable, or PulseAudio serves audio instead."""

class AccessDenied(Error):
    """This user may not open the driver."""

class NoBackend(Error):
    """Pattie doesn't support this OS, or this version of it, yet."""

class VersionMismatch(Error):
    """The driver is too old or too new."""

class UnsupportedFormat(Error):
    """A rate, encoding or channel count Pattie can't take."""

class BadBufferSize(Error):
    """A Ring size Pattie can't use."""

class BadName(Error):
    """An empty, too long or unprintable Device name."""

class DuplicateName(Error):
    """A Device of this kind already has that name."""

class TooManyDevices(Error):
    """Too many Devices are live."""

class WrongKind(Error):
    """A microphone call on a speaker, or the other way round."""

class AlreadyTaken(Error):
    """The Device's writer or reader is already in use."""

class SystemRefused(Error):
    """The operating system refused to create the audio device."""

class ProtocolError(Error):
    """The driver and this package disagree: a bug."""

class OsError(Error):
    """An operating-system error."""

class AudioLost(Error):
    """Audio was dropped or ran out (strict=True)."""

class DriverRemoved(Error):
    """The driver was removed or is being updated while the Device was live: create it again."""
