package spanscope

import (
	"context"
	"fmt"
	"reflect"
	"runtime"
	"sync/atomic"

	"github.com/GNP50/spanscope/languages/go/internal/record"
)

// FuncOption is an argument of [Trace1], [Trace2], and [Trace3].
type FuncOption struct {
	size             any
	isProbed, isFlow bool
	options          []Option
}

// SizeOf tells how large the input is. The function gets the arguments of the traced one.
func SizeOf[F any](size F) FuncOption { return FuncOption{size: size} }

// MemoProbe compares arguments and results of the calls, to see whether a cache would help.
func MemoProbe() FuncOption { return FuncOption{isProbed: true} }

// Flow follows data from one function to the next: every argument is read, the result is new.
func Flow() FuncOption { return FuncOption{isFlow: true} }

// With passes options of [Start] on.
func With(options ...Option) FuncOption { return FuncOption{options: options} }

func collect(options []FuncOption) FuncOption {
	var all FuncOption
	for _, option := range options {
		if option.size != nil {
			all.size = option.size
		}
		all.isProbed = all.isProbed || option.isProbed
		all.isFlow = all.isFlow || option.isFlow
		all.options = append(all.options, option.options...)
	}
	return all
}

var argumentNames = [...]string{"argument 1", "argument 2", "argument 3"}

func (t *FuncOption) with(values ...any) []Option {
	options := t.options[:len(t.options):len(t.options)]
	if t.isProbed {
		options = append(options, Arguments(values...))
	}
	if t.isFlow {
		for at, value := range values {
			options = append(options, Reads(argumentNames[at], value))
		}
	}
	return options
}

// checked is the size function with its type. It panics when the program begins, and not at
// the first call.
func checked[F any](name string, size any) F {
	found, ok := size.(F)
	if size != nil && !ok {
		panic(fmt.Sprintf("spanscope: SizeOf of %s needs a %T, not a %T", name, found, size))
	}
	return found
}

// starter is Start for a function whose place is not where it is called.
func starter(name string, fn any, options []Option) func(context.Context, []Option) *Span {
	pc := reflect.ValueOf(fn).Pointer()
	var site atomic.Pointer[record.Site]
	return func(ctx context.Context, given []Option) *Span {
		if !record.Ready() {
			return nil
		}
		found := site.Load()
		if found == nil {
			file, line := runtime.FuncForPC(pc).FileLine(pc)
			found = record.SiteAt(name, file, line, tagsOf(options))
			site.Store(found)
		}
		_, span := open(ctx, FromContext(ctx), found, name, given)
		return span
	}
}

// Trace1 returns the traced version of a function without a context, which gets one to find
// its caller.
//
//	var parse = spanscope.Trace1("parse", parseRow, spanscope.MemoProbe())
//	row := parse(ctx, line)
//
// Functions that have a context use [Start], which does the same.
func Trace1[A, R any](name string, fn func(A) R, options ...FuncOption) func(context.Context, A) R {
	all := collect(options)
	start := starter(name, fn, all.options)
	size := checked[func(A) int](name, all.size)
	return func(ctx context.Context, a A) (out R) {
		given := all.with(a)
		if size != nil {
			given = append(given, Size(size(a)))
		}
		span := start(ctx, given)
		defer span.End(Result(&out))
		return fn(a)
	}
}

// Trace2 is [Trace1] for two arguments.
func Trace2[A, B, R any](name string, fn func(A, B) R, options ...FuncOption) func(context.Context, A, B) R {
	all := collect(options)
	start := starter(name, fn, all.options)
	size := checked[func(A, B) int](name, all.size)
	return func(ctx context.Context, a A, b B) (out R) {
		given := all.with(a, b)
		if size != nil {
			given = append(given, Size(size(a, b)))
		}
		span := start(ctx, given)
		defer span.End(Result(&out))
		return fn(a, b)
	}
}

// Trace3 is [Trace1] for three arguments.
func Trace3[A, B, C, R any](name string, fn func(A, B, C) R, options ...FuncOption) func(context.Context, A, B, C) R {
	all := collect(options)
	start := starter(name, fn, all.options)
	size := checked[func(A, B, C) int](name, all.size)
	return func(ctx context.Context, a A, b B, c C) (out R) {
		given := all.with(a, b, c)
		if size != nil {
			given = append(given, Size(size(a, b, c)))
		}
		span := start(ctx, given)
		defer span.End(Result(&out))
		return fn(a, b, c)
	}
}
