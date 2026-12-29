// The program behind the live report: a shop that handles orders.
package main

import (
	"context"
	"slices"
	"time"

	spanscope "github.com/GNP50/spanscope/languages/go"
)

var countries = []string{"IT", "FR", "DE"}

type Cart struct {
	number int `spanscope:"id"`
	prices []float64
	total  float64
}

func main() {
	defer spanscope.Flush()
	for number := range 60 {
		handleOrder(context.Background(), number)
	}
}

func handleOrder(ctx context.Context, number int) {
	ctx, span := spanscope.Start(ctx, "handleOrder", spanscope.Root())
	defer span.End()
	items := 250 << (number % 6)
	country := countries[number%3]
	span.Metric("items", float64(items))
	span.Attribute("country", country)
	codes := make([]int, items)
	for at := range codes {
		codes[at] = at
	}
	cart := &Cart{number: number % 4}
	for _, code := range unique(ctx, codes)[:8] {
		cart.prices = append(cart.prices, float64(code+number))
	}
	addUp(ctx, cart)
	shippingCost(ctx, country)
	stock := reserveStock(ctx, cart.prices)
	taxes := computeTaxes(ctx, cart.prices)
	writeInvoice(ctx, stock, taxes)
	if number%10 == 9 {
		span.Outcome("refused")
	} else {
		span.Outcome("paid")
	}
}

func unique(ctx context.Context, codes []int) (seen []int) {
	_, span := spanscope.Start(ctx, "unique", spanscope.Size(len(codes)))
	defer span.End()
	for _, code := range codes {
		if !slices.Contains(seen, code) {
			seen = append(seen, code)
		}
	}
	return seen
}

func addUp(ctx context.Context, cart *Cart) {
	_, span := spanscope.Start(ctx, "addUp", spanscope.Track(cart))
	defer span.End()
	for _, price := range cart.prices {
		cart.total += price
	}
}

func shippingCost(ctx context.Context, country string) (cost int) {
	_, span := spanscope.Start(ctx, "shippingCost", spanscope.Arguments(country))
	defer span.End(spanscope.Result(&cost))
	time.Sleep(time.Millisecond)
	return len(country)
}

func reserveStock(ctx context.Context, prices []float64) (stock []float64) {
	_, span := spanscope.Start(ctx, "reserveStock", spanscope.Reads("prices", prices))
	defer span.End(spanscope.Result(&stock))
	time.Sleep(4 * time.Millisecond)
	for _, price := range prices {
		stock = append(stock, price+1)
	}
	return stock
}

func computeTaxes(ctx context.Context, prices []float64) (taxes []float64) {
	_, span := spanscope.Start(ctx, "computeTaxes", spanscope.Reads("prices", prices))
	defer span.End(spanscope.Result(&taxes))
	time.Sleep(3 * time.Millisecond)
	for _, price := range prices {
		taxes = append(taxes, price*0.2)
	}
	return taxes
}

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
