// Package spanscope finds out which functions make a program slow, and why.
//
//	func Run(ctx context.Context, rows []string) {
//		ctx, span := spanscope.Start(ctx, "run", spanscope.Root())
//		defer span.End()
//		for _, row := range rows {
//			parse(ctx, row)
//		}
//	}
//
//	func main() {
//		defer spanscope.Flush()
//		Run(context.Background(), rows)
//	}
//
// The profile, spanscope.json, is written by [Flush]. The command
//
//	go run github.com/GNP50/spanscope/languages/go/cmd/spanscope report spanscope.json --open
//
// shows it. Every function works on a nil [Span] too, so a program runs unchanged when
// nothing is recorded: with SPANSCOPE_ENABLED=0, or when it was built without cgo.
package spanscope

import (
	"errors"

	"github.com/GNP50/spanscope/languages/go/internal/engine"
	"github.com/GNP50/spanscope/languages/go/internal/record"
)

// Version is that of this package.
const Version = record.Version

// ErrStarted is what [Init] returns when something was recorded before.
var ErrStarted = record.ErrStarted

// Format is how the profile is written.
type Format uint

const (
	// JSON is the default.
	JSON Format = iota + 1
	// Gzip is JSON, compressed.
	Gzip
	// Text is a summary to read in a terminal.
	Text
)

// Setting is an argument of [Init].
type Setting func(*engine.Config)

// Output sets the file of the profile, spanscope.json if left out.
func Output(path string) Setting { return func(c *engine.Config) { c.Output = &path } }

// OutputFormat sets how the profile is written.
func OutputFormat(format Format) Setting {
	return func(c *engine.Config) {
		number := uint(format)
		c.Format = &number
	}
}

// SampleRate sets the share of runs that are kept, from 0 to 1.
func SampleRate(rate float64) Setting { return func(c *engine.Config) { c.SampleRate = &rate } }

// MaxRoots sets how many runs are kept with all their details.
func MaxRoots(count uint32) Setting { return func(c *engine.Config) { c.MaxRoots = &count } }

// SubtractOverhead sets whether the cost of tracing is left out of exclusive times.
func SubtractOverhead(yes bool) Setting {
	return func(c *engine.Config) { c.SubtractOverhead = &yes }
}

// Overwrite sets whether an existing file is replaced.
func Overwrite(yes bool) Setting { return func(c *engine.Config) { c.Overwrite = &yes } }

// Program sets the name of the program in the profile.
func Program(name string) Setting { return func(c *engine.Config) { c.Program = &name } }

// ProgramVersion sets the version of the program in the profile.
func ProgramVersion(version string) Setting {
	return func(c *engine.Config) { c.Version = &version }
}

// GitSHA sets the revision of the program in the profile.
func GitSHA(revision string) Setting { return func(c *engine.Config) { c.GitSha = &revision } }

// Init sets what is recorded and where it goes. Only needed for other than the defaults.
//
// Call it once, before the first [Start]. What is left out comes from environment variables
// such as SPANSCOPE_OUTPUT, then from the defaults.
func Init(settings ...Setting) error {
	if !record.Enabled {
		return nil
	}
	var config engine.Config
	for _, set := range settings {
		set(&config)
	}
	return record.Start(config)
}

// Flush writes the profile of everything recorded until now and returns its path, which is
// empty in a program that collects nothing. Go tells no
// package when a program ends, so call it at the end of main:
//
//	defer spanscope.Flush()
//
// os.Exit and log.Fatal skip deferred calls: call Flush before them.
func Flush() (string, error) {
	return record.Flush()
}

// Report writes the report of a profile, with the options of the command `spanscope report`,
// and returns the path of the page.
func Report(profile string, options ...string) (string, error) {
	output, message, success := record.Report(append([]string{profile}, options...))
	if !success {
		return "", errors.New(message)
	}
	return output, nil
}
