# frozen_string_literal: true

require_relative "lib/spanscope/version"

Gem::Specification.new do |spec|
  spec.name = "spanscope-ruby"
  spec.version = Spanscope::VERSION
  spec.summary = "Find out which methods make a Ruby program slow, and why."
  spec.authors = ["spanscope contributors"]
  spec.licenses = ["MIT", "Apache-2.0"]
  spec.homepage = "https://github.com/GNP50/spanscope"
  spec.metadata = { "source_code_uri" => spec.homepage, "rubygems_mfa_required" => "true" }
  spec.required_ruby_version = ">= 3.3"
  # The gem holds a compiled library, so there is one for each platform.
  spec.platform = ENV.fetch("SPANSCOPE_GEM_PLATFORM") { Gem::Platform.local.to_s }
  spec.files = Dir["lib/**/*.rb", "lib/spanscope/*.{so,dylib,dll}", "exe/*", "README.md", "LICENSE-*",
                   "THIRD-PARTY-NOTICES.md"]
  spec.bindir = "exe"
  spec.executables = ["spanscope"]
  spec.add_dependency "ffi", "~> 1.15"
end
