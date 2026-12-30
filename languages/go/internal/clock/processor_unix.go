//go:build unix

package clock

import "syscall"

// Processor returns the processor time that the process has used, in nanoseconds.
func Processor() (uint64, bool) {
	var usage syscall.Rusage
	if Fake || syscall.Getrusage(syscall.RUSAGE_SELF, &usage) != nil {
		return 0, false
	}
	return uint64(usage.Utime.Nano() + usage.Stime.Nano()), true
}
