#!/bin/sh
# The destruction gate (docs/destruction.md): a game that does not enable the `engine`
# crate's `destruction` feature must not link engine_destruction, natively or on the web.
# Fails if the default engine dependency graph contains it, or if enabling the feature does
# not (so the check cannot pass vacuously).
set -eu
cd "$(dirname "$0")/.."
for target in "" "--target wasm32-unknown-unknown"; do
    # shellcheck disable=SC2086
    if cargo tree --locked -p engine -e normal --prefix none $target | grep -q '^engine_destruction '; then
        echo "engine_destruction is linked into the default engine build ${target:-(native)}" >&2
        exit 1
    fi
    # shellcheck disable=SC2086
    if ! cargo tree --locked -p engine -e normal --prefix none --features destruction $target | grep -q '^engine_destruction '; then
        echo "the destruction feature no longer links engine_destruction ${target:-(native)}; fix this check" >&2
        exit 1
    fi
    # The side-view game runtime is its own feature on top.
    # shellcheck disable=SC2086
    if cargo tree --locked -p engine -e normal --prefix none --features destruction $target | grep -q '^engine_destruction_2d '; then
        echo "engine_destruction_2d is linked without the destruction-2d feature ${target:-(native)}" >&2
        exit 1
    fi
    # shellcheck disable=SC2086
    if ! cargo tree --locked -p engine -e normal --prefix none --features destruction-2d $target | grep -q '^engine_destruction_2d '; then
        echo "the destruction-2d feature no longer links engine_destruction_2d ${target:-(native)}; fix this check" >&2
        exit 1
    fi
    # 3D loose-piece physics and the 3D view are optional too: nothing in the default graph
    # may pull in rapier3d or engine_destruction_3d.
    # shellcheck disable=SC2086
    if cargo tree --locked -p engine -e normal --prefix none $target | grep -qE '^(rapier3d|engine_destruction_3d) '; then
        echo "rapier3d or engine_destruction_3d is linked into the default engine build ${target:-(native)}" >&2
        exit 1
    fi
done
echo "destruction gate: off by default, linked only with the feature (native and wasm32)"
