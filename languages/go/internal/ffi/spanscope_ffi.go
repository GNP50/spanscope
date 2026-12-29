package spanscope_ffi

// #include <spanscope_ffi.h>
import "C"

import (
	"bytes"
	"encoding/binary"
	"fmt"
	"io"
	"math"
	"unsafe"
)

// This is needed, because as of go 1.24
// type RustBuffer C.RustBuffer cannot have methods,
// RustBuffer is treated as non-local type
type GoRustBuffer struct {
	inner C.RustBuffer
}

type RustBufferI interface {
	AsReader() *bytes.Reader
	Free()
	ToGoBytes() []byte
	Data() unsafe.Pointer
	Len() uint64
	Capacity() uint64
}

// C.RustBuffer fields exposed as an interface so they can be accessed in different Go packages.
// See https://github.com/golang/go/issues/13467
type ExternalCRustBuffer interface {
	Data() unsafe.Pointer
	Len() uint64
	Capacity() uint64
}

func RustBufferFromC(b C.RustBuffer) ExternalCRustBuffer {
	return GoRustBuffer{
		inner: b,
	}
}

func CFromRustBuffer(b ExternalCRustBuffer) C.RustBuffer {
	return C.RustBuffer{
		capacity: C.uint64_t(b.Capacity()),
		len:      C.uint64_t(b.Len()),
		data:     (*C.uchar)(b.Data()),
	}
}

func RustBufferFromExternal(b ExternalCRustBuffer) GoRustBuffer {
	return GoRustBuffer{
		inner: C.RustBuffer{
			capacity: C.uint64_t(b.Capacity()),
			len:      C.uint64_t(b.Len()),
			data:     (*C.uchar)(b.Data()),
		},
	}
}

func (cb GoRustBuffer) Capacity() uint64 {
	return uint64(cb.inner.capacity)
}

func (cb GoRustBuffer) Len() uint64 {
	return uint64(cb.inner.len)
}

func (cb GoRustBuffer) Data() unsafe.Pointer {
	return unsafe.Pointer(cb.inner.data)
}

func (cb GoRustBuffer) AsReader() *bytes.Reader {
	b := unsafe.Slice((*byte)(cb.inner.data), C.uint64_t(cb.inner.len))
	return bytes.NewReader(b)
}

func (cb GoRustBuffer) Free() {
	rustCall(func(status *C.RustCallStatus) bool {
		C.ffi_spanscope_ffi_rustbuffer_free(cb.inner, status)
		return false
	})
}

func (cb GoRustBuffer) ToGoBytes() []byte {
	return C.GoBytes(unsafe.Pointer(cb.inner.data), C.int(cb.inner.len))
}

func stringToRustBuffer(str string) C.RustBuffer {
	return bytesToRustBuffer([]byte(str))
}

func bytesToRustBuffer(b []byte) C.RustBuffer {
	if len(b) == 0 {
		return C.RustBuffer{}
	}
	// We can pass the pointer along here, as it is pinned
	// for the duration of this call
	foreign := C.ForeignBytes{
		len:  C.int(len(b)),
		data: (*C.uchar)(unsafe.Pointer(&b[0])),
	}

	return rustCall(func(status *C.RustCallStatus) C.RustBuffer {
		return C.ffi_spanscope_ffi_rustbuffer_from_bytes(foreign, status)
	})
}

type BufLifter[GoType any] interface {
	Lift(value RustBufferI) GoType
}

type BufLowerer[GoType any] interface {
	Lower(value GoType) C.RustBuffer
}

type BufReader[GoType any] interface {
	Read(reader io.Reader) GoType
}

type BufWriter[GoType any] interface {
	Write(writer io.Writer, value GoType)
}

func LowerIntoRustBuffer[GoType any](bufWriter BufWriter[GoType], value GoType) C.RustBuffer {
	// This might be not the most efficient way but it does not require knowing allocation size
	// beforehand
	var buffer bytes.Buffer
	bufWriter.Write(&buffer, value)

	bytes, err := io.ReadAll(&buffer)
	if err != nil {
		panic(fmt.Errorf("reading written data: %w", err))
	}
	return bytesToRustBuffer(bytes)
}

func LiftFromRustBuffer[GoType any](bufReader BufReader[GoType], rbuf RustBufferI) GoType {
	defer rbuf.Free()
	reader := rbuf.AsReader()
	item := bufReader.Read(reader)
	if reader.Len() > 0 {
		// TODO: Remove this
		leftover, _ := io.ReadAll(reader)
		panic(fmt.Errorf("Junk remaining in buffer after lifting: %s", string(leftover)))
	}
	return item
}

func rustCallWithError[E any, U any](converter BufReader[E], callback func(*C.RustCallStatus) U) (U, E) {
	var status C.RustCallStatus
	returnValue := callback(&status)
	err := checkCallStatus(converter, status)
	return returnValue, err
}

func checkCallStatus[E any](converter BufReader[E], status C.RustCallStatus) E {
	switch status.code {
	case 0:
		var zero E
		return zero
	case 1:
		return LiftFromRustBuffer(converter, GoRustBuffer{inner: status.errorBuf})
	case 2:
		// when the rust code sees a panic, it tries to construct a rustBuffer
		// with the message.  but if that code panics, then it just sends back
		// an empty buffer.
		if status.errorBuf.len > 0 {
			panic(fmt.Errorf("%s", FfiConverterStringINSTANCE.Lift(GoRustBuffer{inner: status.errorBuf})))
		} else {
			panic(fmt.Errorf("Rust panicked while handling Rust panic"))
		}
	default:
		panic(fmt.Errorf("unknown status code: %d", status.code))
	}
}

func checkCallStatusUnknown(status C.RustCallStatus) error {
	switch status.code {
	case 0:
		return nil
	case 1:
		panic(fmt.Errorf("function not returning an error returned an error"))
	case 2:
		// when the rust code sees a panic, it tries to construct a C.RustBuffer
		// with the message.  but if that code panics, then it just sends back
		// an empty buffer.
		if status.errorBuf.len > 0 {
			panic(fmt.Errorf("%s", FfiConverterStringINSTANCE.Lift(GoRustBuffer{
				inner: status.errorBuf,
			})))
		} else {
			panic(fmt.Errorf("Rust panicked while handling Rust panic"))
		}
	default:
		return fmt.Errorf("unknown status code: %d", status.code)
	}
}

func rustCall[U any](callback func(*C.RustCallStatus) U) U {
	returnValue, err := rustCallWithError[error](nil, callback)
	if err != nil {
		panic(err)
	}
	return returnValue
}

type NativeError interface {
	AsError() error
}

func writeInt8(writer io.Writer, value int8) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeUint8(writer io.Writer, value uint8) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeInt16(writer io.Writer, value int16) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeUint16(writer io.Writer, value uint16) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeInt32(writer io.Writer, value int32) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeUint32(writer io.Writer, value uint32) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeInt64(writer io.Writer, value int64) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeUint64(writer io.Writer, value uint64) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeFloat32(writer io.Writer, value float32) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func writeFloat64(writer io.Writer, value float64) {
	if err := binary.Write(writer, binary.BigEndian, value); err != nil {
		panic(err)
	}
}

func readInt8(reader io.Reader) int8 {
	var result int8
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readUint8(reader io.Reader) uint8 {
	var result uint8
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readInt16(reader io.Reader) int16 {
	var result int16
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readUint16(reader io.Reader) uint16 {
	var result uint16
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readInt32(reader io.Reader) int32 {
	var result int32
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readUint32(reader io.Reader) uint32 {
	var result uint32
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readInt64(reader io.Reader) int64 {
	var result int64
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readUint64(reader io.Reader) uint64 {
	var result uint64
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readFloat32(reader io.Reader) float32 {
	var result float32
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func readFloat64(reader io.Reader) float64 {
	var result float64
	if err := binary.Read(reader, binary.BigEndian, &result); err != nil {
		panic(err)
	}
	return result
}

func init() {

	uniffiCheckChecksums()
}

func uniffiCheckChecksums() {
	// Get the bindings contract version from our ComponentInterface
	bindingsContractVersion := 30
	// Get the scaffolding contract version by calling the into the dylib
	scaffoldingContractVersion := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint32_t {
		return C.ffi_spanscope_ffi_uniffi_contract_version()
	})
	if bindingsContractVersion != int(scaffoldingContractVersion) {
		// If this happens try cleaning and rebuilding your project
		panic("spanscope_ffi: UniFFI contract version mismatch")
	}
	{
		checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
			return C.uniffi_spanscope_ffi_checksum_func_calibrate()
		})
		if checksum != 28496 {
			// If this happens try cleaning and rebuilding your project
			panic("spanscope_ffi: uniffi_spanscope_ffi_checksum_func_calibrate: UniFFI API checksum mismatch")
		}
	}
	{
		checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
			return C.uniffi_spanscope_ffi_checksum_func_contract_version()
		})
		if checksum != 45035 {
			// If this happens try cleaning and rebuilding your project
			panic("spanscope_ffi: uniffi_spanscope_ffi_checksum_func_contract_version: UniFFI API checksum mismatch")
		}
	}
	{
		checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
			return C.uniffi_spanscope_ffi_checksum_func_flush()
		})
		if checksum != 50258 {
			// If this happens try cleaning and rebuilding your project
			panic("spanscope_ffi: uniffi_spanscope_ffi_checksum_func_flush: UniFFI API checksum mismatch")
		}
	}
	{
		checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
			return C.uniffi_spanscope_ffi_checksum_func_intern()
		})
		if checksum != 57161 {
			// If this happens try cleaning and rebuilding your project
			panic("spanscope_ffi: uniffi_spanscope_ffi_checksum_func_intern: UniFFI API checksum mismatch")
		}
	}
	{
		checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
			return C.uniffi_spanscope_ffi_checksum_func_lose()
		})
		if checksum != 446 {
			// If this happens try cleaning and rebuilding your project
			panic("spanscope_ffi: uniffi_spanscope_ffi_checksum_func_lose: UniFFI API checksum mismatch")
		}
	}
	{
		checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
			return C.uniffi_spanscope_ffi_checksum_func_report()
		})
		if checksum != 29737 {
			// If this happens try cleaning and rebuilding your project
			panic("spanscope_ffi: uniffi_spanscope_ffi_checksum_func_report: UniFFI API checksum mismatch")
		}
	}
	{
		checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
			return C.uniffi_spanscope_ffi_checksum_func_site()
		})
		if checksum != 55794 {
			// If this happens try cleaning and rebuilding your project
			panic("spanscope_ffi: uniffi_spanscope_ffi_checksum_func_site: UniFFI API checksum mismatch")
		}
	}
	{
		checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
			return C.uniffi_spanscope_ffi_checksum_func_start()
		})
		if checksum != 29227 {
			// If this happens try cleaning and rebuilding your project
			panic("spanscope_ffi: uniffi_spanscope_ffi_checksum_func_start: UniFFI API checksum mismatch")
		}
	}
	{
		checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
			return C.uniffi_spanscope_ffi_checksum_func_submit_at()
		})
		if checksum != 55657 {
			// If this happens try cleaning and rebuilding your project
			panic("spanscope_ffi: uniffi_spanscope_ffi_checksum_func_submit_at: UniFFI API checksum mismatch")
		}
	}
	{
		checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
			return C.uniffi_spanscope_ffi_checksum_func_submit_bytes()
		})
		if checksum != 33102 {
			// If this happens try cleaning and rebuilding your project
			panic("spanscope_ffi: uniffi_spanscope_ffi_checksum_func_submit_bytes: UniFFI API checksum mismatch")
		}
	}
	{
		checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
			return C.uniffi_spanscope_ffi_checksum_func_track_close()
		})
		if checksum != 36036 {
			// If this happens try cleaning and rebuilding your project
			panic("spanscope_ffi: uniffi_spanscope_ffi_checksum_func_track_close: UniFFI API checksum mismatch")
		}
	}
	{
		checksum := rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint16_t {
			return C.uniffi_spanscope_ffi_checksum_func_track_open()
		})
		if checksum != 43386 {
			// If this happens try cleaning and rebuilding your project
			panic("spanscope_ffi: uniffi_spanscope_ffi_checksum_func_track_open: UniFFI API checksum mismatch")
		}
	}
}

type FfiConverterUint32 struct{}

var FfiConverterUint32INSTANCE = FfiConverterUint32{}

func (FfiConverterUint32) Lower(value uint32) C.uint32_t {
	return C.uint32_t(value)
}

func (FfiConverterUint32) Write(writer io.Writer, value uint32) {
	writeUint32(writer, value)
}

func (FfiConverterUint32) Lift(value C.uint32_t) uint32 {
	return uint32(value)
}

func (FfiConverterUint32) Read(reader io.Reader) uint32 {
	return readUint32(reader)
}

type FfiDestroyerUint32 struct{}

func (FfiDestroyerUint32) Destroy(_ uint32) {}

type FfiConverterUint64 struct{}

var FfiConverterUint64INSTANCE = FfiConverterUint64{}

func (FfiConverterUint64) Lower(value uint64) C.uint64_t {
	return C.uint64_t(value)
}

func (FfiConverterUint64) Write(writer io.Writer, value uint64) {
	writeUint64(writer, value)
}

func (FfiConverterUint64) Lift(value C.uint64_t) uint64 {
	return uint64(value)
}

func (FfiConverterUint64) Read(reader io.Reader) uint64 {
	return readUint64(reader)
}

type FfiDestroyerUint64 struct{}

func (FfiDestroyerUint64) Destroy(_ uint64) {}

type FfiConverterFloat64 struct{}

var FfiConverterFloat64INSTANCE = FfiConverterFloat64{}

func (FfiConverterFloat64) Lower(value float64) C.double {
	return C.double(value)
}

func (FfiConverterFloat64) Write(writer io.Writer, value float64) {
	writeFloat64(writer, value)
}

func (FfiConverterFloat64) Lift(value C.double) float64 {
	return float64(value)
}

func (FfiConverterFloat64) Read(reader io.Reader) float64 {
	return readFloat64(reader)
}

type FfiDestroyerFloat64 struct{}

func (FfiDestroyerFloat64) Destroy(_ float64) {}

type FfiConverterBool struct{}

var FfiConverterBoolINSTANCE = FfiConverterBool{}

func (FfiConverterBool) Lower(value bool) C.int8_t {
	if value {
		return C.int8_t(1)
	}
	return C.int8_t(0)
}

func (FfiConverterBool) Write(writer io.Writer, value bool) {
	if value {
		writeInt8(writer, 1)
	} else {
		writeInt8(writer, 0)
	}
}

func (FfiConverterBool) Lift(value C.int8_t) bool {
	return value != 0
}

func (FfiConverterBool) Read(reader io.Reader) bool {
	return readInt8(reader) != 0
}

type FfiDestroyerBool struct{}

func (FfiDestroyerBool) Destroy(_ bool) {}

type FfiConverterString struct{}

var FfiConverterStringINSTANCE = FfiConverterString{}

func (FfiConverterString) Lift(rb RustBufferI) string {
	defer rb.Free()
	reader := rb.AsReader()
	b, err := io.ReadAll(reader)
	if err != nil {
		panic(fmt.Errorf("reading reader: %w", err))
	}
	return string(b)
}

func (FfiConverterString) Read(reader io.Reader) string {
	length := readInt32(reader)
	buffer := make([]byte, length)
	read_length, err := reader.Read(buffer)
	if err != nil && err != io.EOF {
		panic(err)
	}
	if read_length != int(length) {
		panic(fmt.Errorf("bad read length when reading string, expected %d, read %d", length, read_length))
	}
	return string(buffer)
}

func (FfiConverterString) Lower(value string) C.RustBuffer {
	return stringToRustBuffer(value)
}

func (c FfiConverterString) LowerExternal(value string) ExternalCRustBuffer {
	return RustBufferFromC(stringToRustBuffer(value))
}

func (FfiConverterString) Write(writer io.Writer, value string) {
	if len(value) > math.MaxInt32 {
		panic("String is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	write_length, err := io.WriteString(writer, value)
	if err != nil {
		panic(err)
	}
	if write_length != len(value) {
		panic(fmt.Errorf("bad write length when writing string, expected %d, written %d", len(value), write_length))
	}
}

type FfiDestroyerString struct{}

func (FfiDestroyerString) Destroy(_ string) {}

type FfiConverterBytes struct{}

var FfiConverterBytesINSTANCE = FfiConverterBytes{}

func (c FfiConverterBytes) Lower(value []byte) C.RustBuffer {
	return LowerIntoRustBuffer[[]byte](c, value)
}

func (c FfiConverterBytes) LowerExternal(value []byte) ExternalCRustBuffer {
	return RustBufferFromC(c.Lower(value))
}

func (c FfiConverterBytes) Write(writer io.Writer, value []byte) {
	if len(value) > math.MaxInt32 {
		panic("[]byte is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	write_length, err := writer.Write(value)
	if err != nil {
		panic(err)
	}
	if write_length != len(value) {
		panic(fmt.Errorf("bad write length when writing []byte, expected %d, written %d", len(value), write_length))
	}
}

func (c FfiConverterBytes) Lift(rb RustBufferI) []byte {
	return LiftFromRustBuffer[[]byte](c, rb)
}

func (c FfiConverterBytes) Read(reader io.Reader) []byte {
	length := readInt32(reader)
	buffer := make([]byte, length)
	read_length, err := reader.Read(buffer)
	if err != nil && err != io.EOF {
		panic(err)
	}
	if read_length != int(length) {
		panic(fmt.Errorf("bad read length when reading []byte, expected %d, read %d", length, read_length))
	}
	return buffer
}

type FfiDestroyerBytes struct{}

func (FfiDestroyerBytes) Destroy(_ []byte) {}

// Settings of `ConfigBuilder`. What is `None` comes from `SPANSCOPE_*`, then from the
// defaults.
type Config struct {
	// What the clock of the events says now. They need not start at zero.
	OriginNs uint64
	// Destination path.
	Output *string
	// Encoding of the file.
	Format *OutputFormat
	// Probability of retaining each run.
	SampleRate *float64
	// Number of runs kept with their details.
	MaxRoots *uint32
	// Leaves the cost of tracing out of exclusive times.
	SubtractOverhead *bool
	// Allows replacing an existing file.
	Overwrite *bool
	// Name of the program.
	Program *string
	// Version of the program.
	Version *string
	// Git revision of the program.
	GitSha *string
}

func (r *Config) Destroy() {
	FfiDestroyerUint64{}.Destroy(r.OriginNs)
	FfiDestroyerOptionalString{}.Destroy(r.Output)
	FfiDestroyerOptionalOutputFormat{}.Destroy(r.Format)
	FfiDestroyerOptionalFloat64{}.Destroy(r.SampleRate)
	FfiDestroyerOptionalUint32{}.Destroy(r.MaxRoots)
	FfiDestroyerOptionalBool{}.Destroy(r.SubtractOverhead)
	FfiDestroyerOptionalBool{}.Destroy(r.Overwrite)
	FfiDestroyerOptionalString{}.Destroy(r.Program)
	FfiDestroyerOptionalString{}.Destroy(r.Version)
	FfiDestroyerOptionalString{}.Destroy(r.GitSha)
}

type FfiConverterConfig struct{}

var FfiConverterConfigINSTANCE = FfiConverterConfig{}

func (c FfiConverterConfig) Lift(rb RustBufferI) Config {
	return LiftFromRustBuffer[Config](c, rb)
}

func (c FfiConverterConfig) Read(reader io.Reader) Config {
	return Config{
		FfiConverterUint64INSTANCE.Read(reader),
		FfiConverterOptionalStringINSTANCE.Read(reader),
		FfiConverterOptionalOutputFormatINSTANCE.Read(reader),
		FfiConverterOptionalFloat64INSTANCE.Read(reader),
		FfiConverterOptionalUint32INSTANCE.Read(reader),
		FfiConverterOptionalBoolINSTANCE.Read(reader),
		FfiConverterOptionalBoolINSTANCE.Read(reader),
		FfiConverterOptionalStringINSTANCE.Read(reader),
		FfiConverterOptionalStringINSTANCE.Read(reader),
		FfiConverterOptionalStringINSTANCE.Read(reader),
	}
}

func (c FfiConverterConfig) Lower(value Config) C.RustBuffer {
	return LowerIntoRustBuffer[Config](c, value)
}

func (c FfiConverterConfig) LowerExternal(value Config) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[Config](c, value))
}

func (c FfiConverterConfig) Write(writer io.Writer, value Config) {
	FfiConverterUint64INSTANCE.Write(writer, value.OriginNs)
	FfiConverterOptionalStringINSTANCE.Write(writer, value.Output)
	FfiConverterOptionalOutputFormatINSTANCE.Write(writer, value.Format)
	FfiConverterOptionalFloat64INSTANCE.Write(writer, value.SampleRate)
	FfiConverterOptionalUint32INSTANCE.Write(writer, value.MaxRoots)
	FfiConverterOptionalBoolINSTANCE.Write(writer, value.SubtractOverhead)
	FfiConverterOptionalBoolINSTANCE.Write(writer, value.Overwrite)
	FfiConverterOptionalStringINSTANCE.Write(writer, value.Program)
	FfiConverterOptionalStringINSTANCE.Write(writer, value.Version)
	FfiConverterOptionalStringINSTANCE.Write(writer, value.GitSha)
}

type FfiDestroyerConfig struct{}

func (_ FfiDestroyerConfig) Destroy(value Config) {
	value.Destroy()
}

// What the report command did. The package prints the texts, because the output of its
// language is not always the one of the process.
type ReportOutcome struct {
	// Whether the exit code is zero.
	Success bool
	// Text for the standard output: the path of the report, or the help.
	Output string
	// Text for the standard error.
	Errors string
}

func (r *ReportOutcome) Destroy() {
	FfiDestroyerBool{}.Destroy(r.Success)
	FfiDestroyerString{}.Destroy(r.Output)
	FfiDestroyerString{}.Destroy(r.Errors)
}

type FfiConverterReportOutcome struct{}

var FfiConverterReportOutcomeINSTANCE = FfiConverterReportOutcome{}

func (c FfiConverterReportOutcome) Lift(rb RustBufferI) ReportOutcome {
	return LiftFromRustBuffer[ReportOutcome](c, rb)
}

func (c FfiConverterReportOutcome) Read(reader io.Reader) ReportOutcome {
	return ReportOutcome{
		FfiConverterBoolINSTANCE.Read(reader),
		FfiConverterStringINSTANCE.Read(reader),
		FfiConverterStringINSTANCE.Read(reader),
	}
}

func (c FfiConverterReportOutcome) Lower(value ReportOutcome) C.RustBuffer {
	return LowerIntoRustBuffer[ReportOutcome](c, value)
}

func (c FfiConverterReportOutcome) LowerExternal(value ReportOutcome) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[ReportOutcome](c, value))
}

func (c FfiConverterReportOutcome) Write(writer io.Writer, value ReportOutcome) {
	FfiConverterBoolINSTANCE.Write(writer, value.Success)
	FfiConverterStringINSTANCE.Write(writer, value.Output)
	FfiConverterStringINSTANCE.Write(writer, value.Errors)
}

type FfiDestroyerReportOutcome struct{}

func (_ FfiDestroyerReportOutcome) Destroy(value ReportOutcome) {
	value.Destroy()
}

// Who writes the events.
type Runtime struct {
	// Lowercase name of the language, such as `python`.
	Language string
	// Version of its runtime.
	Version string
	// Name of the spanscope package.
	Package string
	// Version of the spanscope package.
	PackageVersion string
	// `None` when unknown.
	Parallelism *Parallelism
}

func (r *Runtime) Destroy() {
	FfiDestroyerString{}.Destroy(r.Language)
	FfiDestroyerString{}.Destroy(r.Version)
	FfiDestroyerString{}.Destroy(r.Package)
	FfiDestroyerString{}.Destroy(r.PackageVersion)
	FfiDestroyerOptionalParallelism{}.Destroy(r.Parallelism)
}

type FfiConverterRuntime struct{}

var FfiConverterRuntimeINSTANCE = FfiConverterRuntime{}

func (c FfiConverterRuntime) Lift(rb RustBufferI) Runtime {
	return LiftFromRustBuffer[Runtime](c, rb)
}

func (c FfiConverterRuntime) Read(reader io.Reader) Runtime {
	return Runtime{
		FfiConverterStringINSTANCE.Read(reader),
		FfiConverterStringINSTANCE.Read(reader),
		FfiConverterStringINSTANCE.Read(reader),
		FfiConverterStringINSTANCE.Read(reader),
		FfiConverterOptionalParallelismINSTANCE.Read(reader),
	}
}

func (c FfiConverterRuntime) Lower(value Runtime) C.RustBuffer {
	return LowerIntoRustBuffer[Runtime](c, value)
}

func (c FfiConverterRuntime) LowerExternal(value Runtime) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[Runtime](c, value))
}

func (c FfiConverterRuntime) Write(writer io.Writer, value Runtime) {
	FfiConverterStringINSTANCE.Write(writer, value.Language)
	FfiConverterStringINSTANCE.Write(writer, value.Version)
	FfiConverterStringINSTANCE.Write(writer, value.Package)
	FfiConverterStringINSTANCE.Write(writer, value.PackageVersion)
	FfiConverterOptionalParallelismINSTANCE.Write(writer, value.Parallelism)
}

type FfiDestroyerRuntime struct{}

func (_ FfiDestroyerRuntime) Destroy(value Runtime) {
	value.Destroy()
}

// Encoding of the profile file.
type OutputFormat uint

const (
	// JSON.
	OutputFormatJson OutputFormat = 1
	// JSON compressed with gzip.
	OutputFormatGzip OutputFormat = 2
	// A summary to read in a terminal.
	OutputFormatText OutputFormat = 3
)

type FfiConverterOutputFormat struct{}

var FfiConverterOutputFormatINSTANCE = FfiConverterOutputFormat{}

func (c FfiConverterOutputFormat) Lift(rb RustBufferI) OutputFormat {
	return LiftFromRustBuffer[OutputFormat](c, rb)
}

func (c FfiConverterOutputFormat) Lower(value OutputFormat) C.RustBuffer {
	return LowerIntoRustBuffer[OutputFormat](c, value)
}

func (c FfiConverterOutputFormat) LowerExternal(value OutputFormat) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[OutputFormat](c, value))
}
func (FfiConverterOutputFormat) Read(reader io.Reader) OutputFormat {
	id := readInt32(reader)
	return OutputFormat(id)
}

func (FfiConverterOutputFormat) Write(writer io.Writer, value OutputFormat) {
	writeInt32(writer, int32(value))
}

type FfiDestroyerOutputFormat struct{}

func (_ FfiDestroyerOutputFormat) Destroy(value OutputFormat) {
}

// What the language can run at the same time in one process.
type Parallelism uint

const (
	// Threads compute at the same time.
	ParallelismThreads Parallelism = 1
	// Threads exist, but only one of them runs code of the language at a time.
	ParallelismWaits Parallelism = 2
	// One thread: only asynchronous waits overlap.
	ParallelismAsync Parallelism = 3
)

type FfiConverterParallelism struct{}

var FfiConverterParallelismINSTANCE = FfiConverterParallelism{}

func (c FfiConverterParallelism) Lift(rb RustBufferI) Parallelism {
	return LiftFromRustBuffer[Parallelism](c, rb)
}

func (c FfiConverterParallelism) Lower(value Parallelism) C.RustBuffer {
	return LowerIntoRustBuffer[Parallelism](c, value)
}

func (c FfiConverterParallelism) LowerExternal(value Parallelism) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[Parallelism](c, value))
}
func (FfiConverterParallelism) Read(reader io.Reader) Parallelism {
	id := readInt32(reader)
	return Parallelism(id)
}

func (FfiConverterParallelism) Write(writer io.Writer, value Parallelism) {
	writeInt32(writer, int32(value))
}

type FfiDestroyerParallelism struct{}

func (_ FfiDestroyerParallelism) Destroy(value Parallelism) {
}

// Why a call failed.
type SpanscopeError struct {
	err error
}

// Convenience method to turn *SpanscopeError into error
// Avoiding treating nil pointer as non nil error interface
func (err *SpanscopeError) AsError() error {
	if err == nil {
		return nil
	} else {
		return err
	}
}

func (err SpanscopeError) Error() string {
	return fmt.Sprintf("SpanscopeError: %s", err.err.Error())
}

func (err SpanscopeError) Unwrap() error {
	return err.err
}

// Err* are used for checking error type with `errors.Is`
var ErrSpanscopeErrorConfig = fmt.Errorf("SpanscopeErrorConfig")
var ErrSpanscopeErrorNotCollecting = fmt.Errorf("SpanscopeErrorNotCollecting")
var ErrSpanscopeErrorUnknownTrack = fmt.Errorf("SpanscopeErrorUnknownTrack")
var ErrSpanscopeErrorTooManyNames = fmt.Errorf("SpanscopeErrorTooManyNames")
var ErrSpanscopeErrorExport = fmt.Errorf("SpanscopeErrorExport")

// Variant structs
// The settings are not valid, or collection was already started.
type SpanscopeErrorConfig struct {
	message string
}

// The settings are not valid, or collection was already started.
func NewSpanscopeErrorConfig() *SpanscopeError {
	return &SpanscopeError{err: &SpanscopeErrorConfig{}}
}

func (e SpanscopeErrorConfig) destroy() {
}

func (err SpanscopeErrorConfig) Error() string {
	return fmt.Sprintf("Config: %s", err.message)
}

func (self SpanscopeErrorConfig) Is(target error) bool {
	return target == ErrSpanscopeErrorConfig
}

// Nothing is collected: `start` was not called, or not in this process.
type SpanscopeErrorNotCollecting struct {
	message string
}

// Nothing is collected: `start` was not called, or not in this process.
func NewSpanscopeErrorNotCollecting() *SpanscopeError {
	return &SpanscopeError{err: &SpanscopeErrorNotCollecting{}}
}

func (e SpanscopeErrorNotCollecting) destroy() {
}

func (err SpanscopeErrorNotCollecting) Error() string {
	return fmt.Sprintf("NotCollecting: %s", err.message)
}

func (self SpanscopeErrorNotCollecting) Is(target error) bool {
	return target == ErrSpanscopeErrorNotCollecting
}

// There is no such track.
type SpanscopeErrorUnknownTrack struct {
	message string
}

// There is no such track.
func NewSpanscopeErrorUnknownTrack() *SpanscopeError {
	return &SpanscopeError{err: &SpanscopeErrorUnknownTrack{}}
}

func (e SpanscopeErrorUnknownTrack) destroy() {
}

func (err SpanscopeErrorUnknownTrack) Error() string {
	return fmt.Sprintf("UnknownTrack: %s", err.message)
}

func (self SpanscopeErrorUnknownTrack) Is(target error) bool {
	return target == ErrSpanscopeErrorUnknownTrack
}

// Too many different names were registered.
type SpanscopeErrorTooManyNames struct {
	message string
}

// Too many different names were registered.
func NewSpanscopeErrorTooManyNames() *SpanscopeError {
	return &SpanscopeError{err: &SpanscopeErrorTooManyNames{}}
}

func (e SpanscopeErrorTooManyNames) destroy() {
}

func (err SpanscopeErrorTooManyNames) Error() string {
	return fmt.Sprintf("TooManyNames: %s", err.message)
}

func (self SpanscopeErrorTooManyNames) Is(target error) bool {
	return target == ErrSpanscopeErrorTooManyNames
}

// The profile was not written.
type SpanscopeErrorExport struct {
	message string
}

// The profile was not written.
func NewSpanscopeErrorExport() *SpanscopeError {
	return &SpanscopeError{err: &SpanscopeErrorExport{}}
}

func (e SpanscopeErrorExport) destroy() {
}

func (err SpanscopeErrorExport) Error() string {
	return fmt.Sprintf("Export: %s", err.message)
}

func (self SpanscopeErrorExport) Is(target error) bool {
	return target == ErrSpanscopeErrorExport
}

type FfiConverterSpanscopeError struct{}

var FfiConverterSpanscopeErrorINSTANCE = FfiConverterSpanscopeError{}

func (c FfiConverterSpanscopeError) Lift(eb RustBufferI) *SpanscopeError {
	return LiftFromRustBuffer[*SpanscopeError](c, eb)
}

func (c FfiConverterSpanscopeError) Lower(value *SpanscopeError) C.RustBuffer {
	return LowerIntoRustBuffer[*SpanscopeError](c, value)
}

func (c FfiConverterSpanscopeError) LowerExternal(value *SpanscopeError) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[*SpanscopeError](c, value))
}

func (c FfiConverterSpanscopeError) Read(reader io.Reader) *SpanscopeError {
	errorID := readUint32(reader)

	message := FfiConverterStringINSTANCE.Read(reader)
	switch errorID {
	case 1:
		return &SpanscopeError{&SpanscopeErrorConfig{message}}
	case 2:
		return &SpanscopeError{&SpanscopeErrorNotCollecting{message}}
	case 3:
		return &SpanscopeError{&SpanscopeErrorUnknownTrack{message}}
	case 4:
		return &SpanscopeError{&SpanscopeErrorTooManyNames{message}}
	case 5:
		return &SpanscopeError{&SpanscopeErrorExport{message}}
	default:
		panic(fmt.Sprintf("Unknown error code %d in FfiConverterSpanscopeError.Read()", errorID))
	}

}

func (c FfiConverterSpanscopeError) Write(writer io.Writer, value *SpanscopeError) {
	switch variantValue := value.err.(type) {
	case *SpanscopeErrorConfig:
		writeInt32(writer, 1)
	case *SpanscopeErrorNotCollecting:
		writeInt32(writer, 2)
	case *SpanscopeErrorUnknownTrack:
		writeInt32(writer, 3)
	case *SpanscopeErrorTooManyNames:
		writeInt32(writer, 4)
	case *SpanscopeErrorExport:
		writeInt32(writer, 5)
	default:
		_ = variantValue
		panic(fmt.Sprintf("invalid error value `%v` in FfiConverterSpanscopeError.Write", value))
	}
}

type FfiDestroyerSpanscopeError struct{}

func (_ FfiDestroyerSpanscopeError) Destroy(value *SpanscopeError) {
	switch variantValue := value.err.(type) {
	case SpanscopeErrorConfig:
		variantValue.destroy()
	case SpanscopeErrorNotCollecting:
		variantValue.destroy()
	case SpanscopeErrorUnknownTrack:
		variantValue.destroy()
	case SpanscopeErrorTooManyNames:
		variantValue.destroy()
	case SpanscopeErrorExport:
		variantValue.destroy()
	default:
		_ = variantValue
		panic(fmt.Sprintf("invalid error value `%v` in FfiDestroyerSpanscopeError.Destroy", value))
	}
}

type FfiConverterOptionalUint32 struct{}

var FfiConverterOptionalUint32INSTANCE = FfiConverterOptionalUint32{}

func (c FfiConverterOptionalUint32) Lift(rb RustBufferI) *uint32 {
	return LiftFromRustBuffer[*uint32](c, rb)
}

func (_ FfiConverterOptionalUint32) Read(reader io.Reader) *uint32 {
	if readInt8(reader) == 0 {
		return nil
	}
	temp := FfiConverterUint32INSTANCE.Read(reader)
	return &temp
}

func (c FfiConverterOptionalUint32) Lower(value *uint32) C.RustBuffer {
	return LowerIntoRustBuffer[*uint32](c, value)
}

func (c FfiConverterOptionalUint32) LowerExternal(value *uint32) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[*uint32](c, value))
}

func (_ FfiConverterOptionalUint32) Write(writer io.Writer, value *uint32) {
	if value == nil {
		writeInt8(writer, 0)
	} else {
		writeInt8(writer, 1)
		FfiConverterUint32INSTANCE.Write(writer, *value)
	}
}

type FfiDestroyerOptionalUint32 struct{}

func (_ FfiDestroyerOptionalUint32) Destroy(value *uint32) {
	if value != nil {
		FfiDestroyerUint32{}.Destroy(*value)
	}
}

type FfiConverterOptionalFloat64 struct{}

var FfiConverterOptionalFloat64INSTANCE = FfiConverterOptionalFloat64{}

func (c FfiConverterOptionalFloat64) Lift(rb RustBufferI) *float64 {
	return LiftFromRustBuffer[*float64](c, rb)
}

func (_ FfiConverterOptionalFloat64) Read(reader io.Reader) *float64 {
	if readInt8(reader) == 0 {
		return nil
	}
	temp := FfiConverterFloat64INSTANCE.Read(reader)
	return &temp
}

func (c FfiConverterOptionalFloat64) Lower(value *float64) C.RustBuffer {
	return LowerIntoRustBuffer[*float64](c, value)
}

func (c FfiConverterOptionalFloat64) LowerExternal(value *float64) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[*float64](c, value))
}

func (_ FfiConverterOptionalFloat64) Write(writer io.Writer, value *float64) {
	if value == nil {
		writeInt8(writer, 0)
	} else {
		writeInt8(writer, 1)
		FfiConverterFloat64INSTANCE.Write(writer, *value)
	}
}

type FfiDestroyerOptionalFloat64 struct{}

func (_ FfiDestroyerOptionalFloat64) Destroy(value *float64) {
	if value != nil {
		FfiDestroyerFloat64{}.Destroy(*value)
	}
}

type FfiConverterOptionalBool struct{}

var FfiConverterOptionalBoolINSTANCE = FfiConverterOptionalBool{}

func (c FfiConverterOptionalBool) Lift(rb RustBufferI) *bool {
	return LiftFromRustBuffer[*bool](c, rb)
}

func (_ FfiConverterOptionalBool) Read(reader io.Reader) *bool {
	if readInt8(reader) == 0 {
		return nil
	}
	temp := FfiConverterBoolINSTANCE.Read(reader)
	return &temp
}

func (c FfiConverterOptionalBool) Lower(value *bool) C.RustBuffer {
	return LowerIntoRustBuffer[*bool](c, value)
}

func (c FfiConverterOptionalBool) LowerExternal(value *bool) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[*bool](c, value))
}

func (_ FfiConverterOptionalBool) Write(writer io.Writer, value *bool) {
	if value == nil {
		writeInt8(writer, 0)
	} else {
		writeInt8(writer, 1)
		FfiConverterBoolINSTANCE.Write(writer, *value)
	}
}

type FfiDestroyerOptionalBool struct{}

func (_ FfiDestroyerOptionalBool) Destroy(value *bool) {
	if value != nil {
		FfiDestroyerBool{}.Destroy(*value)
	}
}

type FfiConverterOptionalString struct{}

var FfiConverterOptionalStringINSTANCE = FfiConverterOptionalString{}

func (c FfiConverterOptionalString) Lift(rb RustBufferI) *string {
	return LiftFromRustBuffer[*string](c, rb)
}

func (_ FfiConverterOptionalString) Read(reader io.Reader) *string {
	if readInt8(reader) == 0 {
		return nil
	}
	temp := FfiConverterStringINSTANCE.Read(reader)
	return &temp
}

func (c FfiConverterOptionalString) Lower(value *string) C.RustBuffer {
	return LowerIntoRustBuffer[*string](c, value)
}

func (c FfiConverterOptionalString) LowerExternal(value *string) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[*string](c, value))
}

func (_ FfiConverterOptionalString) Write(writer io.Writer, value *string) {
	if value == nil {
		writeInt8(writer, 0)
	} else {
		writeInt8(writer, 1)
		FfiConverterStringINSTANCE.Write(writer, *value)
	}
}

type FfiDestroyerOptionalString struct{}

func (_ FfiDestroyerOptionalString) Destroy(value *string) {
	if value != nil {
		FfiDestroyerString{}.Destroy(*value)
	}
}

type FfiConverterOptionalOutputFormat struct{}

var FfiConverterOptionalOutputFormatINSTANCE = FfiConverterOptionalOutputFormat{}

func (c FfiConverterOptionalOutputFormat) Lift(rb RustBufferI) *OutputFormat {
	return LiftFromRustBuffer[*OutputFormat](c, rb)
}

func (_ FfiConverterOptionalOutputFormat) Read(reader io.Reader) *OutputFormat {
	if readInt8(reader) == 0 {
		return nil
	}
	temp := FfiConverterOutputFormatINSTANCE.Read(reader)
	return &temp
}

func (c FfiConverterOptionalOutputFormat) Lower(value *OutputFormat) C.RustBuffer {
	return LowerIntoRustBuffer[*OutputFormat](c, value)
}

func (c FfiConverterOptionalOutputFormat) LowerExternal(value *OutputFormat) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[*OutputFormat](c, value))
}

func (_ FfiConverterOptionalOutputFormat) Write(writer io.Writer, value *OutputFormat) {
	if value == nil {
		writeInt8(writer, 0)
	} else {
		writeInt8(writer, 1)
		FfiConverterOutputFormatINSTANCE.Write(writer, *value)
	}
}

type FfiDestroyerOptionalOutputFormat struct{}

func (_ FfiDestroyerOptionalOutputFormat) Destroy(value *OutputFormat) {
	if value != nil {
		FfiDestroyerOutputFormat{}.Destroy(*value)
	}
}

type FfiConverterOptionalParallelism struct{}

var FfiConverterOptionalParallelismINSTANCE = FfiConverterOptionalParallelism{}

func (c FfiConverterOptionalParallelism) Lift(rb RustBufferI) *Parallelism {
	return LiftFromRustBuffer[*Parallelism](c, rb)
}

func (_ FfiConverterOptionalParallelism) Read(reader io.Reader) *Parallelism {
	if readInt8(reader) == 0 {
		return nil
	}
	temp := FfiConverterParallelismINSTANCE.Read(reader)
	return &temp
}

func (c FfiConverterOptionalParallelism) Lower(value *Parallelism) C.RustBuffer {
	return LowerIntoRustBuffer[*Parallelism](c, value)
}

func (c FfiConverterOptionalParallelism) LowerExternal(value *Parallelism) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[*Parallelism](c, value))
}

func (_ FfiConverterOptionalParallelism) Write(writer io.Writer, value *Parallelism) {
	if value == nil {
		writeInt8(writer, 0)
	} else {
		writeInt8(writer, 1)
		FfiConverterParallelismINSTANCE.Write(writer, *value)
	}
}

type FfiDestroyerOptionalParallelism struct{}

func (_ FfiDestroyerOptionalParallelism) Destroy(value *Parallelism) {
	if value != nil {
		FfiDestroyerParallelism{}.Destroy(*value)
	}
}

type FfiConverterSequenceString struct{}

var FfiConverterSequenceStringINSTANCE = FfiConverterSequenceString{}

func (c FfiConverterSequenceString) Lift(rb RustBufferI) []string {
	return LiftFromRustBuffer[[]string](c, rb)
}

func (c FfiConverterSequenceString) Read(reader io.Reader) []string {
	length := readInt32(reader)
	if length == 0 {
		return nil
	}
	result := make([]string, 0, length)
	for i := int32(0); i < length; i++ {
		result = append(result, FfiConverterStringINSTANCE.Read(reader))
	}
	return result
}

func (c FfiConverterSequenceString) Lower(value []string) C.RustBuffer {
	return LowerIntoRustBuffer[[]string](c, value)
}

func (c FfiConverterSequenceString) LowerExternal(value []string) ExternalCRustBuffer {
	return RustBufferFromC(LowerIntoRustBuffer[[]string](c, value))
}

func (c FfiConverterSequenceString) Write(writer io.Writer, value []string) {
	if len(value) > math.MaxInt32 {
		panic("[]string is too large to fit into Int32")
	}

	writeInt32(writer, int32(len(value)))
	for _, item := range value {
		FfiConverterStringINSTANCE.Write(writer, item)
	}
}

type FfiDestroyerSequenceString struct{}

func (FfiDestroyerSequenceString) Destroy(sequence []string) {
	for _, value := range sequence {
		FfiDestroyerString{}.Destroy(value)
	}
}

// Tells what tracing one call costs, as measured by the package: inside the time that
// the call reports, and in all. The engine takes it out of the exclusive times.
func Calibrate(innerNs uint64, outerNs uint64, rootInnerNs uint64, rootOuterNs uint64) {
	rustCall(func(_uniffiStatus *C.RustCallStatus) bool {
		C.uniffi_spanscope_ffi_fn_func_calibrate(FfiConverterUint64INSTANCE.Lower(innerNs), FfiConverterUint64INSTANCE.Lower(outerNs), FfiConverterUint64INSTANCE.Lower(rootInnerNs), FfiConverterUint64INSTANCE.Lower(rootOuterNs), _uniffiStatus)
		return false
	})
}

// Version of the event format and of these functions. A package refuses a library with
// another one.
func ContractVersion() uint32 {
	return FfiConverterUint32INSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) C.uint32_t {
		return C.uniffi_spanscope_ffi_fn_func_contract_version(_uniffiStatus)
	}))
}

// Writes the profile of everything handed over until now and returns its path. Calls
// that are open on track `current` are the caller's own and are not reported as pending.
func Flush(current *uint32, nowNs uint64) (string, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*SpanscopeError](FfiConverterSpanscopeError{}, func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer{
			inner: C.uniffi_spanscope_ffi_fn_func_flush(FfiConverterOptionalUint32INSTANCE.Lower(current), FfiConverterUint64INSTANCE.Lower(nowNs), _uniffiStatus),
		}
	})
	if _uniffiErr != nil {
		var _uniffiDefaultValue string
		return _uniffiDefaultValue, _uniffiErr
	} else {
		return FfiConverterStringINSTANCE.Lift(_uniffiRV), nil
	}
}

// Registers the name of a metric, an attribute, a datum, or a cache.
func Intern(text string) (uint32, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*SpanscopeError](FfiConverterSpanscopeError{}, func(_uniffiStatus *C.RustCallStatus) C.uint32_t {
		return C.uniffi_spanscope_ffi_fn_func_intern(FfiConverterStringINSTANCE.Lower(text), _uniffiStatus)
	})
	if _uniffiErr != nil {
		var _uniffiDefaultValue uint32
		return _uniffiDefaultValue, _uniffiErr
	} else {
		return FfiConverterUint32INSTANCE.Lift(_uniffiRV), nil
	}
}

// Counts events that the package could not keep.
func Lose(events uint64) {
	rustCall(func(_uniffiStatus *C.RustCallStatus) bool {
		C.uniffi_spanscope_ffi_fn_func_lose(FfiConverterUint64INSTANCE.Lower(events), _uniffiStatus)
		return false
	})
}

// Runs `spanscope report` with these arguments, the ones of `cargo spanscope`.
func Report(options []string) ReportOutcome {
	return FfiConverterReportOutcomeINSTANCE.Lift(rustCall(func(_uniffiStatus *C.RustCallStatus) RustBufferI {
		return GoRustBuffer{
			inner: C.uniffi_spanscope_ffi_fn_func_report(FfiConverterSequenceStringINSTANCE.Lower(options), _uniffiStatus),
		}
	}))
}

// Registers a place in the code, once.
func Site(name string, file string, line uint32, tags []string) (uint32, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*SpanscopeError](FfiConverterSpanscopeError{}, func(_uniffiStatus *C.RustCallStatus) C.uint32_t {
		return C.uniffi_spanscope_ffi_fn_func_site(FfiConverterStringINSTANCE.Lower(name), FfiConverterStringINSTANCE.Lower(file), FfiConverterUint32INSTANCE.Lower(line), FfiConverterSequenceStringINSTANCE.Lower(tags), _uniffiStatus)
	})
	if _uniffiErr != nil {
		var _uniffiDefaultValue uint32
		return _uniffiDefaultValue, _uniffiErr
	} else {
		return FfiConverterUint32INSTANCE.Lift(_uniffiRV), nil
	}
}

// Starts the collection, once per process.
func Start(config Config, runtime Runtime) error {
	_, _uniffiErr := rustCallWithError[*SpanscopeError](FfiConverterSpanscopeError{}, func(_uniffiStatus *C.RustCallStatus) bool {
		C.uniffi_spanscope_ffi_fn_func_start(FfiConverterConfigINSTANCE.Lower(config), FfiConverterRuntimeINSTANCE.Lower(runtime), _uniffiStatus)
		return false
	})
	return _uniffiErr.AsError()
}

// Reads a block of events from memory of the caller, without a copy.
//
// The caller guarantees that `len` bytes at `address` are readable and that nobody
// writes them until this returns. UniFFI has no way to express that, so the function
// looks safe to the generated code; the packages call it only with their own buffers.
func SubmitAt(track uint32, address uint64, len uint64) error {
	_, _uniffiErr := rustCallWithError[*SpanscopeError](FfiConverterSpanscopeError{}, func(_uniffiStatus *C.RustCallStatus) bool {
		C.uniffi_spanscope_ffi_fn_func_submit_at(FfiConverterUint32INSTANCE.Lower(track), FfiConverterUint64INSTANCE.Lower(address), FfiConverterUint64INSTANCE.Lower(len), _uniffiStatus)
		return false
	})
	return _uniffiErr.AsError()
}

// Reads a block of events, for languages that cannot give an address.
func SubmitBytes(track uint32, block []byte) error {
	_, _uniffiErr := rustCallWithError[*SpanscopeError](FfiConverterSpanscopeError{}, func(_uniffiStatus *C.RustCallStatus) bool {
		C.uniffi_spanscope_ffi_fn_func_submit_bytes(FfiConverterUint32INSTANCE.Lower(track), FfiConverterBytesINSTANCE.Lower(block), _uniffiStatus)
		return false
	})
	return _uniffiErr.AsError()
}

// Ends a track. Calls that are still open count as cancelled.
func TrackClose(track uint32) error {
	_, _uniffiErr := rustCallWithError[*SpanscopeError](FfiConverterSpanscopeError{}, func(_uniffiStatus *C.RustCallStatus) bool {
		C.uniffi_spanscope_ffi_fn_func_track_close(FfiConverterUint32INSTANCE.Lower(track), _uniffiStatus)
		return false
	})
	return _uniffiErr.AsError()
}

// Opens an ordered stream of events, named like the thread that writes it.
func TrackOpen(name *string) (uint32, error) {
	_uniffiRV, _uniffiErr := rustCallWithError[*SpanscopeError](FfiConverterSpanscopeError{}, func(_uniffiStatus *C.RustCallStatus) C.uint32_t {
		return C.uniffi_spanscope_ffi_fn_func_track_open(FfiConverterOptionalStringINSTANCE.Lower(name), _uniffiStatus)
	})
	if _uniffiErr != nil {
		var _uniffiDefaultValue uint32
		return _uniffiDefaultValue, _uniffiErr
	} else {
		return FfiConverterUint32INSTANCE.Lift(_uniffiRV), nil
	}
}
