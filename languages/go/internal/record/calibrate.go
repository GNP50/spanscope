package record

import (
	"encoding/binary"

	"github.com/GNP50/spanscope/languages/go/internal/clock"
	"github.com/GNP50/spanscope/languages/go/internal/engine"
	"github.com/GNP50/spanscope/languages/go/internal/wire"
)

const (
	calibrationRounds = 12
	// CalibrationCalls is how many calls each round of the calibration makes.
	CalibrationCalls = 400
)

// Measure finds what a call costs: inside of its own time, and to its caller. `calls` traces
// an empty function below the frame, `plain` does the same without tracing.
func Measure(plain func(), calls func(below *Frame)) (inner, outer uint64) {
	r := &recorder{isApart: true, block: make([]byte, blockSize)}
	s := &stream{id: r.newID(), recorder: r}
	below := &Frame{ID: 1, stream: s}
	least := [2]uint64{1 << 62, 1 << 62}
	for range calibrationRounds {
		start := clock.Now()
		plain()
		expected := clock.Now() - start
		s.top, r.at, r.current = below, 0, 0
		start = clock.Now()
		calls(below)
		total := clock.Now() - start
		var inside, started uint64
		for at := 0; at < r.at; at += recordSize {
			when := binary.LittleEndian.Uint64(r.block[at+24:])
			switch r.block[at] {
			case wire.KindStart:
				started = when
			case wire.KindEnd:
				inside += when - started
			}
		}
		least[0] = min(least[0], (inside-min(expected, inside))/CalibrationCalls)
		least[1] = min(least[1], (total-min(expected, total))/CalibrationCalls)
	}
	return least[0], least[1] - min(least[0], least[1])
}

// Count tells about a cache.
func Count(cache uint32, operation, amount uint64) {
	r := recorders[int(cache)%len(recorders)]
	r.mu.Lock()
	s := stream{recorder: r}
	s.put(wire.KindMemo, cache, operation, amount, clock.Now())
	r.mu.Unlock()
}

// Report runs the command that makes a report.
func Report(arguments []string) (output, errors string, success bool) {
	return engine.Report(arguments)
}
