#!/usr/bin/env python3
"""Package an existing Chat Analyzer JSON v1 file as a standalone SQLite exchange."""
import argparse
import json
import os
from pathlib import Path
import sqlite3
import tempfile

IMPORT_LIMIT = 48 * 1024 * 1024


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()

    with args.source.open("rb") as source:
        payload = source.read(IMPORT_LIMIT + 1)
    if len(payload) > IMPORT_LIMIT:
        parser.error("The source exceeds the 48 MiB import limit.")
    value = json.loads(payload.decode("utf-8"))
    if not isinstance(value, dict) or value.get("format_version") != 1:
        parser.error("Expected a Chat Analyzer JSON v1 document.")
    if args.destination.exists():
        parser.error("The destination already exists.")
    with tempfile.TemporaryDirectory(dir=args.destination.parent) as staging:
        path = Path(staging) / "exchange.db"
        connection = sqlite3.connect(path)
        try:
            connection.execute("PRAGMA application_id = 1128808782")
            connection.execute("CREATE TABLE chat_analyzer_exchange(id INTEGER PRIMARY KEY, payload BLOB NOT NULL)")
            connection.execute("INSERT INTO chat_analyzer_exchange VALUES (1, ?)", (payload,))
            connection.commit()
        finally:
            connection.close()
        if path.stat().st_size > IMPORT_LIMIT:
            parser.error("The SQLite exchange exceeds the 48 MiB import limit. Use the original JSON.")
        os.link(path, args.destination)


if __name__ == "__main__":
    main()
