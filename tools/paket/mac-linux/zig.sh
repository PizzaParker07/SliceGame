#!/bin/sh
# C derleyicisi ve arşivleyici olarak Zig. `yap.sh` bunu `cc` ve `ar` adıyla çağırır.
# Rust'ın verdiği Apple hedefi ve SDK seçenekleri atılır, yerine Zig'in kendi hedefi konur.
if [ "$(basename "$0")" = ar ]; then
    exec "$SLICE_ZIG" ar "$@"
fi
skip=
for arg in "$@"; do
    shift
    if [ -n "$skip" ]; then skip=; continue; fi
    case "$arg" in
    -arch | -isysroot | -target) skip=1 ;;
    --target=* | -mmacosx-version-min=*) ;;
    *) set -- "$@" "$arg" ;;
    esac
done
# Zig, denetimsiz derlemede bile tanımsız davranış tuzakları koyabilir; clang'in olağan hâli istenir.
exec "$SLICE_ZIG" cc -target "$SLICE_ZIG_TARGET" -fno-sanitize=undefined "$@"
