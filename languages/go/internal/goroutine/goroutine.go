//go:build amd64 || arm64

// Package goroutine tells goroutines apart, for programs that are measured without a change:
// their functions have no context to say who called them.
package goroutine

// Supported is false where nobody wrote the few instructions below.
const Supported = true

// Current returns a number that no other goroutine has at the same time. It is the address
// that the runtime keeps in a register or in the memory of the thread.
func Current() uintptr
