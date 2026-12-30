#!/bin/bash
M=/tmp/claude-0/s/932464708704/scratchpad/macyapi; cd $M/src; . ../env.sh
P="patch.crates-io.gpui_platform_apple.path='$M/apple'"
case $1 in
 app) cargo rustc --release --target aarch64-apple-darwin -p slice-app --bin slicegame --features gpui_platform/runtime_shaders --config "$P" -- -C link-arg=-undefined -C link-arg=dynamic_lookup -C link-arg=-framework -C link-arg=ColorSync -C link-arg=-framework -C link-arg=CoreServices -C link-arg=-platform_version -C link-arg=macos -C link-arg=12.0 -C link-arg=15.5 > $M/app.log 2>&1;;
 svc) cargo rustc --release --target aarch64-apple-darwin -p slice-service --bin slice-service --config "$P" -- -C link-arg=-undefined -C link-arg=dynamic_lookup -C link-arg=-platform_version -C link-arg=macos -C link-arg=12.0 -C link-arg=15.5 > $M/svc.log 2>&1;;
esac
echo "$1 $?"
