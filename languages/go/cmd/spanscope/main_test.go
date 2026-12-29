package main

import (
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"
)

func TestMain(m *testing.M) {
	if os.Getenv("SPANSCOPE_TEST_COMMAND") != "" {
		os.Unsetenv("SPANSCOPE_TEST_COMMAND")
		main()
		return
	}
	os.Exit(m.Run())
}

func spanscopeIn(folder string, arguments ...string) (string, error) {
	command := exec.Command(os.Args[0], arguments...)
	command.Dir = folder
	command.Env = append(os.Environ(), "SPANSCOPE_TEST_COMMAND=1")
	output, err := command.CombinedOutput()
	return string(output), err
}

func TestRun(t *testing.T) {
	folder := t.TempDir()
	app := filepath.Join(folder, "app")
	if err := os.CopyFS(app, os.DirFS("testdata/app")); err != nil {
		t.Fatal(err)
	}
	before, _ := os.ReadFile(filepath.Join(app, "go.mod"))
	output, err := spanscopeIn(app, "run", "-o", "a profile.json", ".")
	if err != nil {
		t.Fatalf("%v\n%s", err, output)
	}
	if strings.Contains(output, "without cgo") {
		t.Skip("there is no library")
	}
	if output != "caught boom\nok 499500 3\n" {
		t.Errorf("output %q", output)
	}
	after, _ := os.ReadFile(filepath.Join(app, "go.mod"))
	if string(before) != string(after) {
		t.Error("the go.mod has changed")
	}
	content, err := os.ReadFile(filepath.Join(app, "a profile.json"))
	if err != nil {
		t.Fatal(err)
	}
	var found struct {
		Spans []struct {
			Name, File string
			Line       int
		}
		Chains []struct {
			Path             []int
			Count, Cancelled int
		}
	}
	if err := json.Unmarshal(content, &found); err != nil {
		t.Fatal(err)
	}
	counts := map[string]int{}
	for _, chain := range found.Chains {
		var names []string
		for _, span := range chain.Path {
			names = append(names, found.Spans[span].Name)
		}
		counts[strings.Join(names, " > ")] = chain.Count
	}
	for chain, count := range map[string]int{
		"main.main":                              1,
		"main.main > main.worker.Work":           1,
		"main.main > main.worker.Work > lib.Sum": 1,
		"main.main > main.generic":               2,
		"main.main > main.generic > lib.Sum":     2,
		"main.main > main.argument":              2,
		"main.main > lib.Panics":                 1,
		"main.main > lib.Panics > lib.Sum":       1,
		"main.main > lib.Sum":                    2,
		"main.main > main.worker.Work > lib.Recursive > lib.Recursive > lib.Recursive": 1,
	} {
		if counts[chain] != count {
			t.Errorf("%s: %d calls, not %d", chain, counts[chain], count)
		}
	}
	for _, span := range found.Spans {
		if span.Name == "main.tiny" {
			t.Error("a function that calls nothing is measured")
		}
		if span.Name == "lib.Recursive" && (span.Line != 10 || filepath.Base(span.File) != "lib.go") {
			t.Errorf("%+v", span)
		}
	}
	page := filepath.Join(app, "report")
	if output, err := spanscopeIn(app, "report", "a profile.json", "--output", "report", "--no-open"); err != nil {
		t.Fatalf("%v\n%s", err, output)
	}
	if _, err := os.Stat(filepath.Join(page, "index.html")); err != nil {
		t.Error(err)
	}

	output, err = spanscopeIn(app, "run", "main.go", "7")
	if err == nil || !slices.Contains(strings.Split(output, "\n"), "main.go:44: bye 7") {
		t.Errorf("%v\n%s", err, output)
	}
	if _, err := os.Stat(filepath.Join(app, "spanscope.json")); err != nil {
		t.Error("log.Fatalf left no profile")
	}
}

func TestWrongUse(t *testing.T) {
	for _, arguments := range [][]string{{"nothing"}, {"run"}, {"run", "-x"}, {"run", "."}, {"report", "missing.json"}} {
		if output, err := spanscopeIn(t.TempDir(), arguments...); err == nil || output == "" {
			t.Errorf("%q: %v, %q", arguments, err, output)
		}
	}
}
