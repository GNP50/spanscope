package clock

import "syscall"

// Processor returns the processor time that the process has used, in nanoseconds.
func Processor() (uint64, bool) {
	var created, exited, kernel, user syscall.Filetime
	process, err := syscall.GetCurrentProcess()
	if Fake || err != nil {
		return 0, false
	}
	if syscall.GetProcessTimes(process, &created, &exited, &kernel, &user) != nil {
		return 0, false
	}
	units := func(time syscall.Filetime) uint64 {
		return uint64(time.HighDateTime)<<32 | uint64(time.LowDateTime)
	}
	return (units(kernel) + units(user)) * 100, true
}
