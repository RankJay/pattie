"""Joins a Teams meeting as a guest in Chromium, the way a person without an account does.

It goes through the same steps a person would: "Continue on this browser", a name, "Join
now", then the lobby until the organizer admits it. It never tries to get past a lobby,
a sign-in or verification prompt, or a tenant that blocks detected bots: those end the
run. Teams' web UI changes, so every selector here is a best guess with a fallback, and
a screenshot is kept for /screenshot when something doesn't match.
"""

import asyncio
import enum
import json
import re
from collections.abc import Callable
from urllib.parse import urlparse

from loguru import logger
from playwright.async_api import Browser, Locator, Page, async_playwright
from playwright.async_api import TimeoutError as PlaywrightTimeout

from .config import TEAMS_HOSTS, Config


class State(enum.StrEnum):
    STARTING = "starting"
    PREJOIN = "prejoin"
    LOBBY = "lobby"
    IN_MEETING = "in_meeting"
    LEFT = "left"
    ENDED = "ended"
    FAILED = "failed"


FINISHED = frozenset({State.LEFT, State.ENDED, State.FAILED})  # nothing follows these


I = re.IGNORECASE  # noqa: E741 - short, used in every pattern below
CONTINUE_IN_BROWSER = re.compile(r"continue on this browser|join on the web", I)
JOIN_NOW = re.compile(r"^join now$|^join$", I)
LEAVE = re.compile(r"^(leave|hang up)", I)
CHAT = re.compile(r"^chat", I)
MESSAGE_BOX = re.compile(r"type a message|type a new message", I)
LOBBY_TEXT = re.compile(r"let you in (soon|shortly)|know you're waiting|waiting in the lobby", I)
REFUSED_TEXT = re.compile(
    r"denied access|you've been removed|meeting has ended|sign in to join|"
    r"enter your email|can't join this meeting|cannot join this meeting",
    I,
)

SIGN_IN_HOSTS = ("login.microsoftonline.com", "login.live.com", "login.microsoft.com")

NOTICE = (
    "Hi, I'm {name}. I'm an AI voice agent, joined as a guest from a demo of Pattie "
    "(github.com/RankJay/pattie). I hear the call and answer out loud when someone says "
    "my name. I don't record audio. Ask me to leave, or remove me, at any time."
)


class JoinRefusedError(Exception):
    """Teams didn't let the agent in. The run ends; nothing tries to get around it."""


class TeamsGuest:
    def __init__(self, config: Config, on_state: Callable[[State, str], None]) -> None:
        self._config = config
        self._on_state = on_state
        self.state = State.STARTING
        self.page: Page | None = None
        self._browser: Browser | None = None

    def _set(self, state: State, detail: str = "") -> None:
        # The first finish sticks. A leave() that lands while the join is under way
        # (SIGTERM, POST /leave) would otherwise be overwritten by PREJOIN or IN_MEETING,
        # and the agent would go into the meeting it was told to leave.
        if self.state in FINISHED:
            logger.info(f"teams: not moving to {state}; already {self.state}")
            return
        self.state = state
        logger.info(f"teams: {state} {detail}".rstrip())
        self._on_state(state, detail)

    async def run(self) -> None:
        """Join, wait to be admitted, then stay until the meeting ends or `leave()`."""
        async with async_playwright() as pw:
            # Headful under Xvfb: the browser behaves as on a desktop, and records from
            # the default PipeWire source, which `defaults.make_default` set to Agent Mic.
            self._browser = await pw.chromium.launch(
                headless=False,
                args=["--autoplay-policy=no-user-gesture-required", "--disable-dev-shm-usage"],
            )
            context = await self._browser.new_context(viewport={"width": 1280, "height": 720})
            # Every host a link may land on, or be redirected to: without the grant, the
            # page can't record from Agent Mic and the agent joins silent.
            for host in TEAMS_HOSTS:
                await context.grant_permissions(["microphone", "camera"], origin=f"https://{host}")
            await context.add_init_script(
                CAMERA_SCRIPT.replace("__LABEL__", _js_string(self._config.bot_name))
            )
            self.page = await context.new_page()
            try:
                await self._join(self.page)
                await self._wait_for_admission(self.page)
                if self.state != State.IN_MEETING:
                    return
                await self._post_notice(self.page)
                await self._stay(self.page)
            except JoinRefusedError as refused:
                self._set(State.FAILED, str(refused))
            except PlaywrightTimeout as error:
                self._set(State.FAILED, f"timed out: {error.message.splitlines()[0]}")
            finally:
                await self._browser.close()

    async def _join(self, page: Page) -> None:
        await page.goto(self._config.teams_url, wait_until="domcontentloaded")
        # The launcher page offers the desktop app first.
        if await _visible(page.get_by_role("button", name=CONTINUE_IN_BROWSER), 20):
            await page.get_by_role("button", name=CONTINUE_IN_BROWSER).first.click()

        # Wait for the guest name box. A sign-in page instead means this meeting doesn't
        # take anonymous guests (or the link is wrong): the agent stops there.
        name_box = page.get_by_placeholder(re.compile("name", I))
        deadline = asyncio.get_running_loop().time() + 60
        while not await _visible(name_box, 1):
            if self.state in FINISHED:  # left while the page loaded
                return
            host = urlparse(page.url).hostname or ""
            if host.endswith(SIGN_IN_HOSTS):
                raise JoinRefusedError("Teams asked for a sign-in; guests can't join this link")
            if asyncio.get_running_loop().time() > deadline:
                raise JoinRefusedError("no guest name box on the pre-join page")
        if self.state in FINISHED:  # don't click Join for an agent told to leave
            return
        self._set(State.PREJOIN)
        await name_box.first.fill(self._config.bot_name)
        await page.get_by_role("button", name=JOIN_NOW).first.click()

    async def _wait_for_admission(self, page: Page) -> None:
        deadline = asyncio.get_running_loop().time() + self._config.lobby_timeout_s
        while asyncio.get_running_loop().time() < deadline:
            if self.state in FINISHED:  # stopped while waiting
                return
            if await _visible(_leave_button(page), 0):
                self._set(State.IN_MEETING)
                return
            if await _visible(page.get_by_text(REFUSED_TEXT), 0):
                text = await page.get_by_text(REFUSED_TEXT).first.inner_text()
                raise JoinRefusedError(f"Teams said: {text.strip()[:160]}")
            if self.state != State.LOBBY and await _visible(page.get_by_text(LOBBY_TEXT), 0):
                self._set(State.LOBBY, "waiting for the organizer to admit the agent")
            await asyncio.sleep(1)
        raise JoinRefusedError("nobody admitted the agent before LOBBY_TIMEOUT_S")

    async def _post_notice(self, page: Page) -> None:
        """Tells everyone in the meeting chat what joined. Best effort: guests may have no chat."""
        try:
            await page.get_by_role("button", name=CHAT).first.click(timeout=10_000)
            box = page.get_by_role("textbox", name=MESSAGE_BOX).first
            await box.click(timeout=10_000)
            await box.fill(NOTICE.format(name=self._config.bot_name))
            await box.press("Enter")
            logger.info("teams: posted the notice in the meeting chat")
        except PlaywrightTimeout:
            logger.warning("teams: couldn't post the chat notice; the spoken greeting still plays")

    async def _stay(self, page: Page) -> None:
        missing_since: float | None = None
        loop = asyncio.get_running_loop()
        end = loop.time() + self._config.max_meeting_s
        while loop.time() < end and self.state == State.IN_MEETING:
            if await _visible(_leave_button(page), 0):
                missing_since = None
            else:
                missing_since = missing_since or loop.time()
                # No Leave button for a while: removed, or the meeting ended.
                if loop.time() - missing_since > 10:
                    self._set(State.ENDED, "the meeting ended or the agent was removed")
                    return
            await asyncio.sleep(2)
        if self.state == State.IN_MEETING:
            await self.leave("MAX_MEETING_S reached")

    async def leave(self, why: str) -> None:
        """Hangs up like a participant would, so the room sees the agent leave."""
        if self.state in FINISHED:
            return
        page = self.page
        if page and self.state == State.IN_MEETING:
            try:
                await _leave_button(page).first.click(timeout=5_000)
            except PlaywrightTimeout:
                logger.warning("teams: Leave button not found; closing the browser instead")
        self._set(State.LEFT, why)

    async def screenshot(self) -> bytes | None:
        return await self.page.screenshot(type="png") if self.page else None


# The container has no camera, and Teams asks for audio and video in one getUserMedia
# call, which then fails as a whole: Teams reports "no audio or video" even though the
# microphone works. So the page gets one drawn camera, a card naming the agent, and
# audio still comes only from the real default microphone, Agent Mic, with the
# browser's voice processing off.
CAMERA_SCRIPT = """
(() => {
  const md = navigator.mediaDevices;
  if (!md || md.__pattieCamera) return;
  md.__pattieCamera = true;
  const LABEL = __LABEL__;
  const realGUM = md.getUserMedia.bind(md);
  const realEnum = md.enumerateDevices.bind(md);
  let track = null;
  function cameraTrack() {
    if (track && track.readyState === "live") return track.clone();
    const canvas = document.createElement("canvas");
    canvas.width = 640; canvas.height = 360;
    const g = canvas.getContext("2d");
    const draw = () => {
      g.fillStyle = "#1c120c"; g.fillRect(0, 0, 640, 360);
      g.fillStyle = "#e9a64e"; g.font = "600 44px sans-serif"; g.textAlign = "center";
      g.fillText(LABEL, 320, 170);
      g.fillStyle = "#c9b394"; g.font = "24px sans-serif";
      g.fillText("an AI voice agent \\u00b7 say its name to ask", 320, 220);
    };
    draw();
    setInterval(draw, 1000);
    track = canvas.captureStream(5).getVideoTracks()[0];
    return track.clone();
  }
  md.enumerateDevices = async () => {
    const devices = await realEnum();
    if (devices.some((d) => d.kind === "videoinput")) return devices;
    const camera = { deviceId: "pattie-camera", groupId: "pattie", kind: "videoinput",
                     label: "Agent Camera", toJSON() { return this; } };
    return [...devices, camera];
  };
  // The "microphone" is synthesized speech, already clean and level. Echo
  // cancellation, noise suppression and automatic gain are made for a person in a
  // room, and on a synthetic voice they mostly turn it down or chop it.
  const plainAudio = (audio) => ({
    ...(typeof audio === "object" ? audio : {}),
    echoCancellation: false, noiseSuppression: false, autoGainControl: false,
  });
  md.getUserMedia = async (constraints) => {
    if (!constraints) return realGUM(constraints);
    if (!constraints.video) {
      return realGUM(constraints.audio ? { audio: plainAudio(constraints.audio) } : constraints);
    }
    const tracks = [];
    if (constraints.audio) {
      const audio = await realGUM({ audio: plainAudio(constraints.audio) });
      tracks.push(...audio.getAudioTracks());
    }
    tracks.push(cameraTrack());
    return new MediaStream(tracks);
  };
})();
"""


def _js_string(text: str) -> str:
    return json.dumps(text)


def _leave_button(page: Page) -> Locator:
    """Teams' hang-up button, found any of the ways its markup has named it."""
    return page.get_by_role("button", name=LEAVE).or_(
        page.locator(
            "#hangup-button, [data-tid='hangup-main-btn'], [data-tid='call-hangup'], "
            "button[aria-label^='Leave' i], button[aria-label^='Hang up' i]"
        )
    )


async def _visible(locator: Locator, timeout_s: float) -> bool:
    """Whether `locator` is visible, waiting up to `timeout_s` (0: right now, no wait).

    A zero wait asks directly. `wait_for` with a near-zero timeout expires before its
    first check reaches the page, so it reported "not visible" for everything.
    """
    if timeout_s <= 0:
        try:
            return await locator.first.is_visible()
        except PlaywrightTimeout:
            return False
    try:
        await locator.first.wait_for(state="visible", timeout=timeout_s * 1000)
        return True
    except PlaywrightTimeout:
        return False
