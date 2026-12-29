import time
import spanscope


@spanscope.trace(root=True)
def run():
    # Like the class of `concurrent.futures`. `spanscope.patch()` covers that one too.
    with spanscope.ThreadPoolExecutor() as pool:
        return list(pool.map(download, range(3)))


@spanscope.trace
def download(page):
    time.sleep(0.005)
    return page


run()
