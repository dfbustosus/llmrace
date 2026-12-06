"""Console entry point: exec the bundled llmrace binary."""

import os
import sys

from ._bin import find_binary


def main() -> None:
    try:
        binary = find_binary(allow_path_fallback=False)
    except FileNotFoundError as exc:
        sys.stderr.write(f"{exc}\n")
        raise SystemExit(1) from None
    os.execv(binary, [binary, *sys.argv[1:]])


if __name__ == "__main__":
    main()
