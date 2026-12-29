package main

import (
	"context"
	"time"

	spanscope "github.com/GNP50/spanscope/languages/go"
)

// The key holds everything that the result depends on.
type parcel struct {
	country   string
	kilograms float64
}

var costs = spanscope.NewMemo[parcel, float64]("shippingCost", spanscope.MaxEntries(1000))

func main() {
	defer spanscope.Flush()
	ctx, span := spanscope.Start(context.Background(), "run", spanscope.Root())
	defer span.End()
	for order := range 60 {
		shippingCost(ctx, parcel{[]string{"IT", "FR", "DE"}[order%3], 2})
	}
}

func shippingCost(ctx context.Context, p parcel) (float64, error) {
	ctx, span := spanscope.Start(ctx, "shippingCost")
	defer span.End()
	return costs.Get(ctx, p, func() (float64, error) {
		time.Sleep(time.Millisecond) // a slow lookup
		return float64(len(p.country)) * p.kilograms, nil
	})
}
