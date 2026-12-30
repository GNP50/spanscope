// Package auto is what the command `spanscope run` puts into a program. Do not use it by hand.
package auto

import (
	"fmt"
	"log"
	"os"
	"os/signal"
	"sync"
	"syscall"

	"github.com/GNP50/spanscope/languages/go/internal/goroutine"
	"github.com/GNP50/spanscope/languages/go/internal/record"
)

// The innermost open call of every goroutine that has one.
const shards = 64

var open [shards]struct {
	sync.Mutex
	calls map[uintptr]*Call
	_     [40]byte
}

func innermost(id uintptr) (*Call, int) {
	// Goroutines lie at multiples of their size.
	shard := int(id>>7^id>>13) % shards
	open[shard].Lock()
	call := open[shard].calls[id]
	open[shard].Unlock()
	return call, shard
}

func setInnermost(id uintptr, shard int, call *Call) {
	open[shard].Lock()
	if call == nil {
		delete(open[shard].calls, id)
	} else {
		if open[shard].calls == nil {
			open[shard].calls = map[uintptr]*Call{}
		}
		open[shard].calls[id] = call
	}
	open[shard].Unlock()
}

// Place is a function of the program.
type Place struct {
	Name string
	File string
	Line int
	once sync.Once
	site *record.Site
}

// Call is one call of a function.
type Call struct {
	frame     record.Frame
	below     *Call
	goroutine uintptr
	shard     int
}

// Enter begins a call.
func Enter(place *Place) *Call { return enter(place, 0) }

func enter(place *Place, flags uint32) *Call {
	if !record.Ready() {
		return nil
	}
	place.once.Do(func() { place.site = record.SiteAt(place.Name, place.File, place.Line, nil) })
	if !place.site.IsValid() {
		return nil
	}
	id := goroutine.Current()
	below, shard := innermost(id)
	call := &Call{below: below, goroutine: id, shard: shard}
	var parent *record.Frame
	if below != nil {
		parent = &below.frame
	}
	setInnermost(id, shard, call)
	call.frame.Start(place.site, parent, flags)
	return call
}

// Leave ends it. It is deferred, so it also sees a panic, which goes on.
func (c *Call) Leave() {
	if c == nil {
		return
	}
	if reason := recover(); reason != nil {
		c.leave(record.Cancelled)
		panic(reason)
	}
	c.leave(0)
}

func (c *Call) leave(flags uint32) {
	c.frame.End(flags)
	setInnermost(c.goroutine, c.shard, c.below)
}

// Fork comes before a statement `go`, in the goroutine that has it.
func Fork() *record.Fork {
	if !record.Ready() {
		return nil
	}
	call, _ := innermost(goroutine.Current())
	if call == nil {
		return nil
	}
	return call.frame.Fork()
}

// Attach begins the new goroutine. The function it returns ends it.
func Attach(fork *record.Fork) func() {
	if fork == nil {
		return func() {}
	}
	id := goroutine.Current()
	_, shard := innermost(id)
	bottom := &Call{goroutine: id, shard: shard}
	fork.Attach(&bottom.frame)
	setInnermost(id, shard, bottom)
	return func() {
		setInnermost(id, shard, nil)
		fork.Detach(&bottom.frame)
	}
}

// Main begins the function main of the program, a run of its own. The function it returns
// ends it and writes the profile. A program that handles signals ends by itself.
func Main(place *Place, handlesSignals bool) func() {
	if !goroutine.Supported {
		record.Warn("programs cannot be measured without marks on this processor")
		return func() {}
	}
	call := enter(place, record.Root)
	mainCall = call
	if !handlesSignals {
		signals := make(chan os.Signal, 1)
		signal.Notify(signals, os.Interrupt, syscall.SIGTERM)
		go func() {
			received := <-signals
			finish(nil)
			if received == syscall.SIGTERM {
				os.Exit(143)
			}
			os.Exit(130)
		}()
	}
	return func() {
		if reason := recover(); reason != nil {
			finish(call)
			panic(reason)
		}
		finish(call)
	}
}

var (
	mainCall *Call
	last     sync.Mutex
)

func finish(call *Call) {
	last.Lock()
	defer last.Unlock()
	if call != nil {
		call.leave(0)
	}
	if !record.Ready() {
		return
	}
	if _, err := record.Flush(); err != nil {
		record.Warn("could not write the profile: " + err.Error())
	}
}

// Exit replaces os.Exit, which skips deferred calls.
func Exit(code int) {
	finish(mainCall)
	os.Exit(code)
}

// Fatal, Fatalf, and Fatalln replace those of the package log, for the same reason.
func Fatal(values ...any) { fatal(fmt.Sprint(values...)) }

func Fatalf(format string, values ...any) { fatal(fmt.Sprintf(format, values...)) }

func Fatalln(values ...any) { fatal(fmt.Sprintln(values...)) }

func fatal(text string) {
	_ = log.Output(3, text)
	Exit(1)
}

func init() {
	place := &Place{Name: "spanscope.calibrate"}
	record.SetCalibration(func() (uint64, uint64) {
		place.once.Do(func() { place.site = record.SiteAt(place.Name, "", 0, nil) })
		id := goroutine.Current()
		_, shard := innermost(id)
		plain := func() {
			for range record.CalibrationCalls {
				empty()
			}
		}
		return record.Measure(plain, func(below *record.Frame) {
			for range record.CalibrationCalls {
				call := &Call{goroutine: id, shard: shard}
				_, _ = innermost(id)
				setInnermost(id, shard, call)
				call.frame.Start(place.site, below, 0)
				func() { defer call.Leave() }()
			}
		})
	})
}

//go:noinline
func empty() {}
