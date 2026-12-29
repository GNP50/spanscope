package main

import (
	"context"
	"log"
	"time"

	spanscope "github.com/GNP50/spanscope/languages/go"
)

func main() {
	defer spanscope.Flush()
	if err := run(context.Background()); err != nil {
		log.Print(err)
	}
}

func run(ctx context.Context) error {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	group, ctx := spanscope.NewGroup(ctx) // like the package errgroup
	for page := range 3 {
		group.Go(func(ctx context.Context) error { return download(ctx, page) })
	}
	return group.Wait()
}

func download(ctx context.Context, page int) (err error) {
	_, span := spanscope.Start(ctx, "download")
	defer span.EndErr(&err)
	time.Sleep(5 * time.Millisecond)
	return nil
}
