package record

import (
	"sync"

	"github.com/GNP50/spanscope/languages/go/internal/clock"
	"github.com/GNP50/spanscope/languages/go/internal/wire"
)

// stream is what one goroutine does, in order. When it is done, the next goroutine goes on with
// the same stream, so there are never more than goroutines at the same time.
type stream struct {
	id       uint64
	recorder *recorder
	// The innermost open frame. Guarded by the lock of the recorder.
	top *Frame
}

var idle struct {
	mu      sync.Mutex
	streams []*stream
}

// newStream returns a stream with its recorder locked.
func newStream() *stream {
	idle.mu.Lock()
	if last := len(idle.streams) - 1; last >= 0 {
		s := idle.streams[last]
		idle.streams = idle.streams[:last]
		idle.mu.Unlock()
		s.recorder.mu.Lock()
		return s
	}
	idle.mu.Unlock()
	r := recorders[int(chosen.Add(1))%len(recorders)]
	r.mu.Lock()
	return &stream{id: r.newID(), recorder: r}
}

func (s *stream) release() {
	idle.mu.Lock()
	idle.streams = append(idle.streams, s)
	idle.mu.Unlock()
}

// Frame is an open call, or the call that work in another goroutine belongs to.
type Frame struct {
	// ID is the number of the call that calls started below it name as their parent.
	ID     uint64
	stream *stream
	below  *Frame
	// The attachment that ends with this frame.
	attachment uint64
	spawn      uint64
	isRoot     bool
	hasEnded   bool
	// It is the outermost of its stream.
	isFirst bool
	isAsync bool
}

// Start begins a call of `site`. Without a parent it is the first one of its goroutine.
func (f *Frame) Start(site *Site, parent *Frame, flags uint32) {
	var s *stream
	var above uint64
	if parent != nil {
		s = parent.stream
		s.recorder.mu.Lock()
		switch {
		case parent.hasEnded:
			// Work that outlives its caller is on its own.
			s.recorder.mu.Unlock()
			s = nil
		case s.top != parent:
			// Someone else uses this context: most likely a goroutine started with `go`.
			spawn := s.fork(parent.ID)
			s.recorder.mu.Unlock()
			f.attach(spawn)
			f.spawn = spawn.id
			s, above = f.stream, parent.ID
			s.recorder.mu.Lock()
		default:
			above = parent.ID
		}
	}
	if s == nil {
		s = newStream()
		f.isFirst = true
	}
	f.ID, f.stream, f.below = s.recorder.newID(), s, s.top
	if flags&Root != 0 {
		f.isRoot = true
		s.processor()
	}
	s.top = f
	s.put(wire.KindStart|flags, site.id, f.ID, above, clock.Now())
	s.recorder.mu.Unlock()
}

// End ends the call, once. It returns whether this did it.
func (f *Frame) End(flags uint32) bool {
	at := clock.Now()
	s := f.stream
	s.recorder.mu.Lock()
	defer s.recorder.mu.Unlock()
	if f.hasEnded {
		return false
	}
	f.hasEnded = true
	if f.isRoot {
		s.processor()
	}
	s.put(wire.KindEnd|flags, 0, f.ID, 0, at)
	f.leave(at)
	return true
}

// leave takes the frame from the stream, and gives the stream back with its first frame.
func (f *Frame) leave(at uint64) {
	s := f.stream
	for s.top != nil && s.top.hasEnded {
		s.top = s.top.below
	}
	if f.attachment != 0 {
		s.put(wire.KindDetach|last, 0, f.attachment, 0, at)
	}
	if f.spawn != 0 {
		s.put(wire.KindRelease, 0, f.spawn, 0, at)
	}
	if f.isFirst {
		s.top = nil
		s.release()
	}
}

func (s *stream) processor() {
	if used, ok := clock.Processor(); ok {
		s.put(wire.KindProcessor, 0, 0, used, clock.Now())
	}
}

// StartSteps begins a call that runs only between Resume and Suspend.
func (f *Frame) StartSteps(site *Site, parent *Frame, flags uint32) {
	f.Start(site, parent, flags|Async)
	f.isAsync = true
	s := f.stream
	s.recorder.mu.Lock()
	s.top = f.below
	s.recorder.mu.Unlock()
}

// Resume lets the call of an iterator run.
func (f *Frame) Resume() {
	s := f.stream
	s.recorder.mu.Lock()
	f.below = s.top
	s.top = f
	s.put(wire.KindResume, 0, f.ID, 0, clock.Now())
	s.recorder.mu.Unlock()
}

// Suspend stops it. What runs until Resume belongs to its caller.
func (f *Frame) Suspend() {
	at := clock.Now()
	s := f.stream
	s.recorder.mu.Lock()
	s.top = f.below
	s.put(wire.KindSuspend, 0, f.ID, 0, at)
	s.recorder.mu.Unlock()
}

// Event writes one event about the call while it is open.
func (f *Frame) Event(head uint32, site uint32, value uint64) {
	s := f.stream
	s.recorder.mu.Lock()
	if !f.hasEnded {
		s.put(head, site, f.ID, value, clock.Now())
	}
	s.recorder.mu.Unlock()
}

// Payload writes one event with text or a value.
func (f *Frame) Payload(head uint32, site uint32, content []byte) {
	s := f.stream
	s.recorder.mu.Lock()
	if !f.hasEnded {
		s.putPayload(head, site, f.ID, content)
	}
	s.recorder.mu.Unlock()
}

// Worked says that reading data took the time since `start`, which is no work of the call.
func (f *Frame) Worked(start uint64) {
	if spent := clock.Now() - start; spent > 0 {
		f.Event(wire.KindOverhead, 0, spent)
	}
}

// Fork is work that begins elsewhere, or has begun.
type Fork struct {
	id         uint64
	parent     uint64
	recorder   *recorder
	generation uint64
	// Where the work ended.
	end           *recorder
	endGeneration uint64
}

// fork announces work below the call `parent`. The caller holds the lock.
func (s *stream) fork(parent uint64) *Fork {
	r := s.recorder
	id := r.newID()
	s.put(wire.KindSpawn, 0, id, parent, clock.Now())
	return &Fork{id: id, parent: parent, recorder: r, generation: r.generation}
}

// Fork announces work that another goroutine will do for this call.
func (f *Frame) Fork() *Fork {
	r := f.stream.recorder
	r.mu.Lock()
	defer r.mu.Unlock()
	if f.hasEnded {
		return nil
	}
	return f.stream.fork(f.ID)
}

// attach makes the frame the bottom of a new stream that belongs to `fork`.
func (f *Frame) attach(fork *Fork) {
	s := newStream()
	r := s.recorder
	if r != fork.recorder {
		// The engine must know the start of the work before the work.
		r.mu.Unlock()
		fork.recorder.submitted(fork.generation)
		r.mu.Lock()
	}
	f.stream, f.isFirst = s, true
	f.attachment = r.newID()
	bottom := &Frame{ID: fork.parent, stream: s}
	s.top = bottom
	s.put(wire.KindAttach, 0, f.attachment, fork.id, clock.Now())
	r.mu.Unlock()
}

// Attach makes `f` the frame below which the calls of the work start.
func (fork *Fork) Attach(f *Frame) {
	f.attach(fork)
	f.ID = fork.parent
	f.stream.top = f
}

// Detach ends the work. Its frame is of no use afterwards.
func (fork *Fork) Detach(f *Frame) {
	at := clock.Now()
	r := f.stream.recorder
	r.mu.Lock()
	if !f.hasEnded {
		f.hasEnded = true
		f.leave(at)
	}
	fork.end, fork.endGeneration = r, r.generation
	r.mu.Unlock()
}

// Join says that the call has waited for the end of the work.
func (f *Frame) Join(fork *Fork) {
	r := f.stream.recorder
	if fork.end != nil && fork.end != r {
		fork.end.submitted(fork.endGeneration)
	}
	r.mu.Lock()
	if !f.hasEnded {
		at := clock.Now()
		f.stream.put(wire.KindJoin, 0, fork.id, fork.parent, at)
		f.stream.put(wire.KindRelease, 0, fork.id, 0, at)
	}
	r.mu.Unlock()
}

// IsOpen returns whether the frame is still open.
func (f *Frame) IsOpen() bool {
	f.stream.recorder.mu.Lock()
	defer f.stream.recorder.mu.Unlock()
	return !f.hasEnded
}
