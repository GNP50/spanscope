package spanscope

import (
	"context"
	"errors"
	"fmt"
	"os"
	"reflect"
	"sync"
	"sync/atomic"

	"github.com/GNP50/spanscope/languages/go/internal/record"
	"github.com/GNP50/spanscope/languages/go/internal/wire"
)

// ErrVerify says that a stored result differs from a new one: the function depends on
// something that is not part of the key.
var ErrVerify = errors.New("another result for the same key")

// Memo keeps the results of a function that depends only on its key.
//
//	var areas = spanscope.NewMemo[Size, float64]("area", spanscope.MaxEntries(1000))
//
//	func area(ctx context.Context, size Size) (float64, error) {
//		return areas.Get(ctx, size, func() (float64, error) { ... })
//	}
//
// The whole key is compared by its content, so slices, maps, and pointers to structs can be
// part of it. Callers share the stored result, so nobody may change it. No lock is held while
// the function runs: two goroutines may compute the same result, and the first one is kept.
// Works with and without a profile.
type Memo[K, V any] struct {
	name    string
	options memoOptions
	mu      sync.RWMutex
	results map[string]*V
	bytes   int
	counts  [6]atomic.Uint64
}

type memoOptions struct {
	maxEntries, maxBytes int
	isClearing           bool
	toggle, verifyWith   string
	isVerifying          bool
	keepsNil             bool
}

// MemoOption is an argument of [NewMemo].
type MemoOption func(*memoOptions)

// MaxEntries limits how many results are kept.
func MaxEntries(count int) MemoOption { return func(o *memoOptions) { o.maxEntries = count } }

// MaxBytes limits the size of keys and results, as estimated from their content.
func MaxBytes(count int) MemoOption { return func(o *memoOptions) { o.maxBytes = count } }

// ClearWhenFull starts again from empty. If left out, a full cache keeps what it has.
func ClearWhenFull() MemoOption { return func(o *memoOptions) { o.isClearing = true } }

// Toggle names an environment variable that switches the cache off when it is 0.
func Toggle(variable string) MemoOption { return func(o *memoOptions) { o.toggle = variable } }

// Verify computes every result again and returns [ErrVerify] when it differs, for tests.
func Verify() MemoOption { return func(o *memoOptions) { o.isVerifying = true } }

// VerifyWith does the same while the environment variable is 1.
func VerifyWith(variable string) MemoOption {
	return func(o *memoOptions) { o.verifyWith = variable }
}

// KeepNil also stores results that are nil.
func KeepNil() MemoOption { return func(o *memoOptions) { o.keepsNil = true } }

// NewMemo makes a cache. Its name is the one in the profile.
func NewMemo[K, V any](name string, options ...MemoOption) *Memo[K, V] {
	memo := &Memo[K, V]{name: name, results: map[string]*V{}}
	memo.options.maxEntries, memo.options.maxBytes = -1, -1
	for _, set := range options {
		set(&memo.options)
	}
	return memo
}

// Get returns the result for a key, and calls the function if there is none. An error is
// returned and not stored. Get panics if the key holds something that cannot be compared,
// such as a function or a channel, like a map does.
func (m *Memo[K, V]) Get(ctx context.Context, key K, compute func() (V, error)) (V, error) {
	if m.options.toggle != "" && os.Getenv(m.options.toggle) == "0" {
		m.count(wire.MemoBypass, 1)
		m.tell(ctx, "bypass")
		return compute()
	}
	encoded := encode(key, false)
	if encoded == nil {
		panic(fmt.Sprintf("spanscope: a part of the key of %s cannot be compared: %T", m.name, key))
	}
	defer encoded.free()
	m.mu.RLock()
	found := m.results[string(encoded.bytes)]
	m.mu.RUnlock()
	if found != nil {
		m.count(wire.MemoHit, 1)
		m.tell(ctx, "hit")
		if m.options.isVerifying ||
			(m.options.verifyWith != "" && os.Getenv(m.options.verifyWith) == "1") {
			return m.verify(*found, compute)
		}
		return *found, nil
	}
	m.count(wire.MemoMiss, 1)
	m.tell(ctx, "miss")
	result, err := compute()
	if err != nil || (!m.options.keepsNil && isNil(result)) {
		return result, err
	}
	return m.insert(string(encoded.bytes), result), nil
}

func (m *Memo[K, V]) insert(key string, result V) V {
	size := 0
	if m.options.maxBytes >= 0 {
		size = len(key)
		if encoded := encode(result, false); encoded != nil {
			size += len(encoded.bytes)
			encoded.free()
		}
	}
	m.mu.Lock()
	if found := m.results[key]; found != nil {
		m.mu.Unlock()
		return *found
	}
	entries, bytes := m.options.maxEntries, m.options.maxBytes
	dropped := 0
	if (entries >= 0 && len(m.results) >= entries) || (bytes >= 0 && m.bytes+size > bytes) {
		if !m.options.isClearing || entries == 0 || (bytes >= 0 && size > bytes) {
			m.mu.Unlock()
			return result
		}
		dropped = len(m.results)
		clear(m.results)
		m.bytes = 0
	}
	m.results[key] = &result
	m.bytes += size
	count, total := len(m.results), m.bytes
	m.mu.Unlock()
	if dropped > 0 {
		m.count(wire.MemoEviction, uint64(dropped))
	}
	m.count(wire.MemoInsert, 1)
	m.event(wire.MemoEntries, uint64(count))
	m.event(wire.MemoBytes, uint64(total))
	return result
}

func (m *Memo[K, V]) verify(stored V, compute func() (V, error)) (V, error) {
	again, err := compute()
	if err == nil {
		one, other := encode(stored, false), encode(again, false)
		if one == nil || other == nil || string(one.bytes) == string(other.bytes) {
			return stored, nil
		}
		err = fmt.Errorf("spanscope: %s: %w", m.name, ErrVerify)
	}
	m.count(wire.MemoVerifyFailure, 1)
	return again, err
}

func isNil(result any) bool {
	v := reflect.ValueOf(result)
	switch v.Kind() {
	case reflect.Invalid:
		return true
	case reflect.Pointer, reflect.Map, reflect.Slice, reflect.Func, reflect.Chan, reflect.Interface:
		return v.IsNil()
	default:
		return false
	}
}

func (m *Memo[K, V]) count(operation int, amount uint64) {
	m.counts[operation].Add(amount)
	m.event(operation, amount)
}

func (m *Memo[K, V]) event(operation int, amount uint64) {
	if !record.Ready() {
		return
	}
	if id, ok := record.Name(m.name); ok {
		record.Count(id, uint64(operation), amount)
	}
}

// tell says in the run whether it needed the function.
func (m *Memo[K, V]) tell(ctx context.Context, what string) {
	FromContext(ctx).Attribute("memo."+m.name, what)
}

// MemoStats are the counters of a cache.
type MemoStats struct {
	Hits, Misses, Inserts, Evictions, Bypasses, VerifyFailures uint64
	Entries                                                    int
	// Estimated, and only counted with MaxBytes.
	Bytes int
}

// Stats returns the counters.
func (m *Memo[K, V]) Stats() MemoStats {
	m.mu.RLock()
	defer m.mu.RUnlock()
	return MemoStats{
		Hits:           m.counts[wire.MemoHit].Load(),
		Misses:         m.counts[wire.MemoMiss].Load(),
		Inserts:        m.counts[wire.MemoInsert].Load(),
		Evictions:      m.counts[wire.MemoEviction].Load(),
		Bypasses:       m.counts[wire.MemoBypass].Load(),
		VerifyFailures: m.counts[wire.MemoVerifyFailure].Load(),
		Entries:        len(m.results),
		Bytes:          m.bytes,
	}
}

// Clear empties the cache and returns how many results it held.
func (m *Memo[K, V]) Clear() int {
	m.mu.Lock()
	count := len(m.results)
	clear(m.results)
	m.bytes = 0
	m.mu.Unlock()
	m.event(wire.MemoEntries, 0)
	m.event(wire.MemoBytes, 0)
	return count
}
