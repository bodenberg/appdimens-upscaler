#!/bin/sh
# Builds the C test against the shared and the static library, as C and as C++, and runs it.
set -eu
cd "$(dirname "$0")/../../.."
cargo build --release -p appdimens-upscaler-ffi
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
flags="-Wall -Wextra -Werror -pedantic -Icrates/ffi/include -DEXPECTED_VERSION=\"$version\""
lib=target/release
test=crates/ffi/tests/test.c
system="-lpthread -lm"
[ "$(uname)" = Linux ] && system="$system -ldl"
# shellcheck disable=SC2086
{
    cc -std=c99 $flags $test -L$lib -lappdimens_upscaler_c -Wl,-rpath,"$PWD/$lib" -o "$out/shared"
    cc -std=c99 $flags $test $lib/libappdimens_upscaler_c.a $system -o "$out/static"
    c++ -x c++ -std=c++11 $flags $test -x none $lib/libappdimens_upscaler_c.a $system -o "$out/cpp"
}
"$out/shared"
"$out/static"
"$out/cpp"
