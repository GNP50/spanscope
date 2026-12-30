package spanscope_ffi

// One static library for each platform, so that a program needs no other file.

// #cgo linux,amd64,!musl LDFLAGS: ${SRCDIR}/../../lib/linux-amd64/libspanscope_ffi.a
// #cgo linux,arm64,!musl LDFLAGS: ${SRCDIR}/../../lib/linux-arm64/libspanscope_ffi.a
// #cgo linux,amd64,musl LDFLAGS: ${SRCDIR}/../../lib/linux-amd64-musl/libspanscope_ffi.a
// #cgo linux,arm64,musl LDFLAGS: ${SRCDIR}/../../lib/linux-arm64-musl/libspanscope_ffi.a
// #cgo linux LDFLAGS: -lgcc_s -lm -ldl -lpthread
// #cgo darwin,amd64 LDFLAGS: ${SRCDIR}/../../lib/darwin-amd64/libspanscope_ffi.a
// #cgo darwin,arm64 LDFLAGS: ${SRCDIR}/../../lib/darwin-arm64/libspanscope_ffi.a
// #cgo darwin LDFLAGS: -liconv
// #cgo windows,amd64 LDFLAGS: ${SRCDIR}/../../lib/windows-amd64/libspanscope_ffi.a
// #cgo windows LDFLAGS: -lntdll -luserenv -lws2_32 -ldbghelp -lkernel32 -lsynchronization
import "C"
