"""The other app: finds the microphone speak.py creates, records it, and compares the audio."""

import json
import subprocess
import sys
import time
import wave
from collections.abc import Callable
from pathlib import Path

NAME = "Agent Mic"
APP = Path(__file__).with_name("speak.py")
CLIP = Path(__file__).with_name("clip.wav")
SHARED = Path("/audio")  # the reader's folder, when they share one with `-v`
RECORDING = Path("/tmp/recorded.raw")
RATE = 48_000


class DemoError(Exception):
    """The demo did not work, and why."""


def microphones() -> dict[str, str]:
    """The microphones `pactl` lists, as {what people see: its internal name}."""
    command = ["pactl", "--format=json", "list", "sources"]
    listing = subprocess.run(command, capture_output=True, check=True, timeout=10)
    return {
        source["description"]: source["name"]
        for source in json.loads(listing.stdout)
        # A monitor is a speaker's output, which apps don't offer as a microphone.
        if not source["name"].endswith(".monitor")
    }


def wait_for(condition: Callable[[], bool], otherwise: str) -> None:
    """Waits up to 5 s for `condition`, then raises DemoError(`otherwise`)."""
    deadline = time.monotonic() + 5
    while not condition():
        if time.monotonic() > deadline:
            raise DemoError(otherwise)
        time.sleep(0.05)


def show_microphones() -> None:
    print(f"   Microphones other apps see: {', '.join(microphones()) or '(none)'}\n")


def record_until_done(app: subprocess.Popen[bytes], seconds: float) -> bytes:
    """What `parec`, an ordinary Linux recorder, hears from the microphone until `app` ends."""
    command = ["parec", f"--device={microphones()[NAME]}", "--format=s16le", f"--rate={RATE}"]
    with RECORDING.open("wb") as file:
        recorder = subprocess.Popen([*command, "--channels=1", "--latency-msec=50"], stdout=file)
    try:
        wait_for(lambda: RECORDING.stat().st_size > 0, "The recorder heard nothing at all.")
        deadline = time.monotonic() + seconds + 10
        while app.poll() is None:
            if time.monotonic() > deadline:
                raise DemoError("The app is still speaking long after the clip should have ended.")
            time.sleep(1)
            print(".", end="", flush=True)
        print("\n")
    finally:
        recorder.terminate()
        recorder.wait(timeout=5)
    if app.returncode:
        raise DemoError("The app stopped with the error above.")
    return RECORDING.read_bytes()


def save(recorded: bytes) -> None:
    """Saves the recording in the shared folder, if there is one."""
    if not SHARED.is_dir():
        return
    try:
        with wave.open(str(SHARED / "agent-mic.wav"), "wb") as file:
            file.setparams((1, 2, RATE, 0, "NONE", ""))
            file.writeframes(recorded)
        print("Saved what it heard as agent-mic.wav.")
    except OSError as error:
        print(f"Could not save agent-mic.wav: {error}")


def run(clip: Path) -> None:
    with wave.open(str(clip)) as file:
        if file.getsampwidth() != 2:
            raise wave.Error("not 16-bit")
        audio, seconds = (
            file.readframes(file.getnframes()),
            file.getnframes() / file.getframerate(),
        )
        # Audio in any other format is converted on the way, so its samples change.
        comparable = (file.getframerate(), file.getnchannels()) == (RATE, 1)

    print("1. Before")
    show_microphones()

    print("2. Your app runs this:\n")
    code = APP.read_text().split('"""', 2)[2].strip()
    print("\n".join(f"   | {line}" for line in code.splitlines()) + "\n")
    app = subprocess.Popen([sys.executable, str(APP), str(clip)])
    try:
        wait_for(lambda: NAME in microphones(), f'"{NAME}" never appeared.')
        show_microphones()
        print(f"3. Another app records it for {seconds:.0f} seconds", end="", flush=True)
        recorded = record_until_done(app, seconds)
    finally:
        app.kill()
        app.wait()

    print("4. Your app ends")
    wait_for(lambda: NAME not in microphones(), f'"{NAME}" is still there.')
    show_microphones()

    save(recorded)
    if not comparable:
        print("Your file was converted to 48 kHz mono on the way, so listen to compare them.")
    elif audio in recorded:
        print(f"The other app heard exactly what yours played: all {len(audio) // 2:,} samples.")
    else:
        raise DemoError("The other app heard something different from what yours played.")


def main() -> int:
    clip = SHARED / sys.argv[1] if len(sys.argv) > 1 else CLIP
    try:
        run(clip)
    except FileNotFoundError:
        print(f"There is no {clip.name} in the folder you shared.")
        return 2
    except wave.Error, EOFError:
        print(f"Can't play {clip.name}: it isn't a 16-bit WAV file.")
        return 2
    except DemoError as error:
        print(f"\nFAILED: {error}")
        return 1
    print("""
This microphone lives inside the container, so apps on your computer won't list it.
To use Pattie for real today: Linux with PipeWire and Python 3.14+, pip install pattie
Windows is waiting on a signed driver, and macOS comes later.
https://github.com/RankJay/pattie""")
    return 0


if __name__ == "__main__":
    sys.exit(main())
