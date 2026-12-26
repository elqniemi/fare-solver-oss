"""Emit scheduled boarding rows or a hypothetical FareEvent array on stdout."""

import argparse
import json
import sys
from pathlib import Path

from . import boardings, quote_events


def main() -> None:
    parser = argparse.ArgumentParser(prog="python -m tools.transit", description=__doc__)
    parser.add_argument("provider", choices=("netweevil", "digitransit"))
    parser.add_argument("--itinerary", default=0, type=int, help="zero-based itinerary index")
    output = parser.add_mutually_exclusive_group(required=True)
    output.add_argument("--boardings", action="store_true", help="list rows for zone lookup")
    output.add_argument("--coverage", type=Path, help="quote and complete zone coverage JSON")
    args = parser.parse_args()
    try:
        response = json.load(sys.stdin.buffer)
        if args.boardings:
            rows = boardings(args.provider, response, itinerary=args.itinerary)
        else:
            coverage = json.loads(args.coverage.read_text(encoding="utf-8"))
            rows = quote_events(args.provider, response, coverage, itinerary=args.itinerary)
    except (ValueError, OSError) as error:
        parser.error(str(error))
    print(json.dumps(rows, separators=(",", ":"), sort_keys=True))


if __name__ == "__main__":
    main()
