package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"go/ast"
	"go/importer"
	"go/parser"
	"go/token"
	"go/types"
	"io"
	"os"
	"path"
	"path/filepath"
	"runtime"
	"runtime/debug"
	"slices"
	"strings"

	spanscope "github.com/GNP50/spanscope/languages/go"
)

const (
	module      = "github.com/GNP50/spanscope/languages/go"
	autoPackage = module + "/auto"
	// How the inserted code calls it. No program has such a name.
	helper = "spanscope_auto"
)

type listed struct {
	Dir        string
	ImportPath string
	Name       string
	Export     string
	Standard   bool
	GoFiles    []string
	ImportMap  map[string]string
	Module     *struct {
		Path string
		Main bool
		Dir  string
	}
}

// instrument writes changed copies of the files of a program and returns the options for
// `go build` that use them. Nothing is inserted at a new line, so that every message still
// names the right one.
func instrument(program, include, exclude []string, folder string) ([]string, error) {
	changed, err := newModule(folder)
	if err != nil {
		return nil, err
	}
	if output, err := goCommand("list", "-find", autoPackage).CombinedOutput(); err != nil {
		if err := changed.require(); err != nil {
			return nil, fmt.Errorf("%w\n%s", err, output)
		}
	}
	arguments := []string{"list", "-deps", "-export", "-json=Dir,ImportPath,Name,Export,Standard,GoFiles,ImportMap,Module"}
	arguments = append(arguments, changed.options...)
	command := goCommand(append(arguments, program...)...)
	output, err := command.Output()
	if err != nil {
		return nil, fmt.Errorf("could not load the program: %w", err)
	}
	exports := map[string]string{}
	var packages []*listed
	for decoder := json.NewDecoder(bytes.NewReader(output)); ; {
		found := &listed{}
		if err := decoder.Decode(found); err == io.EOF {
			break
		} else if err != nil {
			return nil, err
		}
		exports[found.ImportPath] = found.Export
		if isWanted(found, include, exclude) {
			packages = append(packages, found)
		}
	}
	if len(packages) == 0 {
		return nil, errors.New("no package to measure")
	}
	moved, err := changed.copy(packages)
	if err != nil {
		return nil, err
	}
	replaced := map[string]string{}
	var files []*source
	handlesSignals := false
	for _, one := range packages {
		sources, err := one.read(exports)
		if err != nil {
			return nil, err
		}
		for _, file := range sources {
			file.functions(one)
			for _, spec := range file.syntax.Imports {
				handlesSignals = handlesSignals || spec.Path.Value == `"os/signal"`
			}
		}
		files = append(files, sources...)
	}
	for number, file := range files {
		if len(file.edits) == 0 {
			continue
		}
		copied := filepath.Join(folder, fmt.Sprintf("%d_%s", number, filepath.Base(file.path)))
		if err := os.WriteFile(copied, file.text(handlesSignals), 0o600); err != nil {
			return nil, err
		}
		for from, to := range moved {
			if rest, ok := strings.CutPrefix(file.path, from+string(filepath.Separator)); ok {
				file.path = filepath.Join(to, rest)
			}
		}
		replaced[file.path] = copied
	}
	content, err := json.Marshal(map[string]any{"Replace": replaced})
	if err != nil {
		return nil, err
	}
	overlay := filepath.Join(folder, "overlay.json")
	return append(changed.options, "-overlay", overlay), os.WriteFile(overlay, content, 0o600)
}

// changedModule is a copy of the go.mod of the program, made when it needs a change.
type changedModule struct {
	folder string
	// The go.mod of the program, and where Go puts downloaded modules.
	own, cache string
	// What makes Go use the copy.
	options []string
}

func newModule(folder string) (*changedModule, error) {
	output, err := goCommand("env", "GOMODCACHE", "GOMOD").Output()
	if err != nil {
		return nil, err
	}
	cache, own, _ := strings.Cut(strings.TrimSpace(string(output)), "\n")
	own = strings.TrimSpace(own)
	if own == "" || own == os.DevNull {
		return nil, errors.New("the program needs a go.mod: go mod init NAME")
	}
	return &changedModule{folder: folder, own: own, cache: strings.TrimSpace(cache)}, nil
}

func (m *changedModule) edit(changes ...string) error {
	copied := filepath.Join(m.folder, "go.mod")
	if m.options == nil {
		for _, name := range []string{"go.mod", "go.sum"} {
			content, err := os.ReadFile(filepath.Join(filepath.Dir(m.own), name))
			if err != nil && !os.IsNotExist(err) {
				return err
			}
			if err := os.WriteFile(filepath.Join(m.folder, name), content, 0o600); err != nil {
				return err
			}
		}
		m.options = []string{"-modfile", copied, "-mod=mod"}
		changes = append(relative(m.own), changes...)
	}
	return goCommand(append(append([]string{"mod", "edit"}, changes...), copied)...).Run()
}

// require adds this module, in the version of the command.
func (m *changedModule) require() error {
	version := "v" + spanscope.Version
	if about, ok := debug.ReadBuildInfo(); ok && about.Main.Path == module &&
		strings.HasPrefix(about.Main.Version, "v") && !strings.Contains(about.Main.Version, "+dirty") {
		version = about.Main.Version
	}
	// A command that was built in a clone uses that clone.
	_, file, _, _ := runtime.Caller(0)
	clone := filepath.Join(filepath.Dir(file), "..", "..")
	if _, err := os.Stat(filepath.Join(clone, "go.mod")); err == nil && !strings.HasPrefix(clone, m.cache) {
		return m.edit("-require="+module+"@"+version, "-replace="+module+"="+clone)
	}
	return m.edit("-require=" + module + "@" + version)
}

// copy copies the modules that were downloaded, because Go replaces no file among them. It
// returns where they are now.
func (m *changedModule) copy(packages []*listed) (map[string]string, error) {
	moved := map[string]string{}
	var changes []string
	for _, one := range packages {
		if one.Module == nil || moved[one.Module.Dir] != "" || !strings.HasPrefix(one.Module.Dir, m.cache) {
			continue
		}
		target := filepath.Join(m.folder, fmt.Sprintf("module%d", len(moved)))
		if err := os.CopyFS(target, os.DirFS(one.Module.Dir)); err != nil {
			return nil, err
		}
		if _, err := os.Stat(filepath.Join(target, "go.mod")); err != nil {
			content := "module " + one.Module.Path + "\n"
			if err := os.WriteFile(filepath.Join(target, "go.mod"), []byte(content), 0o600); err != nil {
				return nil, err
			}
		}
		moved[one.Module.Dir] = target
		changes = append(changes, "-replace="+one.Module.Path+"="+target)
	}
	if len(changes) == 0 {
		return moved, nil
	}
	return moved, m.edit(changes...)
}

// relative returns the changes that keep the folders in a go.mod right when it is elsewhere.
func relative(file string) []string {
	output, err := goCommand("mod", "edit", "-json", file).Output()
	var content struct {
		Replace []struct {
			Old, New struct{ Path, Version string }
		}
	}
	if err != nil || json.Unmarshal(output, &content) != nil {
		return nil
	}
	var changes []string
	for _, one := range content.Replace {
		if strings.HasPrefix(one.New.Path, ".") {
			old := one.Old.Path
			if one.Old.Version != "" {
				old += "@" + one.Old.Version
			}
			changes = append(changes, "-replace="+old+"="+filepath.Join(filepath.Dir(file), one.New.Path))
		}
	}
	return changes
}

func isWanted(one *listed, include, exclude []string) bool {
	if one.Standard || (one.Module != nil && one.Module.Path == module && one.Name != "main") {
		return false
	}
	matches := func(pattern string) bool {
		if below, ok := strings.CutSuffix(pattern, "/..."); ok {
			return one.ImportPath == below || strings.HasPrefix(one.ImportPath, below+"/")
		}
		return one.ImportPath == pattern
	}
	if slices.ContainsFunc(exclude, matches) {
		return false
	}
	// The function main starts and ends the run, whatever is measured.
	if one.Name == "main" {
		return true
	}
	if len(include) > 0 {
		return slices.ContainsFunc(include, matches)
	}
	return one.Module == nil || one.Module.Main
}

type edit struct {
	at, end int
	text    string
}

type source struct {
	path     string
	content  []byte
	set      *token.FileSet
	syntax   *ast.File
	info     *types.Info
	edits    []edit
	places   []string
	prefix   string
	number   int
	declared []string
}

func (p *listed) read(exports map[string]string) ([]*source, error) {
	set := token.NewFileSet()
	info := &types.Info{Types: map[ast.Expr]types.TypeAndValue{}, Uses: map[*ast.Ident]types.Object{}}
	var sources []*source
	var files []*ast.File
	for number, name := range p.GoFiles {
		file := name
		if !filepath.IsAbs(file) {
			file = filepath.Join(p.Dir, name)
		}
		content, err := os.ReadFile(file)
		if err != nil {
			return nil, err
		}
		syntax, err := parser.ParseFile(set, file, content, parser.ParseComments|parser.SkipObjectResolution)
		if err != nil {
			return nil, err
		}
		files = append(files, syntax)
		sources = append(sources, &source{
			path: file, content: content, set: set, syntax: syntax, info: info, number: number,
		})
	}
	settings := types.Config{
		Importer: importer.ForCompiler(set, "gc", func(path string) (io.ReadCloser, error) {
			if mapped, ok := p.ImportMap[path]; ok {
				path = mapped
			}
			if exports[path] == "" {
				return nil, fmt.Errorf("no export data for %s", path)
			}
			return os.Open(exports[path])
		}),
		// Types only say how to copy arguments. Files that need cgo are not read.
		Error: func(error) {},
	}
	_, _ = settings.Check(p.ImportPath, set, files, info)
	return sources, nil
}

func (s *source) offset(position token.Pos) int { return s.set.Position(position).Offset }

func (s *source) insert(at token.Pos, text string) {
	s.edits = append(s.edits, edit{s.offset(at), s.offset(at), text})
}

func (s *source) textOf(node ast.Node) string {
	return string(s.content[s.offset(node.Pos()):s.offset(node.End())])
}

// functions decides what to insert into a file.
func (s *source) functions(p *listed) {
	name := p.ImportPath
	if p.Module != nil && p.Module.Main {
		name = strings.TrimPrefix(strings.TrimPrefix(name, p.Module.Path), "/")
	}
	if name == "" || p.Name == "main" || strings.HasPrefix(name, "command-line-arguments") {
		name = p.Name
	}
	for _, declaration := range s.syntax.Decls {
		function, ok := declaration.(*ast.FuncDecl)
		if !ok || function.Body == nil || hasPragma(function) {
			continue
		}
		isMain := p.Name == "main" && function.Recv == nil && function.Name.Name == "main"
		if isMain || s.isWorthwhile(function.Body) {
			place := fmt.Sprintf("&spanscope_places%d[%d]", s.number, len(s.places))
			line := s.set.Position(function.Pos()).Line
			s.places = append(s.places, fmt.Sprintf("{Name: %q, File: %q, Line: %d}",
				name+"."+receiver(function)+function.Name.Name, s.path, line))
			if isMain {
				s.insert(function.Body.Lbrace+1, " defer "+helper+".Main("+place+", @signals@)();")
			} else {
				s.insert(function.Body.Lbrace+1, " defer "+helper+".Enter("+place+").Leave();")
			}
		}
		ast.Inspect(function.Body, func(node ast.Node) bool {
			switch node := node.(type) {
			case *ast.GoStmt:
				s.goroutine(node)
			case *ast.CallExpr:
				s.exit(node)
			}
			return true
		})
	}
	if len(s.edits) > 0 {
		s.insert(s.syntax.Name.End(), "; import "+helper+" "+fmt.Sprintf("%q", autoPackage))
	}
}

func hasPragma(function *ast.FuncDecl) bool {
	if function.Doc == nil {
		return false
	}
	return slices.ContainsFunc(function.Doc.List, func(comment *ast.Comment) bool {
		return strings.HasPrefix(comment.Text, "//go:nosplit") ||
			strings.HasPrefix(comment.Text, "//go:linkname") ||
			strings.HasPrefix(comment.Text, "//export ")
	})
}

func receiver(function *ast.FuncDecl) string {
	if function.Recv == nil || len(function.Recv.List) == 0 {
		return ""
	}
	of := function.Recv.List[0].Type
	for {
		switch found := of.(type) {
		case *ast.StarExpr:
			of = found.X
		case *ast.ParenExpr:
			of = found.X
		case *ast.IndexExpr:
			of = found.X
		case *ast.IndexListExpr:
			of = found.X
		case *ast.Ident:
			return found.Name + "."
		default:
			return ""
		}
	}
}

// isWorthwhile is false for a function so small that a span would take most of its time.
func (s *source) isWorthwhile(body *ast.BlockStmt) bool {
	found := false
	ast.Inspect(body, func(node ast.Node) bool {
		switch node := node.(type) {
		case *ast.ForStmt, *ast.RangeStmt, *ast.SelectStmt, *ast.GoStmt:
			found = true
		case *ast.CallExpr:
			about := s.info.Types[node.Fun]
			found = found || (!about.IsBuiltin() && !about.IsType())
		}
		return !found
	})
	return found
}

// goroutine tells a new goroutine which call started it. Go evaluates the function and its
// arguments before the goroutine begins, and so does the changed statement.
func (s *source) goroutine(statement *ast.GoStmt) {
	call := statement.Call
	begin := "{ spanscope_fork := " + helper + ".Fork(); "
	attach := " defer " + helper + ".Attach(spanscope_fork)();"
	if literal, ok := call.Fun.(*ast.FuncLit); ok {
		s.insert(statement.Pos(), begin)
		s.insert(literal.Body.Lbrace+1, attach)
		s.insert(statement.End(), " }")
		return
	}
	about := s.info.Types[call.Fun]
	if about.IsBuiltin() || about.IsType() || !isKnown(about.Type) {
		return
	}
	var names, values []string
	copied := func(expression ast.Expr) {
		at := s.offset(expression.Pos())
		names = append(names, fmt.Sprintf("spanscope_%d", len(names)))
		values = append(values, string(s.content[at:s.offset(expression.End())]))
		s.edits = append(s.edits, edit{at, s.offset(expression.End()), names[len(names)-1]})
	}
	before := len(s.edits)
	// Before the edits of the call: some are at the same place.
	s.insert(call.Pos(), "func() {"+attach+" ")
	if !s.isDeclared(call.Fun) {
		copied(call.Fun)
	}
	for _, argument := range call.Args {
		about := s.info.Types[argument]
		if _, isTuple := about.Type.(*types.Tuple); isTuple || !isKnown(about.Type) {
			s.edits = s.edits[:before]
			return
		}
		basic, isBasic := about.Type.(*types.Basic)
		isUntyped := isBasic && basic.Info()&types.IsUntyped != 0
		if about.Value == nil && !about.IsNil() && !isUntyped {
			copied(argument)
		}
	}
	if len(names) > 0 {
		begin += strings.Join(names, ", ") + " := " + strings.Join(values, ", ") + "; "
	}
	s.insert(statement.Pos(), begin)
	s.insert(statement.End(), " }() }")
}

func isKnown(t types.Type) bool { return t != nil && t != types.Typ[types.Invalid] }

// isDeclared is true for a function of a package, which is the same at any time.
func (s *source) isDeclared(expression ast.Expr) bool {
	switch found := expression.(type) {
	case *ast.Ident:
		_, ok := s.info.Uses[found].(*types.Func)
		return ok
	case *ast.SelectorExpr:
		of, ok := found.X.(*ast.Ident)
		if !ok {
			return false
		}
		_, isPackage := s.info.Uses[of].(*types.PkgName)
		_, isFunction := s.info.Uses[found.Sel].(*types.Func)
		return isPackage && isFunction
	case *ast.IndexExpr:
		return s.isDeclared(found.X)
	case *ast.IndexListExpr:
		return s.isDeclared(found.X)
	default:
		return false
	}
}

// exit replaces the functions that end a program without its deferred calls.
func (s *source) exit(call *ast.CallExpr) {
	selector, ok := call.Fun.(*ast.SelectorExpr)
	if !ok {
		return
	}
	function, ok := s.info.Uses[selector.Sel].(*types.Func)
	if !ok || function.Pkg() == nil || function.Signature().Recv() != nil {
		return
	}
	switch path.Join(function.Pkg().Path(), function.Name()) {
	case "os/Exit", "log/Fatal", "log/Fatalf", "log/Fatalln":
		s.edits = append(s.edits, edit{
			s.offset(selector.Pos()), s.offset(selector.End()), helper + "." + function.Name(),
		})
		// The import is still used.
		s.declared = append(s.declared, "var _ = "+s.textOf(selector))
	}
}

func (s *source) text(handlesSignals bool) []byte {
	slices.SortStableFunc(s.edits, func(a, b edit) int { return a.at - b.at })
	var out bytes.Buffer
	at := 0
	for _, edit := range s.edits {
		if edit.at < at {
			// A part of an expression that was moved as a whole.
			continue
		}
		out.Write(s.content[at:edit.at])
		out.WriteString(edit.text)
		at = edit.end
	}
	out.Write(s.content[at:])
	fmt.Fprintf(&out, "\n\nvar spanscope_places%d = [...]%s.Place{%s}\n",
		s.number, helper, strings.Join(s.places, ", "))
	out.WriteString(strings.Join(s.declared, "\n") + "\n")
	return bytes.ReplaceAll(out.Bytes(), []byte("@signals@"), fmt.Append(nil, handlesSignals))
}
