//go:build !amd64 && !arm64

package goroutine

const Supported = false

func Current() uintptr { return 0 }
