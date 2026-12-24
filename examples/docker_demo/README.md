# Try Pattie in Docker

One program creates a microphone and speaks into it. Another records that microphone, and
the demo checks that it heard the same audio. You need Docker, but no sound card, API key or
meeting.

```bash
docker run --rm ghcr.io/rankjay/pattie-demo
```

The first run downloads about 70 MB. After that, a run takes about 15 seconds and ends
like this:

```
3. Another app records it for 10 seconds...........

4. Your app ends
   Microphones other apps see: (none)

The other app heard exactly what yours played: all 499,200 samples.

This microphone lives inside the container, so apps on your computer won't list it.
```

The code that makes the microphone is [speak.py](speak.py), 14 lines long. The demo prints it
as it runs.

## Use your own audio

Share the folder you're in and name a 16-bit WAV file. What the other app heard is saved
there as `agent-mic.wav`. This works in PowerShell and in Linux and macOS shells:

```bash
docker run --rm -v "${PWD}:/audio" ghcr.io/rankjay/pattie-demo hello.wav
```

Leave out the file name to save the built-in clip. On Linux, the container's user (ID 1000)
must be allowed to write to that folder.

## What it doesn't show

- **A microphone on your own computer.** Zoom or Teams on your Mac or Windows PC won't list
  it, because it lives inside the container. For that you need Linux with PipeWire today.
  The Windows driver isn't signed yet, so it won't load on a normal PC. macOS comes later.
- **Latency.** Nothing here is timed.

## The files

| File | What it does |
| --- | --- |
| `speak.py` | Your app: all the Pattie code |
| `demo.py` | The other app: lists and records the microphone with `pactl` and `parec`, ordinary Linux audio tools, then compares |
| `entrypoint.sh` | Starts PipeWire, which a Linux desktop already runs |
| `clip.wav` | Ten seconds of synthetic speech, made with Kokoro (Apache-2.0) |

To change the code and try it, build the image yourself from the root of this repository:

```bash
docker build -t pattie-demo examples/docker_demo
docker run --rm pattie-demo
```

For an agent that joins a real call from a container, see
[teams-agent](../teams-agent/README.md).
