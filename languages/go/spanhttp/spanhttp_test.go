package spanhttp_test

import (
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"sync"
	"testing"

	spanscope "github.com/GNP50/spanscope/languages/go"
	"github.com/GNP50/spanscope/languages/go/spanhttp"
)

func TestRequests(t *testing.T) {
	file := filepath.Join(t.TempDir(), "profile.json")
	if err := spanscope.Init(spanscope.Output(file)); err != nil {
		t.Skip(err)
	}
	mux := http.NewServeMux()
	mux.HandleFunc("GET /orders/{id}", func(w http.ResponseWriter, r *http.Request) {
		_, span := spanscope.Start(r.Context(), "load")
		defer span.End()
		fmt.Fprint(w, r.PathValue("id"))
	})
	mux.HandleFunc("/broken", func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusTeapot)
		w.(http.Flusher).Flush()
	})
	mux.HandleFunc("/upgrade", func(w http.ResponseWriter, _ *http.Request) {
		connection, _, err := w.(http.Hijacker).Hijack()
		if err != nil {
			t.Error(err)
			return
		}
		fmt.Fprint(connection, "HTTP/1.1 204 No Content\r\n\r\n")
		connection.Close()
	})
	measured := spanhttp.Handler(mux)
	var open sync.WaitGroup
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		open.Add(1)
		defer open.Done()
		measured.ServeHTTP(w, r)
	}))
	for path, want := range map[string]string{"/orders/7": "7", "/orders/8": "8", "/broken": "", "/upgrade": ""} {
		answer, err := http.Get(server.URL + path)
		if err != nil {
			t.Fatal(err)
		}
		content, _ := io.ReadAll(answer.Body)
		answer.Body.Close()
		if string(content) != want {
			t.Errorf("%s: %q", path, content)
		}
	}
	server.Close()
	// Close does not wait for the handler that took over its connection.
	open.Wait()
	if _, err := spanscope.Flush(); err != nil {
		t.Fatal(err)
	}
	content, err := os.ReadFile(file)
	if err != nil {
		t.Fatal(err)
	}
	var found struct {
		Roots []struct {
			Outcome    string
			Attributes map[string]string
		}
	}
	if err := json.Unmarshal(content, &found); err != nil {
		t.Fatal(err)
	}
	var runs []string
	for _, root := range found.Roots {
		runs = append(runs, root.Attributes["method"]+" "+root.Attributes["path"]+" "+root.Outcome)
	}
	slices.Sort(runs)
	want := []string{"GET /broken 418", "GET /orders/{id} 200", "GET /orders/{id} 200", "GET /upgrade 200"}
	if !slices.Equal(runs, want) {
		t.Errorf("runs %q", runs)
	}
}
