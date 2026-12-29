//go:build !unix && !windows

package clock

// Processor is not known here.
func Processor() (uint64, bool) { return 0, false }
