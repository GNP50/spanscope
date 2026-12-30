package spanscope

import (
	"context"
	"errors"
	"runtime/pprof"
	"sync/atomic"

	"github.com/GNP50/spanscope/languages/go/internal/record"
	"github.com/GNP50/spanscope/languages/go/internal/wire"
)

// Span is one call of a function, or one pass of a block. It is also the context that work
// inside of it must get, which [Start] returns.
type Span struct {
	context.Context
	frame *record.Frame
	own   record.Frame
	// What to read again at the end.
	data *data
	// The context whose pprof labels come back at the end, if this span has set some.
	labels     context.Context
	isRoot     bool
	hasOutcome atomic.Bool
}

type spanKey struct{}

// Value finds the innermost span of a context, and what the context of the caller holds.
func (s *Span) Value(key any) any {
	if key == (spanKey{}) {
		return s
	}
	return s.Context.Value(key)
}

// FromContext returns the innermost span of a context, or nil. Metrics can then be set in
// functions that have no span of their own.
func FromContext(ctx context.Context) *Span {
	if span, ok := ctx.(*Span); ok {
		return span
	}
	if ctx == nil {
		return nil
	}
	span, _ := ctx.Value(spanKey{}).(*Span)
	return span
}

type optionKind uint8

const (
	optionRoot optionKind = iota
	optionTags
	optionSize
	optionArguments
	optionShow
	optionReads
	optionWrites
	optionUpdates
	optionTrack
	optionLabels
)

// Option says more about a span to [Start].
type Option struct {
	kind   optionKind
	name   string
	number int
	value  any
	values []any
	tags   []string
}

// Root makes each call a run of its own, to compare with other runs.
func Root() Option { return Option{kind: optionRoot} }

// Tags are texts to group functions by. Only those of the first call count.
func Tags(tags ...string) Option { return Option{kind: optionTags, tags: tags} }

// Size tells how large the input is, to see how the time grows with it.
func Size(size int) Option { return Option{kind: optionSize, number: size} }

// Arguments compares the calls by these values, to see whether a cache would help. Name
// everything that the result depends on. With [Result] the results are compared as well.
func Arguments(values ...any) Option { return Option{kind: optionArguments, values: values} }

// ShowArguments writes the most frequent [Arguments] into the profile. Leave it out where they
// may hold passwords or personal data.
func ShowArguments() Option { return Option{kind: optionShow} }

// Reads says that the call uses a value, to see which calls could run at the same time.
func Reads(name string, value any) Option {
	return Option{kind: optionReads, name: name, value: value}
}

// Writes says that the call fills or replaces a value. Give a pointer, a map, or a slice that
// does not grow: it is read again at the end.
func Writes(name string, value any) Option {
	return Option{kind: optionWrites, name: name, value: value}
}

// Updates says that the call reads a value and changes it: [Reads] and [Writes].
func Updates(name string, value any) Option {
	return Option{kind: optionUpdates, name: name, value: value}
}

// Track records whether the call changes the object behind a pointer, and which fields. The
// tag `spanscope:"id"` marks the field that identifies an object, `spanscope:"-"` one to
// leave out.
func Track(object any) Option { return Option{kind: optionTrack, value: object} }

// Labels gives the goroutine the pprof label "span" with the name of the span until it ends,
// so that `go tool pprof -tagfocus` finds the samples that belong to it.
func Labels() Option { return Option{kind: optionLabels} }

// Start begins to measure a call. Give the returned context to everything that the call uses,
// and end the span with `defer span.End()`.
//
// One name is one function in the profile, so choose names that differ.
func Start(ctx context.Context, name string, options ...Option) (context.Context, *Span) {
	if !record.Ready() {
		return ctx, nil
	}
	if ctx == nil {
		ctx = context.Background()
	}
	return open(ctx, FromContext(ctx), record.SiteOf(name, tagsOf(options), 1), name, options)
}

func tagsOf(options []Option) []string {
	for at := range options {
		if options[at].kind == optionTags {
			return options[at].tags
		}
	}
	return nil
}

func open(ctx context.Context, parent *Span, site *record.Site, name string, options []Option) (context.Context, *Span) {
	var flags uint32
	for at := range options {
		if options[at].kind == optionRoot {
			flags = record.Root
		}
	}
	if !site.IsValid() {
		return ctx, nil
	}
	span := &Span{Context: ctx, isRoot: flags != 0}
	span.frame = &span.own
	var above *record.Frame
	if parent != nil {
		above = parent.frame
	}
	span.frame.Start(site, above, flags)
	if len(options) > 0 {
		span.begin(name, options)
	}
	return span, span
}

func (s *Span) setLabels(name string) {
	s.labels = s.Context
	s.Context = pprof.WithLabels(s.Context, pprof.Labels("span", name))
	pprof.SetGoroutineLabels(s.Context)
}

// EndOption says more about the end of a call to [Span.End].
type EndOption struct {
	result any
	err    *error
}

// Result compares what a call returned. Give a pointer to the result:
//
//	func area(ctx context.Context, a, b int) (out int) {
//		_, span := spanscope.Start(ctx, "area", spanscope.Arguments(a, b))
//		defer span.End(spanscope.Result(&out))
//
// With [Arguments] it shows whether equal arguments give equal results. With [Reads] and
// [Writes] the result is new data that later calls may read.
func Result(pointer any) EndOption { return EndOption{result: pointer} }

// Error tells how the call ended. See [Span.EndErr].
func Error(err *error) EndOption { return EndOption{err: err} }

// End ends the span. Defer it, so that a panic is recorded too; the panic goes on. A second
// call does nothing.
func (s *Span) End(options ...EndOption) {
	if s == nil {
		return
	}
	// Works only in the deferred function itself.
	if reason := recover(); reason != nil {
		s.finish(record.Cancelled, options)
		panic(reason)
	}
	s.finish(0, options)
}

// EndErr is End for a function that returns an error:
//
//	defer span.EndErr(&err)
//
// A run gets the outcome "ok" or "error", unless it has one. With context.Canceled or
// context.DeadlineExceeded the call counts as cancelled.
func (s *Span) EndErr(err *error) {
	if s == nil {
		return
	}
	options := []EndOption{{err: err}}
	if reason := recover(); reason != nil {
		s.finish(record.Cancelled, options)
		panic(reason)
	}
	s.finish(0, options)
}

func (s *Span) finish(flags uint32, options []EndOption) {
	for _, option := range options {
		if option.err == nil {
			continue
		}
		err := *option.err
		if errors.Is(err, context.Canceled) || errors.Is(err, context.DeadlineExceeded) {
			flags = record.Cancelled
		}
		if s.isRoot && !s.hasOutcome.Load() {
			if err != nil || flags != 0 {
				s.Outcome("error")
			} else {
				s.Outcome("ok")
			}
		}
	}
	if s.data != nil {
		s.data.after(s.frame, flags, options)
	}
	if s.labels != nil {
		pprof.SetGoroutineLabels(s.labels)
	}
	s.frame.End(flags)
}

// Metric sets a number of the open runs, for example how many rows were read.
func (s *Span) Metric(name string, value float64) {
	if s == nil {
		return
	}
	if id, ok := record.Name(name); ok {
		s.frame.Event(wire.KindMetric, id, record.Bits(value))
	}
}

// Attribute sets a text of the open runs, for example where the rows came from.
func (s *Span) Attribute(name, value string) {
	if s == nil {
		return
	}
	if id, ok := record.Name(name); ok {
		s.frame.Payload(wire.KindAttribute, id, []byte(value))
	}
}

// Outcome says how the open runs ended, to compare runs that ended alike.
func (s *Span) Outcome(value string) {
	if s == nil {
		return
	}
	s.hasOutcome.Store(true)
	s.frame.Payload(wire.KindOutcome, 0, []byte(value))
}

// Size declares the size of the input, when it is known only later.
func (s *Span) Size(size int) {
	if s != nil {
		s.frame.Event(wire.KindSize, 0, uint64(max(size, 0)))
	}
}

func init() {
	record.SetCalibration(func() (uint64, uint64) {
		plain := func() {
			for range record.CalibrationCalls {
				empty(context.Background())
			}
		}
		return record.Measure(plain, func(below *record.Frame) {
			above := &Span{Context: context.Background(), frame: below}
			for range record.CalibrationCalls {
				traced(above)
			}
		})
	})
}

//go:noinline
func empty(context.Context) {}

//go:noinline
func traced(above *Span) {
	name := "spanscope.calibrate"
	_, span := open(above, above, record.SiteOf(name, nil, 0), name, nil)
	defer span.End()
}
