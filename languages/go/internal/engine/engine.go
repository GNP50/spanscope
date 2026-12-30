// Package engine calls the library that collects events and writes profiles.
package engine

import "errors"

// ErrUnavailable says that this program was built without the library.
var ErrUnavailable = errors.New("built without cgo or for a platform without the spanscope library")

// Config has the settings that were made in the program. The library finds the others.
type Config struct {
	OriginNs         uint64
	Output           *string
	Format           *uint
	SampleRate       *float64
	MaxRoots         *uint32
	SubtractOverhead *bool
	Overwrite        *bool
	Program          *string
	Version          *string
	GitSha           *string
}
