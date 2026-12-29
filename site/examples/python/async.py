import asyncio
import spanscope


@spanscope.trace(root=True)
async def run():
    await spanscope.gather(download(1), download(2))


# Its active time leaves out the time it waits.
@spanscope.trace
async def download(page):
    await asyncio.sleep(0.01)
    return page


asyncio.run(run())
