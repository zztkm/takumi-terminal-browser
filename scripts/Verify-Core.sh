#!/usr/bin/env bash
# Usage: bash scripts/Verify-Core.sh {kani|negative|miri|fuzz}
# Linux/WSL, library only; tool installation is intentionally separate.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."

kani() {
    cargo kani -Z unstable-options --lib --harness-timeout 150s "$@"
}

case ${1:-} in
    kani)
        kani --jobs 3 --output-format terse
        ;;
    negative)
        # Make one defect per isolated snapshot. A build failure or solver
        # timeout is not evidence that a harness detected a defect.
        mkdir -p target
        logs=$(mktemp -d "$PWD/target/proof-negative.XXXXXX")
        scratch=$(mktemp -d)
        trap 'rm -rf -- "$scratch"' EXIT
        expect_counterexample() {
            local harness=$1 assertion=$2 file=$3 before=$4 after=$5
            local isolated="$scratch/$harness" log="$logs/$harness.log"
            mkdir "$isolated"
            cp -R Cargo.toml Cargo.lock src "$isolated/"
            (
                cd -- "$isolated"
                export CARGO_TARGET_DIR="$isolated/target"
                python3 - "$file" "$before" "$after" <<'PY'
from pathlib import Path
from sys import argv
path = Path('src') / argv[1]
before, after = argv[2:]
text = path.read_text()
assert text.count(before) == 1, (path, before)
path.write_text(text.replace(before, after))
PY
                if kani --harness "$harness" > "$log" 2>&1; then
                    printf '%s\n' "Mutant survived: $harness ($log)" >&2
                    exit 1
                fi
                if ! grep -Fq 'VERIFICATION:- FAILED' "$log" ||
                   ! grep -A1 -F -- '- Status: FAILURE' "$log" | grep -E "$assertion" >/dev/null; then
                    printf '%s\n' "Expected assertion was not disproved: $harness ($log)" >&2
                    exit 1
                fi
                printf '%s\n' "Counterexample detected: $harness ($log)"
            )
        }
        expect_counterexample patch_geometry_and_byte_count 'assertion failed: fits' graphics.rs \
            '    y.checked_add(h)?;' '    let _ = y.checked_add(h);'
        expect_counterexample rgb_size_budget 'assertion failed: !valid' sixel.rs \
            'width * height > 8_294_400' 'width * height >= 8_294_400'
        expect_counterexample palette_index_in_bounds 'assertion failed: i < COLORS' sixel.rs \
            '        return 216 +' '        return 217 +'
        ;;
    miri)
        # Preserve Miri's isolation: forward only proptest's test settings.
        export PROPTEST_CASES=${PROPTEST_CASES:-3}
        export PROPTEST_RNG_SEED=${PROPTEST_RNG_SEED:-13846}
        export PROPTEST_DISABLE_FAILURE_PERSISTENCE=1
        export MIRIFLAGS="${MIRIFLAGS:-} -Zmiri-env-forward=PROPTEST_CASES -Zmiri-env-forward=PROPTEST_RNG_SEED -Zmiri-env-forward=PROPTEST_DISABLE_FAILURE_PERSISTENCE"
        cargo +nightly-2026-11-21 miri test --locked --lib "${@:2}"
        ;;
    fuzz)
        corpus=fuzz/corpus/response
        mkdir -p "$corpus"
        printf '\033_Gi=42,p=1,r=1;OK\033\\\033[4;600;800t\033[?1;2c' > "$corpus/replies"
        {
            printf '\033_Gi=42;'
            printf '%1015s' '' | tr ' ' 'x'
        } > "$corpus/truncated-at-limit"
        cargo +nightly-2026-11-21 fetch --locked --manifest-path fuzz/Cargo.toml
        cargo +nightly-2026-11-21 fuzz run response -- -max_total_time="${FUZZ_SECONDS:-45}" -max_len=8192 -seed=13846
        ;;
    *)
        printf '%s\n' 'Usage: bash scripts/Verify-Core.sh {kani|negative|miri|fuzz}' >&2
        exit 2
        ;;
esac
