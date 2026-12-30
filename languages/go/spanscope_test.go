package spanscope_test

import (
	"context"
	"encoding/json"
	"errors"
	"iter"
	"math"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"

	spanscope "github.com/GNP50/spanscope/languages/go"
	"github.com/GNP50/spanscope/languages/go/internal/clock"
)

// The engine collects once in a process, so every test plays its program in a process of its
// own: this one again, with the name of the program in the environment.
var programs = map[string]func(ctx context.Context) error{}

func TestMain(m *testing.M) {
	if name := os.Getenv("SPANSCOPE_TEST_PROGRAM"); name != "" {
		if err := programs[name](context.Background()); err != nil {
			panic(err)
		}
		if os.Getenv("SPANSCOPE_TEST_NO_FLUSH") == "" {
			if _, err := spanscope.Flush(); err != nil {
				panic(err)
			}
		}
		return
	}
	os.Exit(m.Run())
}

type profile struct {
	Spans []struct {
		Name string
		File string
		Line int
	}
	Chains []struct {
		Path      []int
		Count     int
		SelfNs    int `json:"self_ns"`
		TotalNs   int `json:"total_ns"`
		Cancelled int
		PollCount int `json:"poll_count"`
	}
	Roots []struct {
		Outcome    *string
		Metrics    map[string]float64
		Attributes map[string]string
		Execution  struct{ Status string }
	}
	Capture struct {
		Dropped int `json:"dropped_records"`
	}
	Memo struct {
		Functions []map[string]any
	}
}

// chain returns the names of a chain, as in "run > load".
func (p *profile) chain(at int) string {
	var names []string
	for _, span := range p.Chains[at].Path {
		names = append(names, p.Spans[span].Name)
	}
	return strings.Join(names, " > ")
}

func (p *profile) find(t *testing.T, chain string) (found struct{ Count, SelfNs, Cancelled, Polls int }) {
	t.Helper()
	var all []string
	for at, one := range p.Chains {
		if p.chain(at) == chain {
			found.Count, found.SelfNs = one.Count, one.SelfNs
			found.Cancelled, found.Polls = one.Cancelled, one.PollCount
			return found
		}
		all = append(all, p.chain(at))
	}
	t.Fatalf("no chain %q in %q", chain, all)
	return found
}

func play(t *testing.T, name string, environment ...string) (*profile, string) {
	t.Helper()
	file := filepath.Join(t.TempDir(), "profile.json")
	command := exec.Command(os.Args[0])
	command.Env = append(append(os.Environ(), "SPANSCOPE_TEST_PROGRAM="+name,
		"SPANSCOPE_OUTPUT="+file, "SPANSCOPE_FAKE_CLOCK=1"), environment...)
	output, err := command.CombinedOutput()
	if err != nil {
		t.Fatalf("%v\n%s", err, output)
	}
	content, err := os.ReadFile(file)
	if err != nil {
		if strings.Contains(string(output), "built without cgo") {
			t.Skip("there is no library")
		}
		return nil, string(output)
	}
	found := &profile{}
	if err := json.Unmarshal(content, found); err != nil {
		t.Fatal(err)
	}
	if found.Capture.Dropped != 0 {
		t.Errorf("%d events were dropped", found.Capture.Dropped)
	}
	return found, string(output)
}

func leaf(ctx context.Context) {
	_, span := spanscope.Start(ctx, "leaf")
	defer span.End()
	clock.Advance(10)
}

func init() {
	programs["group"] = func(ctx context.Context) error {
		ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
		defer span.End()
		group, ctx := spanscope.NewGroup(ctx)
		group.SetLimit(3)
		for range 100 {
			group.Go(func(ctx context.Context) error {
				leaf(ctx)
				return nil
			})
		}
		return group.Wait()
	}
}

func TestGroup(t *testing.T) {
	found, _ := play(t, "group", "SPANSCOPE_FAKE_CLOCK=0")
	if leaves := found.find(t, "run > leaf"); leaves.Count != 100 {
		t.Errorf("%d calls", leaves.Count)
	}
	if status := found.Roots[0].Execution.Status; status != "complete" {
		t.Errorf("evidence is %s", status)
	}
}

func TestGroupReturnsTheFirstError(t *testing.T) {
	first := errors.New("first")
	group, ctx := spanscope.NewGroup(context.Background())
	group.Go(func(context.Context) error { return first })
	group.Go(func(ctx context.Context) error {
		<-ctx.Done()
		return errors.New("later")
	})
	if err := group.Wait(); err != first || context.Cause(ctx) != first {
		t.Errorf("%v, %v", err, context.Cause(ctx))
	}
}

func init() {
	// Goroutines that spanscope does not know, two of which outlive their caller.
	programs["plain go"] = func(ctx context.Context) error {
		var all sync.WaitGroup
		release := make(chan bool)
		func() {
			ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
			defer span.End()
			var some sync.WaitGroup
			for number := range 8 {
				all.Add(1)
				some.Add(1)
				go func() {
					defer all.Done()
					ctx, span := spanscope.Start(ctx, "work")
					leaf(ctx)
					span.End()
					some.Done()
					if number < 2 {
						<-release
						leaf(ctx)
					}
				}()
			}
			some.Wait()
			leaf(ctx)
		}()
		close(release)
		all.Wait()
		return nil
	}
}

func TestPlainGoroutines(t *testing.T) {
	found, _ := play(t, "plain go", "SPANSCOPE_FAKE_CLOCK=0")
	if works := found.find(t, "run > work"); works.Count != 8 {
		t.Errorf("%d calls", works.Count)
	}
	if leaves := found.find(t, "run > work > leaf"); leaves.Count != 8 {
		t.Errorf("%d calls", leaves.Count)
	}
	if late := found.find(t, "leaf"); late.Count != 2 {
		t.Errorf("%d late calls", late.Count)
	}
}

func init() {
	programs["many"] = func(ctx context.Context) error {
		ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
		defer span.End()
		group, ctx := spanscope.NewGroup(ctx)
		for range 100_000 {
			group.Go(func(ctx context.Context) error {
				leaf(ctx)
				return nil
			})
		}
		return group.Wait()
	}
}

func TestHundredThousandGoroutines(t *testing.T) {
	found, _ := play(t, "many", "SPANSCOPE_FAKE_CLOCK=0")
	if leaves := found.find(t, "run > leaf"); leaves.Count != 100_000 {
		t.Errorf("%d calls", leaves.Count)
	}
}

func init() {
	programs["handoff"] = func(ctx context.Context) error {
		type job struct {
			handoff *spanscope.Handoff
			done    chan bool
		}
		jobs := make(chan job)
		go func() {
			for job := range jobs {
				ctx, detach := job.handoff.Attach(context.Background())
				leaf(ctx)
				detach()
				close(job.done)
			}
		}()
		ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
		defer span.End()
		for range 5 {
			one := job{spanscope.Propagate(ctx), make(chan bool)}
			jobs <- one
			<-one.done
			one.handoff.Join()
		}
		return nil
	}
}

func TestHandoff(t *testing.T) {
	found, _ := play(t, "handoff")
	leaves := found.find(t, "run > leaf")
	if leaves.Count != 5 || leaves.SelfNs != 50 {
		t.Errorf("%+v", leaves)
	}
	if status := found.Roots[0].Execution.Status; status != "complete" {
		t.Errorf("evidence is %s", status)
	}
}

func init() {
	programs["iterators"] = func(ctx context.Context) error {
		numbers := func(ctx context.Context) iter.Seq[int] {
			return func(yield func(int) bool) {
				for number := range 5 {
					clock.Advance(100)
					leaf(ctx)
					if !yield(number) {
						return
					}
				}
			}
		}
		pairs := func(context.Context) iter.Seq2[int, string] {
			return func(yield func(int, string) bool) {
				clock.Advance(7)
				_ = yield(1, "a") && yield(2, "b")
			}
		}
		ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
		defer span.End()
		for range spanscope.Seq(ctx, "numbers", numbers) {
			clock.Advance(1_000)
			leaf(ctx)
		}
		for number := range spanscope.Seq(ctx, "numbers", numbers) {
			if number == 2 {
				break
			}
		}
		for range spanscope.Seq2(ctx, "pairs", pairs) {
			clock.Advance(1)
		}
		leaf(ctx)
		return nil
	}
}

func TestIterators(t *testing.T) {
	found, _ := play(t, "iterators")
	numbers := found.find(t, "run > numbers")
	if numbers.SelfNs != 800 || numbers.Count != 2 || numbers.Cancelled != 1 {
		t.Errorf("%+v", numbers)
	}
	if inner := found.find(t, "run > numbers > leaf"); inner.Count != 8 {
		t.Errorf("%+v", inner)
	}
	if outer := found.find(t, "run > leaf"); outer.Count != 6 {
		t.Errorf("%+v", outer)
	}
	if pairs := found.find(t, "run > pairs"); pairs.SelfNs != 7 {
		t.Errorf("%+v", pairs)
	}
	if run := found.find(t, "run"); run.SelfNs != 5_002 {
		t.Errorf("%+v", run)
	}
}

func init() {
	programs["errors"] = func(ctx context.Context) error {
		run := func(end error) (err error) {
			_, span := spanscope.Start(ctx, "run", spanscope.Root())
			defer span.EndErr(&err)
			return end
		}
		_ = run(nil)
		_ = run(errors.New("broken"))
		_ = run(context.Canceled)
		func() {
			defer func() {
				if recover() != "boom" {
					panic("the panic has changed")
				}
			}()
			_, span := spanscope.Start(ctx, "panics", spanscope.Root())
			defer span.EndErr(new(error))
			panic("boom")
		}()
		_, span := spanscope.Start(ctx, "twice")
		span.End()
		span.End()
		span.Metric("late", 1)
		return nil
	}
}

func TestErrors(t *testing.T) {
	found, _ := play(t, "errors")
	var outcomes []string
	for _, root := range found.Roots {
		outcomes = append(outcomes, *root.Outcome)
	}
	if got := strings.Join(outcomes, " "); got != "ok error error error" {
		t.Errorf("outcomes %s", got)
	}
	if run := found.find(t, "run"); run.Count != 3 || run.Cancelled != 1 {
		t.Errorf("%+v", run)
	}
	if panics := found.find(t, "panics"); panics.Cancelled != 1 {
		t.Errorf("%+v", panics)
	}
	if twice := found.find(t, "twice"); twice.Count != 1 {
		t.Errorf("%+v", twice)
	}
}

func init() {
	area := spanscope.Trace2("area", func(a, b int) int { return a * b },
		spanscope.SizeOf(func(a, _ int) int { return a }), spanscope.MemoProbe(), spanscope.Flow())
	programs["functions"] = func(ctx context.Context) error {
		ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
		defer span.End()
		spanscope.FromContext(context.WithoutCancel(ctx)).Metric("sum", float64(area(ctx, 3, 4)))
		return nil
	}
}

func TestTracedFunctions(t *testing.T) {
	found, _ := play(t, "functions")
	if found.find(t, "run > area").Count != 1 || found.Roots[0].Metrics["sum"] != 12 {
		t.Errorf("%+v", found.Roots)
	}
	for _, span := range found.Spans {
		if !strings.HasSuffix(span.File, "spanscope_test.go") {
			t.Errorf("%s is in %s", span.Name, span.File)
		}
	}
	defer func() {
		if message, _ := recover().(string); !strings.Contains(message, "func(int) int") {
			t.Errorf("message %q", message)
		}
	}()
	spanscope.Trace1("wrong", func(int) int { return 0 }, spanscope.SizeOf(func(string) int { return 0 }))
}

func init() {
	programs["late settings"] = func(ctx context.Context) error {
		leaf(ctx)
		if err := spanscope.Init(); !errors.Is(err, spanscope.ErrStarted) {
			return errors.New("Init came too late, and did not say so")
		}
		return nil
	}
	programs["wrong settings"] = func(context.Context) error {
		if err := spanscope.Init(spanscope.SampleRate(7)); err == nil || !strings.Contains(err.Error(), "sample") {
			return errors.Join(errors.New("no useful error"), err)
		}
		return nil
	}
}

func TestSettings(t *testing.T) {
	play(t, "late settings")
	play(t, "wrong settings", "SPANSCOPE_TEST_NO_FLUSH=1")
	found, output := play(t, "errors", "SPANSCOPE_ENABLED=0")
	if found != nil || output != "" {
		t.Errorf("switched off, it wrote %v and said %q", found, output)
	}
}

func TestMemo(t *testing.T) {
	ctx := context.Background()
	type key struct {
		names []string
		at    float64
	}
	calls := 0
	compute := func() (int, error) { calls++; return calls, nil }
	memo := spanscope.NewMemo[key, int]("numbers", spanscope.MaxEntries(2))
	get := func(name string, at float64) int {
		result, err := memo.Get(ctx, key{[]string{name}, at}, compute)
		if err != nil {
			t.Fatal(err)
		}
		return result
	}
	negativeZero := math.Copysign(0, -1)
	got := []int{get("a", 0), get("a", 0), get("a", negativeZero), get("b", 0), get("b", 0)}
	if want := []int{1, 1, 2, 3, 4}; !equal(got, want) {
		t.Errorf("got %v, want %v", got, want)
	}
	if stats := memo.Stats(); stats.Hits != 1 || stats.Misses != 4 || stats.Entries != 2 {
		t.Errorf("%+v", stats)
	}
	if memo.Clear() != 2 || memo.Stats().Entries != 0 {
		t.Error("not empty")
	}
}

func equal(a, b []int) bool {
	if len(a) != len(b) {
		return false
	}
	for at := range a {
		if a[at] != b[at] {
			return false
		}
	}
	return true
}

func TestMemoStoresNoErrorAndNoNil(t *testing.T) {
	ctx := context.Background()
	memo := spanscope.NewMemo[string, *int]("pointers")
	broken := errors.New("broken")
	for range 2 {
		if _, err := memo.Get(ctx, "a", func() (*int, error) { return new(int), broken }); err != broken {
			t.Error(err)
		}
		_, _ = memo.Get(ctx, "b", func() (*int, error) { return nil, nil })
	}
	if stats := memo.Stats(); stats.Entries != 0 || stats.Misses != 4 {
		t.Errorf("%+v", stats)
	}
}

func TestMemoLimits(t *testing.T) {
	ctx := context.Background()
	memo := spanscope.NewMemo[int, string]("texts", spanscope.MaxBytes(100), spanscope.ClearWhenFull())
	for number := range 10 {
		_, _ = memo.Get(ctx, number, func() (string, error) { return strings.Repeat("x", 30), nil })
	}
	stats := memo.Stats()
	if stats.Bytes > 100 || stats.Evictions == 0 || stats.Inserts != 10 {
		t.Errorf("%+v", stats)
	}
	t.Setenv("MEMO_OFF", "0")
	off := spanscope.NewMemo[int, int]("off", spanscope.Toggle("MEMO_OFF"))
	_, _ = off.Get(ctx, 1, func() (int, error) { return 1, nil })
	if stats := off.Stats(); stats.Bypasses != 1 || stats.Entries != 0 {
		t.Errorf("%+v", stats)
	}
}

func TestMemoVerify(t *testing.T) {
	calls := 0
	memo := spanscope.NewMemo[int, int]("verified", spanscope.Verify())
	compute := func() (int, error) { calls++; return calls, nil }
	_, _ = memo.Get(context.Background(), 1, compute)
	if _, err := memo.Get(context.Background(), 1, compute); !errors.Is(err, spanscope.ErrVerify) {
		t.Errorf("error %v", err)
	}
}

func TestMemoAtTheSameTime(t *testing.T) {
	memo := spanscope.NewMemo[int, *int]("shared")
	var all sync.WaitGroup
	var results [8]*int
	for at := range results {
		all.Go(func() {
			for key := range 100 {
				results[at], _ = memo.Get(context.Background(), key, func() (*int, error) { return new(int), nil })
			}
		})
	}
	all.Wait()
	for _, result := range results {
		if result != results[0] {
			t.Error("two callers got different objects")
		}
	}
}

func TestContext(t *testing.T) {
	type own struct{}
	ctx := context.WithValue(context.Background(), own{}, 7)
	ctx, cancel := context.WithCancel(ctx)
	inner, span := spanscope.Start(ctx, "context")
	defer span.End()
	if inner.Value(own{}) != 7 || inner.Err() != nil {
		t.Error("the context lost something")
	}
	child, stop := context.WithCancel(inner)
	defer stop()
	if spanscope.FromContext(child) != span {
		t.Error("the span is not found")
	}
	var isTold atomic.Bool
	told := make(chan bool)
	context.AfterFunc(child, func() { isTold.Store(true); close(told) })
	cancel()
	<-told
	if inner.Err() == nil || !isTold.Load() {
		t.Error("the end of the caller did not come through")
	}
	var none *spanscope.Span
	none.Metric("a", 1)
	none.EndErr(nil)
}
