package spanscope

import (
	"context"
	"iter"
	"sync"

	"github.com/GNP50/spanscope/languages/go/internal/record"
)

// Handoff connects work in another goroutine with the call that asked for it. [Go] and [Group]
// do this for you; use it with channels and pools of workers:
//
//	job.handoff = spanscope.Propagate(ctx) // the caller
//	jobs <- job
//	<-job.done
//	job.handoff.Join()
//
//	ctx, detach := job.handoff.Attach(ctx) // the worker
//	work(ctx, job)
//	detach()
//	close(job.done)
//
// A Handoff is for one piece of work. A nil one does nothing.
type Handoff struct {
	caller *Span
	fork   *record.Fork
}

// Propagate remembers the open call of a context for work that another goroutine will do.
func Propagate(ctx context.Context) *Handoff {
	span := FromContext(ctx)
	if span == nil {
		return nil
	}
	fork := span.frame.Fork()
	if fork == nil {
		return nil
	}
	return &Handoff{caller: span, fork: fork}
}

// Attach returns the context for the work, in the goroutine that does it. Call the function it
// returns when the work is done, before anyone is told.
func (h *Handoff) Attach(ctx context.Context) (context.Context, func()) {
	if h == nil {
		return ctx, func() {}
	}
	span := &Span{Context: ctx}
	span.frame = &span.own
	h.fork.Attach(span.frame)
	return span, func() { h.fork.Detach(span.frame) }
}

// Join declares that the caller has waited for the work.
func (h *Handoff) Join() {
	if h != nil {
		h.caller.frame.Join(h.fork)
	}
}

// Task is work that [Go] has started.
type Task struct {
	handoff *Handoff
	done    chan struct{}
}

// Go runs work in a goroutine of its own, as part of the open call. With the statement `go`
// alone, the report could not tell who started the work and who waited for it.
func Go(ctx context.Context, work func(ctx context.Context)) *Task {
	task := &Task{handoff: Propagate(ctx), done: make(chan struct{})}
	go func() {
		defer close(task.done)
		ctx, detach := task.handoff.Attach(ctx)
		defer detach()
		work(ctx)
	}()
	return task
}

// Wait waits for the end of the work, and tells the report that the caller did.
func (t *Task) Wait() {
	<-t.done
	t.handoff.Join()
}

// Group runs functions at the same time, like the package errgroup.
type Group struct {
	ctx      context.Context
	cancel   context.CancelCauseFunc
	limit    chan struct{}
	waiting  sync.WaitGroup
	once     sync.Once
	err      error
	mu       sync.Mutex
	handoffs []*Handoff
}

// NewGroup returns a group and the context for its functions, which ends with the first error
// and with Wait.
func NewGroup(ctx context.Context) (*Group, context.Context) {
	ctx, cancel := context.WithCancelCause(ctx)
	return &Group{ctx: ctx, cancel: cancel}, ctx
}

// SetLimit limits how many functions run at once. Call it before Go.
func (g *Group) SetLimit(count int) {
	g.limit = make(chan struct{}, count)
}

// Go runs a function in a goroutine of its own. It waits while the limit is reached.
func (g *Group) Go(work func(ctx context.Context) error) {
	if g.limit != nil {
		g.limit <- struct{}{}
	}
	handoff := Propagate(g.ctx)
	if handoff != nil {
		g.mu.Lock()
		g.handoffs = append(g.handoffs, handoff)
		g.mu.Unlock()
	}
	g.waiting.Add(1)
	go func() {
		defer func() {
			if g.limit != nil {
				<-g.limit
			}
			g.waiting.Done()
		}()
		ctx, detach := handoff.Attach(g.ctx)
		defer detach()
		if err := work(ctx); err != nil {
			g.once.Do(func() {
				g.err = err
				g.cancel(err)
			})
		}
	}()
}

// Wait waits for all functions and returns the first error.
func (g *Group) Wait() error {
	g.waiting.Wait()
	g.cancel(g.err)
	g.mu.Lock()
	defer g.mu.Unlock()
	for _, handoff := range g.handoffs {
		handoff.Join()
	}
	g.handoffs = nil
	return g.err
}

// Seq measures an iterator: only the time in which it finds its next element, not what the
// loop does with it. The iterator gets the context for its own calls.
//
//	for row := range spanscope.Seq(ctx, "rows", file.Rows) { ... }
func Seq[T any](ctx context.Context, name string, elements func(context.Context) iter.Seq[T]) iter.Seq[T] {
	return func(yield func(T) bool) {
		ctx, steps := startSteps(ctx, name)
		defer steps.end()
		for element := range elements(ctx) {
			steps.suspend()
			if !yield(element) {
				return
			}
			steps.resume()
		}
	}
}

// Seq2 is [Seq] for an iterator with two values.
func Seq2[K, V any](ctx context.Context, name string, elements func(context.Context) iter.Seq2[K, V]) iter.Seq2[K, V] {
	return func(yield func(K, V) bool) {
		ctx, steps := startSteps(ctx, name)
		defer steps.end()
		for key, value := range elements(ctx) {
			steps.suspend()
			if !yield(key, value) {
				return
			}
			steps.resume()
		}
	}
}

// steps is a call that stops while its caller works with an element.
type steps struct {
	frame     *record.Frame
	isRunning bool
}

func startSteps(ctx context.Context, name string) (context.Context, *steps) {
	if !record.Ready() {
		return ctx, &steps{}
	}
	site := record.SiteOf(name, nil, 2)
	if !site.IsValid() {
		return ctx, &steps{}
	}
	var above *record.Frame
	if parent := FromContext(ctx); parent != nil {
		above = parent.frame
	}
	span := &Span{Context: ctx}
	span.frame = &span.own
	span.frame.StartSteps(site, above, 0)
	s := &steps{frame: span.frame}
	s.resume()
	return span, s
}

func (s *steps) resume() {
	if s.frame != nil {
		s.frame.Resume()
		s.isRunning = true
	}
}

func (s *steps) suspend() {
	if s.frame != nil {
		s.frame.Suspend()
		s.isRunning = false
	}
}

// end also comes after a panic, in the iterator or in the loop.
func (s *steps) end() {
	if s.frame == nil {
		return
	}
	var flags uint32
	if !s.isRunning {
		flags = record.Cancelled
	} else {
		s.suspend()
	}
	s.frame.End(flags)
}
