package spanscope

import (
	"encoding/hex"
	"encoding/json"
	"math"
	"math/big"
	"os"
	"strconv"
	"testing"
	"time"
)

// build makes the Go value of an example. What Go does not have is written in its place.
func build(t *testing.T, e *encoder, value []any) {
	list := func(at int) []any { found, _ := value[at].([]any); return found }
	switch value[0] {
	case "null":
		e.any(nil)
	case "bool":
		e.any(value[1])
	case "integer":
		number, _ := new(big.Int).SetString(value[1].(string), 10)
		if number.IsInt64() {
			e.any(number.Int64())
			return
		}
		e.any(number)
	case "float":
		bits, err := strconv.ParseUint(value[1].(string), 16, 64)
		if err != nil {
			t.Fatal(err)
		}
		e.any(math.Float64frombits(bits))
	case "text":
		e.any(value[1])
	case "bytes":
		content, _ := hex.DecodeString(value[1].(string))
		e.any(content)
	case "list":
		e.tag(7)
		e.count(len(list(1)))
		for _, item := range list(1) {
			build(t, e, item.([]any))
		}
	default:
		t.Fatalf("no such value: %v", value)
	}
}

func TestExamplesOfEveryLanguage(t *testing.T) {
	content, err := os.ReadFile("../../conformance/values.json")
	if err != nil {
		t.Fatal(err)
	}
	var examples []struct {
		Value []any
		Bytes string
	}
	if err := json.Unmarshal(content, &examples); err != nil {
		t.Fatal(err)
	}
	count := 0
	for _, example := range examples {
		if !isSimple(example.Value) {
			continue
		}
		count++
		e := newEncoder(false)
		build(t, e, example.Value)
		if got := hex.EncodeToString(e.bytes); got != example.Bytes {
			t.Errorf("%v: %s, not %s", example.Value, got, example.Bytes)
		}
		e.free()
	}
	if count < 38 {
		t.Errorf("only %d examples", count)
	}
}

func isSimple(value []any) bool {
	switch value[0] {
	case "list":
		for _, item := range value[1].([]any) {
			if !isSimple(item.([]any)) {
				return false
			}
		}
		return true
	case "tuple", "set", "map", "object", "buffer", "unobservable":
		return false
	default:
		return true
	}
}

func bytesOf(t *testing.T, value any) string {
	t.Helper()
	encoded := encode(value, false)
	if encoded == nil {
		return "unobservable"
	}
	defer encoded.free()
	return hex.EncodeToString(encoded.bytes)
}

type Point struct{ x, y float64 }

func TestTypesOfGo(t *testing.T) {
	type order struct {
		number int `spanscope:"id"`
		items  []string
		cache  func() `spanscope:"-"`
	}
	numbers := []float64{1}
	for _, example := range []struct {
		value any
		want  string
	}{
		{map[string]struct{}{"b": {}, "aa": {}, "a": {}}, "090300000005010000006105010000006205020000006161"},
		{map[string]int{"b": 1, "a": 2}, "0a02000000050100000061030100000002050100000062030100000001"},
		{map[int]any{10: "x", 9: []any{}}, "0a02000000030100000009070000000003010000000a050100000078"},
		{Point{1, 2}, "0b0f0000007370616e73636f70652e506f696e740002000000010000007804000000000000f03f0100000079040000000000000040"},
		{&order{7, []string{"a"}, func() {}}, "0b0f0000007370616e73636f70652e6f7264657203010000000702000000060000006e756d626572030100000007050000006974656d730701000000050100000061"},
		{numbers, "0c0300000066363408000000000000000000f03f"},
		{[]byte{0x30}, "060100000030"},
		{uint64(math.MaxUint64), "0309000000ffffffffffffffff00"},
		{int8(-128), "030200000080ff"},
		{(*Point)(nil), "00"},
		{[]string(nil), "0700000000"},
		{func() {}, "unobservable"},
		{[]any{make(chan int)}, "unobservable"},
	} {
		if got := bytesOf(t, example.value); got != example.want {
			t.Errorf("%T: %s, not %s", example.value, got, example.want)
		}
	}
	moment := time.Now()
	if bytesOf(t, moment) != bytesOf(t, moment.Round(0)) {
		t.Error("the monotonic clock is part of a time")
	}
	type ring struct{ next *ring }
	endless := &ring{}
	endless.next = endless
	if bytesOf(t, endless) != "unobservable" {
		t.Error("an endless value has an end")
	}
	if bytesOf(t, []int32{1}) == bytesOf(t, []uint32{1}) {
		t.Error("types are mixed up")
	}
}

func TestDatum(t *testing.T) {
	values := []int{1, 2}
	direct, pointer := encodeDatum(values), encodeDatum(&values)
	if string(direct.bytes) != string(pointer.bytes) {
		t.Error("a pointer to a slice is another datum than the slice")
	}
	if encodeDatum(nil) == nil || encodeDatum(func() {}) == nil {
		t.Error("no datum")
	}
}
