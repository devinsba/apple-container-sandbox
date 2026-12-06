#!/bin/sh
# Builds libsandbox, compiles tests/c/smoke.c against it and runs it (starts a real micro-VM).
set -e
cd "$(dirname "$0")/.."
export PATH="$PATH:/usr/local/bin"
cargo build -q -p libsandbox
cc -o target/debug/c-smoke tests/c/smoke.c -Icrates/libsandbox/include -Ltarget/debug -lsandbox -lpthread
DYLD_LIBRARY_PATH=target/debug target/debug/c-smoke
