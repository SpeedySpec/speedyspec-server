#!/usr/bin/env bash
# Collects one bench's Criterion results, both sides, into the JSON the guide keeps beside each benchmark graph
# (speedyspec-guide's content/benchmarks/<seam>/<bench>.json).
#
#   scripts/bench-export.sh <bench> <out.json> [<criterion-dir>] [<wordpress-commit>]
#
# <bench> is the first part of each Criterion group (`<bench>/<symbol id>`, as benches/seam_symbols.rs names them).
# <criterion-dir> defaults to $CARGO_TARGET_DIR/criterion (or target/criterion). The sides are `native` and
# `wordpress`; a symbol missing either side is an error, so a half-run bench is never exported. Times are Criterion's
# per-iteration median and its 95% confidence interval, in nanoseconds.
set -euo pipefail

if [ "$#" -lt 2 ] || [ "$#" -gt 4 ]; then
    echo "usage: scripts/bench-export.sh <bench> <out.json> [<criterion-dir>] [<wordpress-commit>]" >&2
    exit 2
fi
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
bench="$1"
out="$2"
dir="${3:-${CARGO_TARGET_DIR:-$repo/target}/criterion}"
wordpress="${4:-1ccce2133e92fad7cea0837fb5da432ea6ba980f}"
server="$(git -C "$repo" rev-parse HEAD)"
if [ "$(uname -s)" = "Darwin" ]; then
    cpu="$(sysctl -n machdep.cpu.brand_string)"
else
    cpu="$(awk -F': ' '/model name/ { print $2; exit }' /proc/cpuinfo)"
fi
machine="$(uname -sm), $cpu"

python3 -I - "$bench" "$out" "$dir" "$server" "$wordpress" "$machine" <<'EOF'
import json, os, sys

bench, out, root, server, wordpress, machine = sys.argv[1:]
symbols = {}
for base, _dirs, files in os.walk(root):
    if 'benchmark.json' not in files or os.path.basename(base) != 'new':
        continue
    with open(os.path.join(base, 'benchmark.json')) as f:
        meta = json.load(f)
    group, side = meta['group_id'], meta['function_id']
    prefix = bench + '/'
    if not group.startswith(prefix) or side not in ('native', 'wordpress'):
        continue
    with open(os.path.join(base, 'estimates.json')) as f:
        median = json.load(f)['median']
    symbols.setdefault(group[len(prefix):], {})[side] = {
        'median': round(median['point_estimate'], 3),
        'low': round(median['confidence_interval']['lower_bound'], 3),
        'high': round(median['confidence_interval']['upper_bound'], 3),
    }
if not symbols:
    sys.exit(f'no results for bench {bench} under {root}')
half = sorted(s for s, sides in symbols.items() if len(sides) != 2)
if half:
    sys.exit('missing a side: ' + ', '.join(half))
doc = {
    'bench': bench,
    'server': server,
    'wordpress': wordpress,
    'machine': machine,
    'unit': 'ns',
    'symbols': [dict(id=s, **symbols[s]) for s in sorted(symbols)],
}
with open(out, 'w') as f:
    json.dump(doc, f, indent=2)
    f.write('\n')
print(f'{out}: {len(symbols)} symbols')
EOF
