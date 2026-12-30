// Command spanscope makes reports of profiles, and measures programs without a change to them.
package main

import (
	"errors"
	"flag"
	"fmt"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"strings"
	"syscall"

	spanscope "github.com/GNP50/spanscope/languages/go"
	"github.com/GNP50/spanscope/languages/go/internal/record"
)

const usage = `usage: spanscope run [options] package [arguments]
       spanscope report PROFILE [options]

run     Measures the functions of a program without a change to it.
report  Makes a report from a profile. See "spanscope report --help".
`

const runUsage = `usage: spanscope run [options] package [arguments]

Builds a program like "go run", with a span in each function of its module, and runs it. The
files stay as they are, go.mod too.
Functions that call nothing and have no loop are left out.

  -o FILE        the profile, spanscope.json if left out
  -include PATH  measure this package instead, or all below it with /...; can be repeated
  -exclude PATH  leave out this package; can be repeated
`

type list []string

func (l *list) String() string { return strings.Join(*l, ",") }

func (l *list) Set(value string) error {
	*l = append(*l, value)
	return nil
}

func main() {
	arguments := os.Args[1:]
	command := "help"
	if len(arguments) > 0 {
		command = strings.TrimLeft(arguments[0], "-")
		arguments = arguments[1:]
	}
	switch command {
	case "run":
		os.Exit(run(arguments))
	case "report":
		output, message, success := record.Report(arguments)
		fmt.Print(output)
		fmt.Fprint(os.Stderr, message)
		if !success {
			os.Exit(1)
		}
	case "version", "V":
		fmt.Println("spanscope", spanscope.Version)
	case "help", "h":
		fmt.Print(usage)
	default:
		fmt.Fprint(os.Stderr, usage)
		os.Exit(2)
	}
}

func run(arguments []string) int {
	var include, exclude list
	flags := flag.NewFlagSet("run", flag.ContinueOnError)
	flags.Usage = func() { fmt.Fprint(flags.Output(), runUsage) }
	output := flags.String("o", "", "")
	flags.Var(&include, "include", "")
	flags.Var(&exclude, "exclude", "")
	if err := flags.Parse(arguments); err != nil {
		if errors.Is(err, flag.ErrHelp) {
			return 0
		}
		return 2
	}
	rest := flags.Args()
	if len(rest) == 0 {
		flags.Usage()
		return 2
	}
	// Like `go run`: a package, or some files.
	count := 1
	for count < len(rest) && strings.HasSuffix(rest[0], ".go") && strings.HasSuffix(rest[count], ".go") {
		count++
	}
	folder, err := os.MkdirTemp("", "spanscope-")
	if err != nil {
		return failed(err)
	}
	defer os.RemoveAll(folder)
	options, err := instrument(rest[:count], include, exclude, folder)
	if err != nil {
		return failed(err)
	}
	program := filepath.Join(folder, programName(rest[0]))
	build := append(append([]string{"build"}, options...), "-o", program)
	if err := goCommand(append(build, rest[:count]...)...).Run(); err != nil {
		return failed(fmt.Errorf("could not build the program: %w", err))
	}
	command := exec.Command(program, rest[count:]...)
	command.Stdin, command.Stdout, command.Stderr = os.Stdin, os.Stdout, os.Stderr
	if *output != "" {
		command.Env = append(os.Environ(), "SPANSCOPE_OUTPUT="+*output)
	}
	// The terminal sends an interrupt to the program as well, which decides what happens.
	signals := make(chan os.Signal, 1)
	signal.Notify(signals, os.Interrupt, syscall.SIGTERM)
	if err := command.Start(); err != nil {
		return failed(err)
	}
	go func() {
		for received := range signals {
			if received == syscall.SIGTERM {
				_ = command.Process.Signal(received)
			}
		}
	}()
	if err := command.Wait(); err != nil {
		var exit *exec.ExitError
		if errors.As(err, &exit) {
			return max(exit.ExitCode(), 1)
		}
		return failed(err)
	}
	return 0
}

func programName(path string) string {
	name := strings.TrimSuffix(filepath.Base(path), ".go")
	if absolute, err := filepath.Abs(path); err == nil && (name == "." || name == "..") {
		name = filepath.Base(absolute)
	}
	if filepath.Separator == '\\' {
		name += ".exe"
	}
	return name
}

func failed(err error) int {
	fmt.Fprintln(os.Stderr, "spanscope:", err)
	return 1
}

func goCommand(arguments ...string) *exec.Cmd {
	command := exec.Command("go", arguments...)
	command.Stderr = os.Stderr
	return command
}
