// A program without marks, with the kinds of functions and goroutines that need care.
package main

import (
	"fmt"
	"log"
	"os"
	"sync"

	"example.com/app/lib"
)

type worker[K comparable] struct{ sum int }

func (w *worker[K]) Work(_ K, all *sync.WaitGroup) {
	defer all.Done()
	w.sum = lib.Sum(1000)
	lib.Recursive(2)
}

func generic[A any](_ A, all *sync.WaitGroup) { defer all.Done(); lib.Sum(10) }

func argument() int { return lib.Sum(5) }

func tiny() int { return 3 }

func main() {
	var all sync.WaitGroup
	w := &worker[string]{}
	all.Add(5)
	go w.Work("a", &all)
	go generic(3, &all)
	go generic[int64](int64(argument()), &all)
	go func(count int) { defer all.Done(); lib.Sum(count) }(argument())
	function := func(count int, _ *int, all *sync.WaitGroup) { defer all.Done(); lib.Sum(count) }
	go function(2, nil, &all)
	all.Wait()
	func() {
		defer func() { fmt.Println("caught", recover()) }()
		lib.Panics()
	}()
	if len(os.Args) > 1 {
		log.SetFlags(log.Lshortfile)
		log.Fatalf("bye %s", os.Args[1])
	}
	fmt.Println("ok", w.sum, tiny())
}
