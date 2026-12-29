package main

import (
	"context"
	"log"

	spanscope "github.com/GNP50/spanscope/languages/go"
)

func main() {
	err := spanscope.Init(
		spanscope.Output("checkout.json"),
		spanscope.SampleRate(0.5), // half of the runs
		spanscope.ProgramVersion("1.4.0"),
	)
	if err != nil {
		log.Fatal(err)
	}
	for range 10 {
		_, span := spanscope.Start(context.Background(), "run", spanscope.Root())
		span.End()
	}
	if _, err := spanscope.Flush(); err != nil {
		log.Fatal(err)
	}
}
