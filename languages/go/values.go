package spanscope

import (
	"encoding/binary"
	"math"
	"math/big"
	"math/bits"
	"reflect"
	"slices"
	"strings"
	"sync"
	"time"
	"unicode/utf8"
	"unsafe"

	"github.com/GNP50/spanscope/languages/go/internal/wire"
)

const (
	// The engine refuses values nested deeper than 64.
	maxDepth = 60
	// Comparing larger values would cost more than it tells.
	maxBytes = 256 << 20
)

// encoder writes values in the form that every language shares, so that equal values have
// equal bytes. It reads fields that are not exported too, and calls no method.
type encoder struct {
	bytes []byte
	depth int
	// Also gives objects without a declared identity one: their address.
	isTracking bool
}

// unobservable ends the reading at any depth.
type unobservable struct{}

var encoders = sync.Pool{New: func() any { return &encoder{bytes: make([]byte, 0, 512)} }}

func (e *encoder) free() {
	if cap(e.bytes) <= 1<<20 {
		encoders.Put(e)
	}
}

func newEncoder(isTracking bool) *encoder {
	e := encoders.Get().(*encoder)
	e.bytes, e.depth, e.isTracking = e.bytes[:0], 0, isTracking
	return e
}

// encode returns the bytes of a value, or nil when a part of it cannot be read.
func encode(value any, isTracking bool) *encoder {
	e := newEncoder(isTracking)
	if !e.try(func() { e.any(value) }) {
		e.free()
		return nil
	}
	return e
}

func (e *encoder) try(write func()) (ok bool) {
	defer func() {
		if reason := recover(); reason != nil {
			if _, expected := reason.(unobservable); !expected {
				panic(reason)
			}
			ok = false
		}
	}()
	write()
	return true
}

// encodeDatum writes the name of the type, address, size, and value. The address shows that
// two calls wrote to the same place, whatever it contained.
func encodeDatum(value any) *encoder {
	e := newEncoder(false)
	e.tag(wire.TagList)
	e.count(4)
	v := reflect.ValueOf(value)
	for v.Kind() == reflect.Pointer && !v.IsNil() && !hasIdentity(v.Type().Elem()) {
		if inner := v.Elem().Kind(); inner == reflect.Struct || inner == reflect.Array {
			break
		}
		v = v.Elem()
	}
	if !v.IsValid() {
		e.text("nil")
		e.bytes = append(e.bytes, wire.TagNull, wire.TagNull, wire.TagNull)
		return e
	}
	e.text(v.Type().String())
	switch v.Kind() {
	case reflect.Slice:
		e.region(v.UnsafePointer(), uintptr(v.Len())*v.Type().Elem().Size())
	case reflect.Pointer:
		e.region(v.UnsafePointer(), v.Type().Elem().Size())
	case reflect.Map:
		e.region(v.UnsafePointer(), 1)
	default:
		e.bytes = append(e.bytes, wire.TagNull, wire.TagNull)
	}
	start := len(e.bytes)
	if !e.try(func() { e.value(v) }) {
		e.bytes = append(e.bytes[:start], wire.TagUnobservable)
	}
	return e
}

func (e *encoder) region(start unsafe.Pointer, size uintptr) {
	if start == nil {
		e.bytes = append(e.bytes, wire.TagNull, wire.TagNull)
		return
	}
	e.address(start)
	e.integer(int64(size))
}

func (e *encoder) tag(tag byte) {
	if len(e.bytes) > maxBytes {
		panic(unobservable{})
	}
	e.bytes = append(e.bytes, tag)
}

func (e *encoder) count(count int) {
	e.bytes = binary.LittleEndian.AppendUint32(e.bytes, uint32(count))
}

// raw writes a length and text without a type, as in names.
func (e *encoder) raw(text string) {
	if len(text) > maxBytes {
		panic(unobservable{})
	}
	e.count(len(text))
	e.bytes = append(e.bytes, text...)
}

func (e *encoder) text(text string) {
	if utf8.ValidString(text) {
		e.tag(wire.TagText)
	} else {
		e.tag(wire.TagBytes)
	}
	e.raw(text)
}

func (e *encoder) address(address unsafe.Pointer) {
	e.tag(wire.TagAddress)
	e.bytes = binary.LittleEndian.AppendUint64(e.bytes, uint64(uintptr(address)))
}

func (e *encoder) float(value float64) {
	number := math.Float64bits(value)
	if value != value {
		number = 0x7ff8000000000000
	}
	e.tag(wire.TagFloat)
	e.bytes = binary.LittleEndian.AppendUint64(e.bytes, number)
}

func (e *encoder) integer(value int64) {
	magnitude := uint64(value)
	if value < 0 {
		magnitude = -magnitude
	}
	length := bits.Len64(magnitude)/8 + 1
	e.tag(wire.TagInteger)
	e.count(length)
	for at := range length {
		e.bytes = append(e.bytes, byte(value>>min(8*at, 63)))
	}
}

func (e *encoder) unsigned(value uint64) {
	if value <= math.MaxInt64 {
		e.integer(int64(value))
		return
	}
	e.tag(wire.TagInteger)
	e.count(9)
	e.bytes = append(binary.LittleEndian.AppendUint64(e.bytes, value), 0)
}

func (e *encoder) big(value *big.Int) {
	length := value.BitLen()/8 + 1
	e.tag(wire.TagInteger)
	e.count(length)
	bytes := value
	if value.Sign() < 0 {
		// Two's complement.
		bytes = new(big.Int).Add(value, new(big.Int).Lsh(big.NewInt(1), uint(8*length)))
	}
	start := len(e.bytes)
	e.bytes = append(e.bytes, make([]byte, length)...)
	bytes.FillBytes(e.bytes[start:])
	slices.Reverse(e.bytes[start:])
}

func (e *encoder) object(name string, fields int) {
	e.tag(wire.TagObject)
	e.raw(name)
	e.tag(wire.TagNull)
	e.count(fields)
}

// any is value for the usual types, without reflection.
func (e *encoder) any(value any) {
	switch value := value.(type) {
	case nil:
		e.tag(wire.TagNull)
	case string:
		e.text(value)
	case int:
		e.integer(int64(value))
	case float64:
		e.float(value)
	case bool:
		e.bool(value)
	case []byte:
		e.tag(wire.TagBytes)
		e.raw(string(value))
	case []any:
		e.tag(wire.TagList)
		e.count(len(value))
		e.enter()
		for _, item := range value {
			e.any(item)
		}
		e.depth--
	default:
		e.value(reflect.ValueOf(value))
	}
}

func (e *encoder) bool(value bool) {
	if value {
		e.tag(wire.TagTrue)
	} else {
		e.tag(wire.TagFalse)
	}
}

func (e *encoder) enter() {
	// Also ends at an object that contains itself.
	if e.depth >= maxDepth {
		panic(unobservable{})
	}
	e.depth++
}

var (
	typeTime    = reflect.TypeFor[time.Time]()
	typeBig     = reflect.TypeFor[big.Int]()
	typeNothing = reflect.TypeFor[struct{}]()
)

func (e *encoder) value(v reflect.Value) {
	switch v.Kind() {
	case reflect.Invalid:
		e.tag(wire.TagNull)
	case reflect.Bool:
		e.bool(v.Bool())
	case reflect.Int, reflect.Int8, reflect.Int16, reflect.Int32, reflect.Int64:
		e.integer(v.Int())
	case reflect.Uint, reflect.Uint8, reflect.Uint16, reflect.Uint32, reflect.Uint64, reflect.Uintptr:
		e.unsigned(v.Uint())
	case reflect.Float32, reflect.Float64:
		e.float(v.Float())
	case reflect.Complex64, reflect.Complex128:
		e.object("complex", 2)
		e.raw("real")
		e.float(real(v.Complex()))
		e.raw("imaginary")
		e.float(imag(v.Complex()))
	case reflect.String:
		e.text(v.String())
	case reflect.Interface:
		e.value(v.Elem())
	case reflect.Pointer:
		switch {
		case v.IsNil():
			e.tag(wire.TagNull)
		case v.Elem().Kind() == reflect.Struct:
			e.enter()
			e.fields(v.Elem(), v.UnsafePointer())
			e.depth--
		default:
			e.enter()
			e.value(v.Elem())
			e.depth--
		}
	case reflect.Struct:
		e.enter()
		e.fields(v, nil)
		e.depth--
	case reflect.Slice:
		if v.IsNil() {
			// Programs treat it like an empty one.
			e.tag(wire.TagList)
			e.count(0)
			return
		}
		e.list(v)
	case reflect.Array:
		e.list(v)
	case reflect.Map:
		e.entries(v)
	default:
		// A function, a channel, or an address: nobody knows what it leads to.
		panic(unobservable{})
	}
}

func (e *encoder) list(v reflect.Value) {
	item := v.Type().Elem()
	length := v.Len()
	if name, isNumber := buffers[item.Kind()]; isNumber && length > 0 &&
		(v.Kind() == reflect.Slice || v.CanAddr()) {
		// The memory as it is. NaN and -0.0 are compared by their bits as well.
		size := length * int(item.Size())
		if size > maxBytes {
			panic(unobservable{})
		}
		content := unsafe.Slice((*byte)(v.Index(0).Addr().UnsafePointer()), size)
		if item.Kind() == reflect.Uint8 {
			e.tag(wire.TagBytes)
		} else {
			e.tag(wire.TagBuffer)
			e.raw(name)
		}
		e.count(size)
		e.bytes = append(e.bytes, content...)
		return
	}
	e.tag(wire.TagList)
	e.count(length)
	e.enter()
	for at := range length {
		e.value(v.Index(at))
	}
	e.depth--
}

// The types whose slices are read at once.
var buffers = map[reflect.Kind]string{
	reflect.Int: "i64", reflect.Int8: "i8", reflect.Int16: "i16", reflect.Int32: "i32",
	reflect.Int64: "i64", reflect.Uint: "u64", reflect.Uint8: "u8",
	reflect.Uint16: "u16", reflect.Uint32: "u32", reflect.Uint64: "u64",
	reflect.Float32: "f32", reflect.Float64: "f64",
}

func (e *encoder) entries(v reflect.Value) {
	type entry struct{ key, end int }
	start := len(e.bytes)
	// How Go writes a set.
	isSet := v.Type().Elem() == typeNothing
	if isSet {
		e.tag(wire.TagSet)
	} else {
		e.tag(wire.TagMap)
	}
	e.count(v.Len())
	first := len(e.bytes)
	entries := make([]entry, 0, v.Len())
	e.enter()
	for iterator := v.MapRange(); iterator.Next(); {
		from := len(e.bytes)
		e.value(iterator.Key())
		if !isSet {
			e.value(iterator.Value())
		}
		entries = append(entries, entry{from, len(e.bytes)})
	}
	e.depth--
	if len(entries) != v.Len() {
		// Someone changed it meanwhile.
		binary.LittleEndian.PutUint32(e.bytes[start+1:], uint32(len(entries)))
	}
	// Keys differ, and none is the beginning of another: whole entries have their order.
	content := string(e.bytes[first:])
	slices.SortFunc(entries, func(a, b entry) int {
		return strings.Compare(content[a.key-first:a.end-first], content[b.key-first:b.end-first])
	})
	e.bytes = e.bytes[:first]
	for _, one := range entries {
		e.bytes = append(e.bytes, content[one.key-first:one.end-first]...)
	}
}

// structure is what the tags of a struct say.
type structure struct {
	name   string
	id     int
	fields []int
	names  []string
}

var structures sync.Map

func structureOf(t reflect.Type) *structure {
	if found, ok := structures.Load(t); ok {
		return found.(*structure)
	}
	found := &structure{name: t.String(), id: -1}
	for at := range t.NumField() {
		field := t.Field(at)
		option := field.Tag.Get("spanscope")
		if option == "id" {
			found.id = at
		}
		if option != "-" && field.Name != "_" {
			found.fields = append(found.fields, at)
			found.names = append(found.names, field.Name)
		}
	}
	known, _ := structures.LoadOrStore(t, found)
	return known.(*structure)
}

func hasIdentity(t reflect.Type) bool {
	return t.Kind() == reflect.Struct && structureOf(t).id >= 0
}

func (e *encoder) fields(v reflect.Value, address unsafe.Pointer) {
	switch v.Type() {
	case typeTime:
		// Without the reading of the monotonic clock, as in Time.Equal, but with the zone.
		if v.CanInterface() {
			moment := v.Interface().(time.Time)
			e.object("time.Time", 1)
			e.raw("value")
			e.text(moment.Format(time.RFC3339Nano + " MST"))
			return
		}
	case typeBig:
		if v.CanInterface() {
			number := v.Interface().(big.Int)
			e.big(&number)
			return
		}
	}
	about := structureOf(v.Type())
	e.tag(wire.TagObject)
	e.raw(about.name)
	switch {
	case about.id >= 0:
		e.value(v.Field(about.id))
	case e.isTracking && address != nil:
		e.address(address)
	default:
		e.tag(wire.TagNull)
	}
	e.count(len(about.fields))
	for at, field := range about.fields {
		e.raw(about.names[at])
		if e.isTracking && !isObservable(v.Field(field)) {
			// The rest of the object still tells which fields change.
			e.tag(wire.TagUnobservable)
			continue
		}
		e.value(v.Field(field))
	}
}

func isObservable(v reflect.Value) bool {
	switch v.Kind() {
	case reflect.Func, reflect.Chan, reflect.UnsafePointer:
		return false
	default:
		return true
	}
}
