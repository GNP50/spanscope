package record

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"strings"
	"sync"
	"sync/atomic"
	"unsafe"

	"github.com/GNP50/spanscope/languages/go/internal/clock"
	"github.com/GNP50/spanscope/languages/go/internal/engine"
)

// Version is that of the package.
const Version = "0.1.0"

// Enabled is false with SPANSCOPE_ENABLED=0. Then nothing is loaded or recorded.
var Enabled = !regexp.MustCompile(`(?i)^\s*(0|false|off)\s*$`).MatchString(os.Getenv("SPANSCOPE_ENABLED"))

var (
	isCollecting atomic.Bool
	hasStarted   atomic.Bool
	starting     sync.Mutex
	calibration  func() (inner, outer uint64)
)

// ErrStarted says that the settings come too late.
var ErrStarted = errors.New("spanscope already collects: call Init before the first Start")

// SetCalibration gives the function that measures what tracing costs.
func SetCalibration(measure func() (inner, outer uint64)) { calibration = measure }

// Ready returns whether events are recorded, and starts that at the first call.
func Ready() bool {
	return isCollecting.Load() || (!hasStarted.Load() && begin())
}

func begin() bool {
	if !Enabled {
		hasStarted.Store(true)
		return false
	}
	if err := Start(engine.Config{}); err != nil && !errors.Is(err, ErrStarted) {
		Warn(err.Error() + "; the program runs without a profile")
	}
	return isCollecting.Load()
}

// Warn tells the person who runs the program.
func Warn(message string) { fmt.Fprintf(os.Stderr, "spanscope: %s\n", message) }

// Start begins the collection.
func Start(config engine.Config) error {
	starting.Lock()
	defer starting.Unlock()
	if hasStarted.Load() {
		return ErrStarted
	}
	if config.Program == nil {
		name := strings.TrimSuffix(filepath.Base(os.Args[0]), ".exe")
		config.Program = &name
	}
	if !clock.Fake {
		config.OriginNs = clock.Now()
	}
	defer hasStarted.Store(true)
	if err := engine.Start(config, Version); err != nil {
		return err
	}
	prepare()
	if !clock.Fake && calibration != nil {
		engine.Calibrate(calibration())
	}
	isCollecting.Store(true)
	return nil
}

// Flush writes everything recorded until now. Without a collection it does nothing: a program
// that runs without a profile was told why.
func Flush() (string, error) {
	if !Ready() {
		return "", nil
	}
	for _, r := range recorders {
		r.mu.Lock()
		r.submit()
		r.mu.Unlock()
	}
	return engine.Flush(clock.Now())
}

// Site is a place in the code. One name is one place.
type Site struct {
	name    string
	id      uint32
	isValid bool
}

// IsValid is false when the engine accepts no more names.
func (s *Site) IsValid() bool { return s != nil && s.isValid }

var (
	sites sync.Map
	names sync.Map
	// The sites by the address of their name, which is a constant of the program.
	fast [1024]atomic.Pointer[Site]
)

// SiteOf returns the place called `name`. The function `skip` callers above is where it is.
func SiteOf(name string, tags []string, skip int) *Site {
	address := uintptr(unsafe.Pointer(unsafe.StringData(name)))
	slot := &fast[(address^address>>10)%uintptr(len(fast))]
	if found := slot.Load(); found != nil && found.name == name {
		return found
	}
	found, ok := sites.Load(name)
	if !ok {
		_, file, line, _ := runtime.Caller(skip + 1)
		found = SiteAt(name, file, line, tags)
	}
	slot.Store(found.(*Site))
	return found.(*Site)
}

// SiteAt is SiteOf for a function whose place is known.
func SiteAt(name, file string, line int, tags []string) *Site {
	found, ok := sites.Load(name)
	if !ok {
		found, _ = sites.LoadOrStore(name, NewSite(name, file, line, tags))
	}
	return found.(*Site)
}

// NewSite registers a place that is known already.
func NewSite(name, file string, line int, tags []string) *Site {
	id, err := engine.Site(name, file, line, tags)
	return &Site{name: name, id: id, isValid: err == nil}
}

// Name returns the number of the name of a metric, a datum, or a cache.
func Name(text string) (uint32, bool) {
	if found, ok := names.Load(text); ok {
		return found.(uint32), true
	}
	id, err := engine.Intern(text)
	if err != nil {
		return 0, false
	}
	names.Store(text, id)
	return id, true
}
