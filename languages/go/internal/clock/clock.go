// Package clock tells the time of the events.
package clock

import (
	"os"
	"sync/atomic"
	"time"
)

// Fake is for tests: time passes only in Advance.
var Fake = os.Getenv("SPANSCOPE_FAKE_CLOCK") == "1"

var (
	begin = time.Now()
	fake  atomic.Uint64
)

// Now returns nanoseconds since the program began.
func Now() uint64 {
	if Fake {
		return fake.Load()
	}
	return uint64(time.Since(begin))
}

// Advance lets the fake clock go on.
func Advance(nanoseconds uint64) {
	fake.Add(nanoseconds)
}
