package spanscope_test

import (
	"context"
	"testing"

	spanscope "github.com/GNP50/spanscope/languages/go"
)

// inRun measures inside a run, where every call is recorded in full. The runs are short, like
// those of a program: a single endless one would drop its details.
func inRun(b *testing.B, call func(ctx context.Context, value int)) {
	b.Helper()
	const calls = 20_000
	for left := b.N; left > 0; left -= calls {
		ctx, span := spanscope.Start(context.Background(), "run", spanscope.Root())
		for value := range min(left, calls) {
			call(ctx, value)
		}
		span.End()
	}
}

//go:noinline
func plain(_ context.Context, value int) int { return value }

func started(ctx context.Context, value int) int {
	_, span := spanscope.Start(ctx, "started")
	defer span.End()
	return value
}

func sized(ctx context.Context, value int) int {
	_, span := spanscope.Start(ctx, "sized", spanscope.Size(value))
	defer span.End()
	return value
}

func compared(ctx context.Context, value int) (out int) {
	_, span := spanscope.Start(ctx, "compared", spanscope.Arguments(value))
	defer span.End(spanscope.Result(&out))
	return value
}

func flowing(ctx context.Context, value int) (out int) {
	_, span := spanscope.Start(ctx, "flowing", spanscope.Reads("value", value))
	defer span.End(spanscope.Result(&out))
	return value
}

var kept = spanscope.NewMemo[int, int]("kept")

func BenchmarkPlain(b *testing.B) {
	inRun(b, func(ctx context.Context, value int) { plain(ctx, value) })
}

func BenchmarkStart(b *testing.B) {
	inRun(b, func(ctx context.Context, value int) { started(ctx, value) })
}

func BenchmarkSize(b *testing.B) {
	inRun(b, func(ctx context.Context, value int) { sized(ctx, value) })
}

func BenchmarkArguments(b *testing.B) {
	inRun(b, func(ctx context.Context, value int) { compared(ctx, value) })
}

func BenchmarkFlow(b *testing.B) {
	inRun(b, func(ctx context.Context, value int) { flowing(ctx, value) })
}

func BenchmarkMemoHit(b *testing.B) {
	inRun(b, func(ctx context.Context, _ int) {
		_, _ = kept.Get(ctx, 7, func() (int, error) { return 49, nil })
	})
}

func BenchmarkGo(b *testing.B) {
	inRun(b, func(ctx context.Context, _ int) { spanscope.Go(ctx, func(context.Context) {}).Wait() })
}

func BenchmarkStartParallel(b *testing.B) {
	b.RunParallel(func(pb *testing.PB) {
		ctx, span := spanscope.Start(context.Background(), "run", spanscope.Root())
		defer span.End()
		for pb.Next() {
			started(ctx, 1)
		}
	})
}
