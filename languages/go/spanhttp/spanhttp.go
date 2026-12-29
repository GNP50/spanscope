// Package spanhttp makes each request of a server a run.
//
//	http.ListenAndServe(":8080", spanhttp.Handler(mux))
package spanhttp

import (
	"bufio"
	"net"
	"net/http"
	"strconv"
	"strings"

	spanscope "github.com/GNP50/spanscope/languages/go"
)

// Handler measures the requests that `next` answers. A run is called "request". It has the
// attributes "method" and "path" and the status as outcome. The path is the pattern that
// matched in an http.ServeMux, so that similar requests are compared, or else the path of the
// address.
func Handler(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		ctx, span := spanscope.Start(r.Context(), "request", spanscope.Root())
		if span == nil {
			next.ServeHTTP(w, r)
			return
		}
		defer span.End()
		r = r.WithContext(ctx)
		answer := &response{ResponseWriter: w}
		defer func() {
			path := strings.TrimPrefix(r.Pattern, r.Method+" ")
			if path == "" {
				path = r.URL.Path
			}
			span.Attribute("method", r.Method)
			span.Attribute("path", path)
			if answer.status == 0 {
				answer.status = http.StatusOK
			}
			span.Outcome(strconv.Itoa(answer.status))
		}()
		next.ServeHTTP(answer, r)
	})
}

// response remembers the status.
type response struct {
	http.ResponseWriter
	status int
}

func (r *response) WriteHeader(status int) {
	// The ones below 200 come before the real one.
	if r.status == 0 && (status >= 200 || status == http.StatusSwitchingProtocols) {
		r.status = status
	}
	r.ResponseWriter.WriteHeader(status)
}

func (r *response) Write(content []byte) (int, error) {
	if r.status == 0 {
		r.status = http.StatusOK
	}
	return r.ResponseWriter.Write(content)
}

// Flush is for code that asks for an http.Flusher instead of an http.ResponseController.
func (r *response) Flush() { _ = http.NewResponseController(r.ResponseWriter).Flush() }

// Hijack is for code that asks for an http.Hijacker, such as a library for WebSockets.
func (r *response) Hijack() (net.Conn, *bufio.ReadWriter, error) {
	return http.NewResponseController(r.ResponseWriter).Hijack()
}

// Unwrap lets an http.ResponseController find the rest.
func (r *response) Unwrap() http.ResponseWriter { return r.ResponseWriter }
