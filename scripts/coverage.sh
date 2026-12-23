#!/bin/bash

# Run coverage analysis locally with source-based coverage.
# Requires: rustup component add llvm-tools-preview; cargo install cargo-llvm-cov

set -e

mkdir -p target/coverage
cargo llvm-cov --no-report
cargo llvm-cov report --lcov --output-path target/coverage/tests.lcov
cargo llvm-cov report --html --output-dir target/coverage

echo "Coverage report generated in target/coverage/html/index.html"
