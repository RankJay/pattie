"""An AsyncMicrophone.write that gets its turn just as one waiting before it is cancelled."""

import asyncio

from pattie.aio.turns import _Turns


class Log(list[str]):
    """What happened, in order."""

    def start_clean(self) -> None:
        self.append("clean")


def test_a_write_that_overtakes_a_cancelled_one_starts_clean() -> None:
    """A cancelled write says so only once its task runs, and a new one can get in
    before that. Later ones still know their turn: they start clean only when they should."""
    log = Log()

    async def main() -> None:
        turns = _Turns(log.start_clean)

        async def write(name: str) -> None:
            async with turns:
                log.append(name)
                await asyncio.sleep(0)

        async def write_while_one_waiting_is_cancelled(name: str) -> asyncio.Task[None]:
            waiting = asyncio.create_task(write("never"))
            async with turns:
                log.append(name)
                await asyncio.sleep(0)  # the other one starts, and waits for its turn
                waiting.cancel()
            return waiting

        waiting = await write_while_one_waiting_is_cancelled("first")
        assert not waiting.done()
        await write("overtakes")
        assert waiting.cancelled()

        await write("joined")
        waiting = await write_while_one_waiting_is_cancelled("last")
        await asyncio.wait([waiting])

    asyncio.run(main())

    assert log == ["first", "clean", "overtakes", "joined", "last", "clean"]
