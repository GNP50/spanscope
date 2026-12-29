// The scenarios of conformance/scenarios/, written the usual way for Go.
package main

import (
	"context"
	"fmt"
	"math"
	"os"
	"strings"

	spanscope "github.com/GNP50/spanscope/languages/go"
	"github.com/GNP50/spanscope/languages/go/internal/clock"
)

var advance = clock.Advance

func nested(ctx context.Context) {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	advance(100)
	for range 3 {
		nestedParse(ctx)
	}
	func() {
		_, span := spanscope.Start(ctx, "report")
		defer span.End()
		advance(400)
	}()
	advance(7)
}

func nestedParse(ctx context.Context) {
	ctx, span := spanscope.Start(ctx, "parse", spanscope.Tags("text", "cpu"))
	defer span.End()
	advance(200)
	nestedToken(ctx)
	nestedToken(ctx)
}

func nestedToken(ctx context.Context) {
	_, span := spanscope.Start(ctx, "token")
	defer span.End()
	advance(50)
}

func recursion(ctx context.Context) {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	recursionVisit(ctx, 40)
	recursionVisit(ctx, 2)
}

func recursionVisit(ctx context.Context, depth int) {
	ctx, span := spanscope.Start(ctx, "visit")
	defer span.End()
	advance(10)
	if depth > 1 {
		recursionVisit(ctx, depth-1)
	}
	advance(1)
}

func errors(ctx context.Context) {
	errorsRun(ctx, true)
	defer func() { _ = recover() }()
	errorsRun(ctx, false)
}

func errorsRun(ctx context.Context, isCaught bool) {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	advance(10)
	func() {
		if isCaught {
			defer func() { _ = recover() }()
		}
		errorsOuter(ctx)
	}()
	advance(10)
}

func errorsOuter(ctx context.Context) {
	ctx, span := spanscope.Start(ctx, "outer")
	defer span.End()
	advance(20)
	errorsInner(ctx)
	advance(1_000)
}

func errorsInner(ctx context.Context) {
	_, span := spanscope.Start(ctx, "inner")
	defer span.End()
	advance(30)
	panic("expected")
}

func metrics(ctx context.Context) {
	for number := range 3 {
		metricsRun(ctx, number)
	}
}

func metricsRun(ctx context.Context, number int) {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	span.Metric("rows", float64(10*number))
	span.Metric("ratio", 0.5)
	span.Metric("invalid", math.NaN())
	span.Attribute("source", "csv")
	span.Attribute("città", "Milano")
	metricsInside(ctx)
	if number == 0 {
		span.Outcome("empty")
	} else {
		span.Outcome("ok")
	}
	advance(10)
}

func metricsInside(ctx context.Context) {
	_, span := spanscope.Start(ctx, "inside")
	defer span.End()
	advance(10)
	span.Metric("ratio", 0.75)
	span.Attribute("long", strings.Repeat("x", 5_000))
}

func growth(ctx context.Context) {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	for _, size := range []int{8, 16, 32, 64, 128, 256} {
		for range 3 {
			growthSearch(ctx, size)
		}
	}
}

func growthSearch(ctx context.Context, size int) {
	_, span := spanscope.Start(ctx, "search", spanscope.Size(size))
	defer span.End()
	advance(uint64(100 * size * size))
}

func repeated(ctx context.Context) {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	for call := range 30 {
		repeatedEta(ctx, 1.5, call%3)
	}
}

func repeatedEta(ctx context.Context, length float64, rate int) (out float64) {
	_, span := spanscope.Start(ctx, "eta", spanscope.Arguments(length, rate))
	defer span.End(spanscope.Result(&out))
	advance(1_000)
	return length * float64(rate)
}

func inconsistent(ctx context.Context) {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	for call := range 20 {
		inconsistentNextID(ctx, "order", call)
	}
}

func inconsistentNextID(ctx context.Context, kind string, counter int) (out string) {
	_, span := spanscope.Start(ctx, "next_id", spanscope.Arguments(kind))
	defer span.End(spanscope.Result(&out))
	advance(1_000)
	return fmt.Sprintf("%s-%d", kind, counter)
}

func numbers(start int) (found []float64) {
	for at := range 8 {
		found = append(found, float64(start*10+at))
	}
	return found
}

func parallel(ctx context.Context) {
	for number := 1; number < 13; number++ {
		parallelRun(ctx, numbers(number))
	}
}

func parallelRun(ctx context.Context, order []float64) {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	advance(10)
	stock := parallelStock(ctx, order)
	rates := parallelRates(ctx, order)
	parallelCombine(ctx, stock, rates)
	advance(10)
}

func parallelStock(ctx context.Context, order []float64) (out []float64) {
	_, span := spanscope.Start(ctx, "stock", spanscope.Reads("order", order))
	defer span.End(spanscope.Result(&out))
	advance(4_000)
	for _, value := range order {
		out = append(out, value+1)
	}
	return out
}

func parallelRates(ctx context.Context, order []float64) (out []float64) {
	_, span := spanscope.Start(ctx, "rates", spanscope.Reads("order", order))
	defer span.End(spanscope.Result(&out))
	advance(3_000)
	for _, value := range order {
		out = append(out, value*2)
	}
	return out
}

func parallelCombine(ctx context.Context, stock, rates []float64) (out []float64) {
	_, span := spanscope.Start(ctx, "combine",
		spanscope.Reads("stock", stock), spanscope.Reads("rates", rates))
	defer span.End(spanscope.Result(&out))
	advance(1_000)
	for at := range stock {
		out = append(out, stock[at]*rates[at])
	}
	return out
}

func conflict(ctx context.Context) {
	for number := 1; number < 13; number++ {
		conflictRun(ctx, numbers(number))
	}
}

func conflictRun(ctx context.Context, totals []float64) {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	conflictAdd(ctx, totals)
	conflictScale(ctx, totals)
}

func conflictAdd(ctx context.Context, totals []float64) {
	_, span := spanscope.Start(ctx, "add", spanscope.Updates("totals", totals))
	defer span.End()
	advance(2_000)
	for at := range totals {
		totals[at]++
	}
}

func conflictScale(ctx context.Context, totals []float64) {
	_, span := spanscope.Start(ctx, "scale", spanscope.Updates("totals", totals))
	defer span.End()
	advance(2_000)
	for at := range totals {
		totals[at] *= 3
	}
}

func threads(ctx context.Context) {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	advance(100)
	for range 2 {
		spanscope.Go(ctx, threadsLoad).Wait()
		advance(50)
	}
}

func threadsLoad(ctx context.Context) {
	_, span := spanscope.Start(ctx, "load")
	defer span.End()
	advance(300)
}

func asyncInterleaved(ctx context.Context) {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	advance(10)
	group, ctx := spanscope.NewGroup(ctx)
	stopped := make(chan bool)
	// They run one at a time, in the order in which they stopped.
	var waiting []chan bool
	for steps := 1; steps <= 2; steps++ {
		group.Go(func(ctx context.Context) error {
			interleavedLoad(ctx, steps, func() {
				mine := make(chan bool)
				waiting = append(waiting, mine)
				stopped <- true
				<-mine
			})
			stopped <- true
			return nil
		})
		<-stopped
	}
	for len(waiting) > 0 {
		next := waiting[0]
		waiting = waiting[1:]
		next <- true
		<-stopped
	}
	_ = group.Wait()
	advance(10)
}

func interleavedLoad(ctx context.Context, steps int, pause func()) {
	ctx, span := spanscope.Start(ctx, "load")
	defer span.End()
	advance(100)
	for range steps {
		pause()
		interleavedParse(ctx)
	}
}

func interleavedParse(ctx context.Context) {
	_, span := spanscope.Start(ctx, "parse")
	defer span.End()
	advance(40)
}

func cancelled(ctx context.Context) {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	advance(10)
	stoppable, stop := context.WithCancel(ctx)
	isWaiting := make(chan bool)
	task := spanscope.Go(stoppable, func(ctx context.Context) { _ = cancelledWait(ctx, isWaiting) })
	<-isWaiting
	advance(500)
	stop()
	task.Wait()
	advance(10)
}

func cancelledWait(ctx context.Context, isWaiting chan bool) (err error) {
	ctx, span := spanscope.Start(ctx, "wait")
	defer span.EndErr(&err)
	advance(100)
	isWaiting <- true
	<-ctx.Done()
	return ctx.Err()
}

// Cart is followed from call to call.
type Cart struct {
	id    int `spanscope:"id"`
	items []int
	total int
}

func objects(ctx context.Context) {
	for range 2 {
		objectsRun(ctx, []*Cart{{id: 7, items: []int{7, 20, 30}}, {id: 8, items: []int{8, 20, 30}}})
	}
}

func objectsRun(ctx context.Context, carts []*Cart) {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	for _, cart := range carts {
		objectsAudit(ctx, cart)
		objectsReprice(ctx, cart)
		objectsReprice(ctx, cart)
		objectsAudit(ctx, cart)
	}
}

func objectsReprice(ctx context.Context, cart *Cart) {
	_, span := spanscope.Start(ctx, "reprice", spanscope.Track(cart))
	defer span.End()
	advance(200)
	cart.total = 0
	for _, item := range cart.items {
		cart.total += item
	}
}

func objectsAudit(ctx context.Context, cart *Cart) bool {
	_, span := spanscope.Start(ctx, "audit", spanscope.Track(cart))
	defer span.End()
	advance(100)
	return cart.total > 0
}

var squares = spanscope.NewMemo[int, int]("square", spanscope.MaxEntries(2))

func memo(ctx context.Context) {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	sum := 0
	for _, value := range []int{1, 1, 2, 3, 3, 2, 1} {
		sum += memoSquare(ctx, value)
	}
	fmt.Println(sum)
}

func memoSquare(ctx context.Context, value int) int {
	ctx, span := spanscope.Start(ctx, "square")
	defer span.End()
	result, _ := squares.Get(ctx, value, func() (int, error) {
		advance(1_000)
		return value * value, nil
	})
	return result
}

func sampling(ctx context.Context) {
	for range 40 {
		samplingRun(ctx)
	}
}

func samplingRun(ctx context.Context) {
	ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
	defer span.End()
	advance(10)
	samplingInside(ctx)
}

func samplingInside(ctx context.Context) {
	_, span := spanscope.Start(ctx, "inside")
	defer span.End()
	advance(10)
}

func disabled(ctx context.Context) {
	values := []int{1, 2, 3, 4, 5, 6, 7, 8, 9, 10}
	fmt.Println(disabledRun(ctx, values))
}

func disabledRun(ctx context.Context, values []int) (sum int) {
	ctx, span := spanscope.Start(ctx, "run",
		spanscope.Root(), spanscope.Size(len(values)), spanscope.Arguments(values))
	defer span.End(spanscope.Result(&sum))
	span.Metric("values", float64(len(values)))
	for _, value := range values {
		sum += disabledSquare(ctx, value)
	}
	return sum
}

func disabledSquare(ctx context.Context, value int) (out int) {
	ctx, span := spanscope.Start(ctx, "square", spanscope.Reads("value", value))
	defer span.End(spanscope.Result(&out))
	out, _ = disabledSquares.Get(ctx, value, func() (int, error) { return value * value, nil })
	return out
}

var disabledSquares = spanscope.NewMemo[int, int]("square")

func main() {
	scenarios := map[string]func(context.Context){
		"nested": nested, "recursion": recursion, "errors": errors, "metrics": metrics,
		"growth": growth, "repeated": repeated, "inconsistent": inconsistent,
		"parallel": parallel, "conflict": conflict, "threads": threads,
		"async_interleaved": asyncInterleaved, "cancelled": cancelled, "objects": objects,
		"memo": memo, "sampling": sampling, "disabled": disabled,
	}
	err := spanscope.Init(spanscope.Program("conformance"), spanscope.SubtractOverhead(false))
	if err != nil {
		panic(err)
	}
	scenarios[os.Args[1]](context.Background())
	if _, err := spanscope.Flush(); err != nil {
		panic(err)
	}
}
