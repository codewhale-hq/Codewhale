import io
import json
from pathlib import Path
import sys
import tarfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import dsh_client_seats as seats


class ClientSeats(unittest.TestCase):
    def test_one_vote_per_bundle_and_matching_contracts(self):
        report = json.loads(seats.REPORT.read_text())
        table = json.loads(seats.CATALOG.read_text())
        self.assertEqual(seats.summary(report["clients"] * 2, table), report["usage"])
        self.assertTrue(all(row["surfaces"] == ["desktop", "web"] for row in table["renderers"].values()))
        self.assertEqual(len([key for key in table["slots"].values() if "upstreamEntries" in key]), table["upstream"]["slots"])
        with self.assertRaisesRegex(ValueError, "has no decision"):
            seats.summary([{"bundle": "new", "registered": ["new.slot"]}], table)

    def test_client_reader_only_accepts_small_regular_members(self):
        data = io.BytesIO()
        with tarfile.open(fileobj=data, mode="w") as archive:
            info = tarfile.TarInfo("package/client.js")
            info.size = 3
            archive.addfile(info, io.BytesIO(b"abc"))
            link = tarfile.TarInfo("package/alias.js")
            link.type = tarfile.SYMTYPE
            link.linkname = "client.js"
            archive.addfile(link)
        data.seek(0)
        with tarfile.open(fileobj=data) as archive:
            self.assertEqual(seats.member(archive, "./client.js", 3), "abc")
            for path in ("../file", "alias.js", "client.js"):
                with self.assertRaises(ValueError):
                    seats.member(archive, path, 2)


if __name__ == "__main__":
    unittest.main()
