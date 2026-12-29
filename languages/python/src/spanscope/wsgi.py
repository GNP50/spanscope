"""Makes each request of a WSGI application, such as Flask or Django, a run.

app.wsgi_app = SpanscopeMiddleware(app.wsgi_app)
"""

from __future__ import annotations

from collections.abc import Callable, Iterable
from typing import Any

import spanscope

Environment = Any
Application = Callable[[Environment, Callable[..., Any]], Iterable[bytes]]


class SpanscopeMiddleware:
    """Records requests with the attributes `method` and `path`, and the status as outcome.

    A run ends when the application returns; the time in which the server fetches the
    parts of a streamed answer is not part of it. `route` gets the environment and
    returns the text for `path`: give one that replaces numbers and names.
    """

    def __init__(
        self,
        app: Application,
        *,
        name: str = "request",
        route: Callable[[Environment], str] | None = None,
    ) -> None:
        self.app = app
        self.route = route
        self._handle = spanscope.trace(root=True, name=name)(self._request)

    def __call__(self, environ: Environment, start_response: Callable[..., Any]) -> Any:
        return self._handle(environ, start_response)

    def _request(self, environ: Environment, start_response: Callable[..., Any]) -> Any:
        def observed(status: str, *rest: Any) -> Any:
            spanscope.outcome(status.split(" ", 1)[0])
            return start_response(status, *rest)

        spanscope.attribute("method", environ.get("REQUEST_METHOD", ""))
        path = self.route(environ) if self.route else environ.get("PATH_INFO", "")
        spanscope.attribute("path", path)
        return self.app(environ, observed)
