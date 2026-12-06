import sys
from pathlib import Path

# `python mcp-server` only puts this dir on sys.path; the repo root is needed for `src.*`.
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))


def main() -> None:
    from ats_mcp import server

    server.mcp.run()


if __name__ == "__main__":
    main()
