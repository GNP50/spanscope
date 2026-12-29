package spanscope

import (
	"fmt"
	"reflect"
	"strings"

	"github.com/GNP50/spanscope/languages/go/internal/clock"
	"github.com/GNP50/spanscope/languages/go/internal/record"
	"github.com/GNP50/spanscope/languages/go/internal/wire"
)

// data is what a call declared and what must be read again when it ends.
type data struct {
	writes  []Option
	tracked []any
	// Whether the result is compared, and whether it is new data.
	isProbed, isFlow bool
}

func (s *Span) begin(name string, options []Option) {
	reads := 0
	isShown, isReading := false, false
	for at := range options {
		switch options[at].kind {
		case optionReads, optionUpdates:
			reads++
			isReading = true
		case optionShow:
			isShown = true
		case optionSize:
			s.Size(options[at].number)
		case optionArguments, optionWrites, optionTrack, optionLabels:
			isReading = true
		}
	}
	if !isReading {
		return
	}
	start := clock.Now()
	var kept data
	for at := range options {
		option := &options[at]
		switch option.kind {
		case optionArguments:
			kept.isProbed = true
			s.arguments(option.values, isShown)
		case optionReads, optionUpdates:
			reads--
			kept.isFlow = true
			access(s.frame, 0, option.name, option.value, reads > 0)
			if option.kind == optionUpdates {
				kept.writes = append(kept.writes, *option)
			}
		case optionWrites:
			kept.isFlow = true
			kept.writes = append(kept.writes, *option)
		case optionTrack:
			kept.tracked = append(kept.tracked, option.value)
			track(s.frame, 0, option.value)
		case optionLabels:
			s.setLabels(name)
		}
	}
	if kept.isProbed || kept.isFlow || kept.tracked != nil {
		s.data = &kept
	}
	s.frame.Worked(start)
}

func (d *data) after(frame *record.Frame, flags uint32, options []EndOption) {
	start := clock.Now()
	var results []any
	if flags == 0 {
		for _, option := range options {
			if option.result != nil {
				results = append(results, option.result)
			}
		}
	}
	if d.isProbed {
		for _, result := range results {
			if encoded := encode(pointed(result), false); encoded != nil {
				frame.Payload(wire.KindProbeResult, 0, encoded.bytes)
				encoded.free()
			}
		}
	}
	if d.isFlow {
		left := len(d.writes) + len(results)
		for _, write := range d.writes {
			left--
			access(frame, record.Exit, write.name, write.value, left > 0)
		}
		for _, result := range results {
			left--
			access(frame, record.Exit, "result", result, left > 0)
		}
	}
	for _, object := range d.tracked {
		track(frame, record.Exit, object)
	}
	frame.Worked(start)
}

// pointed returns what a pointer to a result points to.
func pointed(pointer any) any {
	value := reflect.ValueOf(pointer)
	if value.Kind() == reflect.Pointer && !value.IsNil() {
		return value.Elem().Interface()
	}
	return pointer
}

func (s *Span) arguments(values []any, isShown bool) {
	encoded := encode(values, false)
	if encoded == nil {
		s.frame.Event(wire.KindProbeArguments, 0, 0)
		return
	}
	s.frame.Payload(wire.KindProbeArguments, 0, encoded.bytes)
	encoded.free()
	if isShown {
		var texts []string
		for _, value := range values {
			texts = append(texts, fmt.Sprintf("%#v", value))
		}
		text := strings.Join(texts, ", ")
		s.frame.Payload(wire.KindProbeText, 0, []byte(text[:min(len(text), 1000)]))
	}
}

func access(frame *record.Frame, flags uint32, name string, value any, more bool) {
	id, ok := record.Name(name)
	if !ok {
		return
	}
	if more {
		flags |= record.More
	}
	encoded := encodeDatum(value)
	frame.Payload(wire.KindFlow|flags, id, encoded.bytes)
	encoded.free()
}

func track(frame *record.Frame, flags uint32, object any) {
	if encoded := encode(object, true); encoded != nil {
		frame.Payload(wire.KindTrack|flags, 0, encoded.bytes)
		encoded.free()
	}
}
