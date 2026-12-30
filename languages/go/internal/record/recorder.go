// Package record writes what happens into blocks and hands them to the engine.
//
// A program can have hundreds of thousands of goroutines, so none has a block of its own. A
// few recorders are shared. The events of one goroutine always go through the same recorder,
// which keeps them in order, and each group of them says which sequence it belongs to.
package record

import (
	"encoding/binary"
	"math"
	"runtime"
	"sync"
	"sync/atomic"

	"github.com/GNP50/spanscope/languages/go/internal/clock"
	"github.com/GNP50/spanscope/languages/go/internal/engine"
	"github.com/GNP50/spanscope/languages/go/internal/wire"
)

const (
	blockSize  = 64 << 10
	recordSize = wire.RecordSize
	// Of the number of a call, the upper bits name the recorder.
	recorderShift = 40
)

// Flags as they are in the head of a record, above the kind.
const (
	Root      = wire.FlagRoot << 8
	Cancelled = wire.FlagCancelled << 8
	Async     = wire.FlagAsync << 8
	Exit      = wire.FlagExit << 8
	More      = wire.FlagMore << 8
	payload   = wire.FlagPayload << 8
	last      = wire.FlagLast << 8
)

type recorder struct {
	mu    sync.Mutex
	block []byte
	at    int
	// The sequence that the last record belongs to, 0 at the start of a block.
	current uint64
	// How many blocks were handed over.
	generation uint64
	lastID     uint64
	name       string
	track      uint32
	isOpen     bool
	// Keeps the block instead of handing it over, to measure what tracing costs.
	isApart bool
	_       [64]byte // no recorder shares a line of the cache with another
}

var (
	recorders []*recorder
	chosen    atomic.Uint32
)

func prepare() {
	count := min(max(4*runtime.GOMAXPROCS(0), 4), 64)
	for number := range count {
		recorders = append(recorders, &recorder{lastID: uint64(number+1) << recorderShift})
	}
	// The first one is the sequence of the recorder itself, the only one with a name.
	idle.streams = append(idle.streams, &stream{recorder: recorders[0]})
	recorders[0].name = "main"
}

func (r *recorder) newID() uint64 {
	r.lastID++
	return r.lastID
}

// submit hands the block over. The caller holds the lock.
func (r *recorder) submit() {
	block := r.block[:r.at]
	r.at, r.current = 0, 0
	r.generation++
	r.send(block)
}

func (r *recorder) send(block []byte) {
	if r.isApart || len(block) == 0 {
		return
	}
	if !r.isOpen {
		track, err := engine.OpenTrack(r.name)
		if err != nil {
			return
		}
		r.track, r.isOpen = track, true
	}
	if engine.Submit(r.track, block) != nil {
		engine.Lose(len(block) / recordSize)
	}
}

// submitted makes sure that everything up to `generation` is known to the engine.
func (r *recorder) submitted(generation uint64) {
	r.mu.Lock()
	if r.generation == generation {
		r.submit()
	}
	r.mu.Unlock()
}

func write(to []byte, head uint32, site uint32, call, value, at uint64) {
	_ = to[recordSize-1]
	binary.LittleEndian.PutUint64(to, uint64(head)|uint64(site)<<32)
	binary.LittleEndian.PutUint64(to[8:], call)
	binary.LittleEndian.PutUint64(to[16:], value)
	binary.LittleEndian.PutUint64(to[24:], at)
}

// put appends one event. The caller holds the lock of the recorder.
func (s *stream) put(head uint32, site uint32, call, value, at uint64) {
	r := s.recorder
	// Room for the record that names the sequence as well.
	if r.at+2*recordSize > len(r.block) {
		s.makeRoom()
	}
	if r.current != s.id {
		write(r.block[r.at:], wire.KindStream, 0, s.id, 0, at)
		r.at += recordSize
		r.current = s.id
	}
	write(r.block[r.at:], head, site, call, value, at)
	r.at += recordSize
}

func (s *stream) makeRoom() {
	r := s.recorder
	if r.block == nil {
		r.block = make([]byte, blockSize)
		return
	}
	start := clock.Now()
	r.submit()
	// Handing over is no work of the function that filled the block.
	if spent := clock.Now() - start; spent > 0 && s.top != nil {
		s.put(wire.KindOverhead, 0, s.top.ID, spent, clock.Now())
	}
}

// putPayload appends an event with text or a value, filled up to whole records.
func (s *stream) putPayload(head uint32, site uint32, call uint64, content []byte) {
	r := s.recorder
	size := 2*recordSize + (len(content)+recordSize-1)/recordSize*recordSize
	if r.block == nil || r.at+size > len(r.block) {
		s.makeRoom()
	}
	if size > len(r.block)-2*recordSize {
		r.submit()
		usual := r.block
		r.block = make([]byte, size)
		s.fill(head, site, call, content)
		r.submit()
		r.block = usual
		return
	}
	s.fill(head, site, call, content)
}

func (s *stream) fill(head uint32, site uint32, call uint64, content []byte) {
	r := s.recorder
	s.put(head|payload, site, call, uint64(len(content)), clock.Now())
	r.at += copy(r.block[r.at:], content)
	for r.at%recordSize != 0 {
		r.block[r.at] = 0
		r.at++
	}
}

// Bits returns a number as metrics carry it.
func Bits(value float64) uint64 { return math.Float64bits(value) }
