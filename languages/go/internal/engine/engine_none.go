//go:build !(cgo && ((linux && (amd64 || arm64)) || (darwin && (amd64 || arm64)) || (windows && amd64)))

package engine

// The same functions for a program without the library. It runs, and records nothing.

func Start(Config, string) error                         { return ErrUnavailable }
func Site(string, string, int, []string) (uint32, error) { return 0, ErrUnavailable }
func Intern(string) (uint32, error)                      { return 0, ErrUnavailable }
func OpenTrack(string) (uint32, error)                   { return 0, ErrUnavailable }
func Submit(uint32, []byte) error                        { return ErrUnavailable }
func Lose(int)                                           {}
func Calibrate(uint64, uint64)                           {}
func Flush(uint64) (string, error)                       { return "", ErrUnavailable }
func Report([]string) (output, errors string, ok bool) {
	return "", "spanscope: " + ErrUnavailable.Error() + "\n", false
}
