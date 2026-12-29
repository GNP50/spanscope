//go:build cgo && ((linux && (amd64 || arm64)) || (darwin && (amd64 || arm64)) || (windows && amd64))

package engine

import (
	"errors"
	"fmt"
	"runtime"
	"strings"
	"unsafe"

	ffi "github.com/GNP50/spanscope/languages/go/internal/ffi"
	"github.com/GNP50/spanscope/languages/go/internal/wire"
)

// caught turns a panic of the library into an error. The program goes on without a profile.
func caught(err *error) {
	if reason := recover(); reason != nil {
		*err = fmt.Errorf("the spanscope library failed: %v", reason)
	}
}

// Start begins the collection.
func Start(config Config, packageVersion string) (err error) {
	defer caught(&err)
	if version := ffi.ContractVersion(); version != wire.ContractVersion {
		return fmt.Errorf("the library speaks version %d of the event format, this package version %d",
			version, wire.ContractVersion)
	}
	threads := ffi.ParallelismThreads
	settings := ffi.Config{
		OriginNs:         config.OriginNs,
		Output:           config.Output,
		SampleRate:       config.SampleRate,
		MaxRoots:         config.MaxRoots,
		SubtractOverhead: config.SubtractOverhead,
		Overwrite:        config.Overwrite,
		Program:          config.Program,
		Version:          config.Version,
		GitSha:           config.GitSha,
	}
	if config.Format != nil {
		format := ffi.OutputFormat(*config.Format)
		settings.Format = &format
	}
	return plain(ffi.Start(settings, ffi.Runtime{
		Language:       "go",
		Version:        runtime.Version()[len("go"):],
		Package:        "github.com/GNP50/spanscope/languages/go",
		PackageVersion: packageVersion,
		Parallelism:    &threads,
	}))
}

// plain keeps only the text, without the names that UniFFI puts around it.
func plain(err error) error {
	if err == nil {
		return nil
	}
	for inner := errors.Unwrap(err); inner != nil; inner = errors.Unwrap(inner) {
		err = inner
	}
	kind, text, found := strings.Cut(err.Error(), ": ")
	if !found {
		text = kind
	}
	return errors.New(text)
}

// Site registers a place in the code.
func Site(name, file string, line int, tags []string) (id uint32, err error) {
	defer caught(&err)
	if tags == nil {
		tags = []string{}
	}
	return ffi.Site(name, file, uint32(line), tags)
}

// Intern registers a name.
func Intern(text string) (id uint32, err error) {
	defer caught(&err)
	return ffi.Intern(text)
}

// OpenTrack begins a sequence of blocks. The name is that of its own calls.
func OpenTrack(name string) (track uint32, err error) {
	defer caught(&err)
	return ffi.TrackOpen(&name)
}

// Submit hands over a block, which nobody may change until it returns.
func Submit(track uint32, block []byte) (err error) {
	defer caught(&err)
	if len(block) == 0 {
		return nil
	}
	err = ffi.SubmitAt(track, uint64(uintptr(unsafe.Pointer(&block[0]))), uint64(len(block)))
	runtime.KeepAlive(block)
	return err
}

// Lose counts events that were thrown away.
func Lose(events int) { ffi.Lose(uint64(events)) }

// Calibrate tells what tracing one call costs, inside of it and to its caller.
func Calibrate(inner, outer uint64) { ffi.Calibrate(inner, outer, inner, outer) }

// Flush writes the profile and returns its path.
func Flush(now uint64) (path string, err error) {
	defer caught(&err)
	path, err = ffi.Flush(nil, now)
	return path, plain(err)
}

// Report runs the command that makes a report.
func Report(arguments []string) (output, errors string, success bool) {
	result := ffi.Report(arguments)
	return result.Output, result.Errors, result.Success
}
