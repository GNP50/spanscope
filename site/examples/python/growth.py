import spanscope


@spanscope.trace(root=True)
def run():
    for size in (50, 100, 200, 400, 800):
        for _ in range(3):
            unique(list(range(size)))


@spanscope.trace(size=lambda items: len(items))
def unique(items):
    seen = []
    for item in items:
        if item not in seen:
            seen.append(item)
    return seen


run()
