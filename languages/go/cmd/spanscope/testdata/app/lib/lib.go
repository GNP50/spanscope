package lib

func Sum(count int) (sum int) {
	for number := range count {
		sum += number
	}
	return
}

func Recursive(depth int) {
	if depth > 0 {
		Recursive(depth - 1)
	}
}

func Panics() { Sum(1); panic("boom") }
