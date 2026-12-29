package main

import (
	"context"

	spanscope "github.com/GNP50/spanscope/languages/go"
)

type Cart struct {
	number int `spanscope:"id"`
	prices []int
	total  int
}

func main() {
	defer spanscope.Flush()
	ctx, span := spanscope.Start(context.Background(), "run", spanscope.Root())
	defer span.End()
	cart := &Cart{number: 7, prices: []int{10, 20}}
	addUp(ctx, cart)
	addUp(ctx, cart) // changes nothing
	check(ctx, cart)
}

func addUp(ctx context.Context, cart *Cart) {
	_, span := spanscope.Start(ctx, "addUp", spanscope.Track(cart))
	defer span.End()
	cart.total = 0
	for _, price := range cart.prices {
		cart.total += price
	}
}

func check(ctx context.Context, cart *Cart) {
	_, span := spanscope.Start(ctx, "check", spanscope.Track(cart))
	defer span.End()
	if cart.total == 0 {
		panic("an empty cart")
	}
}
