package main

import (
	"context"
	"slices"

	spanscope "github.com/GNP50/spanscope/languages/go"
)

func main() {
	defer spanscope.Flush()
	ctx, span := spanscope.Start(context.Background(), "run", spanscope.Root())
	defer span.End()
	for _, size := range []int{500, 1000, 2000, 4000, 8000} {
		for range 3 {
			unique(ctx, make([]int, size))
		}
	}
}

func unique(ctx context.Context, items []int) (seen []int) {
	_, span := spanscope.Start(ctx, "unique", spanscope.Size(len(items)))
	defer span.End()
	for at, item := range items {
		if item += at; !slices.Contains(seen, item) {
			seen = append(seen, item)
		}
	}
	return seen
}
