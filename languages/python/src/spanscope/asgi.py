"""Makes each request of an ASGI application, such as Starlette or FastAPI, a run.

app = SpanscopeMiddleware(app)
"""

from __future__ import annotations

from collections.abc import Awaitable, Callable
from typing import Any

import spanscope

Message = Any
Scope = Any
Application = Callable[
    [Scope, Callable[[], Awaitable[Message]], Callable[[Message], Awaitable[None]]],
    Awaitable[None],
]


class SpanscopeMiddleware:
    """Records requests with the attributes `method` and `path`, and the status as outcome.

    `route` gets the scope and returns the text for `path`: give one that replaces
    numbers and names, because every different text is kept.
    """

    def __init__(
        self,
        app: Application,
        *,
        name: str = "request",
        route: Callable[[Scope], str] | None = None,
    ) -> None:
        self.app = app
        self.route = route
        self._handle = spanscope.trace(root=True, name=name)(self._request)

    async def __call__(self, scope: Scope, receive: Any, send: Any) -> None:
        if scope["type"] == "http":
            await self._handle(scope, receive, send)
        else:
            await self.app(scope, receive, send)

    async def _request(self, scope: Scope, receive: Any, send: Any) -> None:
        async def observed(message: Message) -> None:
            if message["type"] == "http.response.start":
                spanscope.outcome(message["status"])
            await send(message)

        spanscope.attribute("method", scope["method"])
        try:
            await self.app(scope, receive, observed)
        finally:
            # The router of the application adds the route while it handles the request.
            if self.route is not None:
                path = self.route(scope)
            else:
                path = getattr(scope.get("route"), "path", None) or scope["path"]
            spanscope.attribute("path", path)
