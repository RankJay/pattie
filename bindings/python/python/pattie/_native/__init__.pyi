"""Types for the native module. The code is in ``bindings/python/src/``."""

from collections.abc import Buffer

from .clock_point import *
from .converter import *
from .errors import *
from .format import *
from .live import *
from .microphone import *
from .playout import *
from .speaker import *
from .stable_id import *
from .stats import *
from .testing import *

def _audio_bytes(data: Buffer) -> bytes: ...
