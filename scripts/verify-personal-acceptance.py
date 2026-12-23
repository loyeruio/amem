"""Compatibility entry point. Use one scoring implementation for both commands."""
import subprocess
import sys
from pathlib import Path


def main() -> int:
    runner = Path(__file__).with_suffix(".mjs")
    return subprocess.call(["node", str(runner), *sys.argv[1:]])


if __name__ == "__main__":
    raise SystemExit(main())
