#!/bin/sh
cargo=$1
min_rust=$2
ok=1

missing() {
	echo "missing: $1" >&2
	ok=0
}

[ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ] || missing "an Apple Silicon Mac"
xcode-select -p >/dev/null 2>&1 || missing "Apple command line tools. Run: xcode-select --install"
command -v ffmpeg >/dev/null || missing "ffmpeg. Run: brew install ffmpeg"

if command -v "$cargo" >/dev/null; then
	have=$(rustc --version | awk '{print $2}')
	oldest=$(printf '%s\n%s\n' "$min_rust" "$have" | sort -V | head -n 1)
	[ "$oldest" = "$min_rust" ] || missing "Rust $min_rust or newer (found $have). Run: rustup update stable"
else
	missing "Rust. Install it from https://rustup.rs"
fi

[ "$ok" = 1 ] || exit 1
echo "All tools are installed"
