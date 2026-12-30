M=/tmp/claude-0/s/932464708704/scratchpad/macyapi
export PATH=$M/bin:$PATH CC_aarch64_apple_darwin=zcc AR_aarch64_apple_darwin=zar SDKROOT=$M/sdk MACOSX_DEPLOYMENT_TARGET=12.0 CARGO_TARGET_DIR=$M/target
export CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER=ld64.lld
export CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS="-C linker-flavor=ld64.lld"
