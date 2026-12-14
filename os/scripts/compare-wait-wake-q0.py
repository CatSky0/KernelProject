#!/usr/bin/env python3
"""Compare Q0 wait-to-Q1 priority while keeping the previous experiment off."""
from benchmark_common import load_neighbor

if __name__ == "__main__":
    raise SystemExit(load_neighbor("compare-wait-wake").main(q0_demotion=True))
