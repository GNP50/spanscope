package main

import (
	"context"
	"fmt"
	"strconv"

	spanscope "github.com/GNP50/spanscope/languages/go"
)

func main() {
	defer spanscope.Flush() // writes the profile
	fmt.Println(run(context.Background(), []string{"10", "20", "12"}))
}

func run(ctx context.Context, lines []string) int {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	span.Metric("lines", float64(len(lines)))
	return addUp(ctx, parse(ctx, lines))
}

func parse(ctx context.Context, lines []string) (numbers []int) {
	_, span := spanscope.Start(ctx, "parse")
	defer span.End()
	for _, line := range lines {
		number, _ := strconv.Atoi(line)
		numbers = append(numbers, number)
	}
	return numbers
}

func addUp(ctx context.Context, numbers []int) (sum int) {
	_, span := spanscope.Start(ctx, "addUp")
	defer span.End()
	for _, number := range numbers {
		sum += number
	}
	return sum
}
