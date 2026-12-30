package main

import (
	"context"
	"time"

	spanscope "github.com/GNP50/spanscope/languages/go"
)

func main() {
	defer spanscope.Flush()
	for number := range 12 {
		run(context.Background(), []float64{float64(number), float64(number * 10), 7})
	}
}

func run(ctx context.Context, order []float64) {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	stock := reserveStock(ctx, order)
	taxes := computeTaxes(ctx, order)
	writeInvoice(ctx, stock, taxes)
}

func reserveStock(ctx context.Context, order []float64) (stock []float64) {
	_, span := spanscope.Start(ctx, "reserveStock", spanscope.Reads("order", order))
	defer span.End(spanscope.Result(&stock))
	time.Sleep(4 * time.Millisecond)
	for _, price := range order {
		stock = append(stock, price+1)
	}
	return stock
}

func computeTaxes(ctx context.Context, order []float64) (taxes []float64) {
	_, span := spanscope.Start(ctx, "computeTaxes", spanscope.Reads("order", order))
	defer span.End(spanscope.Result(&taxes))
	time.Sleep(3 * time.Millisecond)
	for _, price := range order {
		taxes = append(taxes, price*0.2)
	}
	return taxes
}

// Use spanscope.Writes for what a function fills, and spanscope.Updates for what it changes.
func writeInvoice(ctx context.Context, stock, taxes []float64) (total float64) {
	_, span := spanscope.Start(ctx, "writeInvoice",
		spanscope.Reads("stock", stock), spanscope.Reads("taxes", taxes))
	defer span.End(spanscope.Result(&total))
	time.Sleep(time.Millisecond)
	for at := range stock {
		total += stock[at] + taxes[at]
	}
	return total
}
