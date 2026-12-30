package main

import (
	"context"
	"time"

	spanscope "github.com/GNP50/spanscope/languages/go"
)

func main() {
	defer spanscope.Flush()
	ctx, span := spanscope.Start(context.Background(), "run", spanscope.Root())
	defer span.End()
	for order := range 60 {
		shippingCost(ctx, []string{"IT", "FR", "DE"}[order%3], 2)
	}
}

// Name everything that the result depends on, and give a pointer to the result.
func shippingCost(ctx context.Context, country string, kilograms float64) (cost float64) {
	_, span := spanscope.Start(ctx, "shippingCost", spanscope.Arguments(country, kilograms))
	defer span.End(spanscope.Result(&cost))
	time.Sleep(time.Millisecond) // a slow lookup
	return float64(len(country)) * kilograms
}
