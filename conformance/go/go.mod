// The path lies below that of the package, which allows the import of its fake clock.
module github.com/GNP50/spanscope/languages/go/conformance

go 1.26

require github.com/GNP50/spanscope/languages/go v0.1.0

replace github.com/GNP50/spanscope/languages/go => ../../languages/go
