import runpy
import unittest
from pathlib import Path


sync = runpy.run_path(str(Path(__file__).with_name("sync-connector-catalog.py")))
COMMIT = "a" * 40
URL = "https://mcp.tracker.example/mcp"


def entry(**change):
    return {"id": "tracker", "name": "Tracker", "url": URL, "auth": "oauth", "status": "needs-sign-in",
            "category": "dev", "summary": "Issues.", "docs": "https://docs.tracker.example/mcp", **change}


def receipt(**change):
    return {"tracker": {"id": "tracker", "kind": "live", "url": URL, "ran_at": "2026-12-27T17:00:00.5Z", **change}}


def written(connections, receipts=None):
    return sync["document"]({"connections": connections}, receipts or {}, COMMIT, "2026-12-27T09:00:00-08:00")


class ConnectorCatalog(unittest.TestCase):
    def test_a_failed_server_is_withheld_and_a_checked_one_keeps_its_date(self):
        document = written([entry(status="qualified", qualify={"read": {}}), entry(id="broken", status="failed")], receipt())
        self.assertEqual(document["withheld"], ["broken"])
        [listed] = document["connections"]
        self.assertEqual((listed["status"], listed["checkedAt"]), ("qualified", "2026-12-27T17:00:00.500Z"))
        self.assertNotIn("qualify", listed)
        self.assertEqual(document["source"]["committedAt"], "2026-12-27T17:00:00.000Z")
        self.assertEqual(document["revision"], sync["digest"](document["connections"]))

    def test_qualified_needs_a_live_check_of_the_same_address(self):
        for receipts in ({}, receipt(kind="fixture"), receipt(url="https://old.tracker.example/mcp")):
            with self.subTest(receipts=receipts), self.assertRaisesRegex(SystemExit, "without a live check"):
                written([entry(status="qualified")], receipts)

    def test_a_shared_client_record_is_for_a_listed_address_and_leaves_the_digest_alone(self):
        def with_record(connections, **change):
            record = {"url": URL, "issuer": "https://auth.tracker.example", "reason": "Its guide gives this address.", **change}
            return sync["document"]({"connections": connections}, {}, COMMIT, "2026-12-27T09:00:00-08:00", {"list": {"tracker": record}, "skip": {}})
        document = with_record([entry()])
        self.assertEqual(document["sharedClient"], [{"id": "tracker", "url": URL, "issuer": "https://auth.tracker.example"}])
        self.assertEqual(document["revision"], written([entry()])["revision"])
        self.assertEqual(with_record([entry(status="failed"), entry(id="other")])["sharedClient"], [])
        for connections, change in (([entry(id="other")], {}), ([entry()], {"url": "https://mcp.tracker.example/v2"}),
                                    ([entry()], {"reason": " "}), ([entry()], {"issuer": "http://auth.tracker.example"}),
                                    ([entry(auth="bearer")], {}), ([entry()], {"issuer": "https://auth.tracker.example?wrong"})):
            with self.subTest(change=change), self.assertRaises(SystemExit):
                with_record(connections, **change)

    def test_an_entry_a_client_would_refuse_stops_the_copy(self):
        for change in ({"status": "great"}, {"auth": "magic"}, {"category": "two\nlines"}, {"id": "Tracker"},
                       {"url": "http://mcp.tracker.example"}, {"url": "https://u:p@mcp.tracker.example"}, {"url": "https://192.168.1.1/mcp"},
                       {"url": "https://localhost/mcp"}, {"url": "https://mcp.lin\u0435ar.app/mcp"},
                       {"docs": None}, {"summary": "two\nlines"}, {"summary": "Issues.\u200b"}, {"name": "safe \u202etxet"}, {"enabledTools": ["a b"]},
                       {"token": {"url": "https://tracker.example/keys"}},
                       {"auth": "bearer", "token": {"url": "http://tracker.example/keys"}},
                       {"auth": "bearer", "token": {"url": "https://tracker.example/keys", "headers": [{"name": "Cookie"}]}},
                       {"auth": "bearer", "token": {"url": "https://tracker.example/keys", "headers": [{"name": "X-A"}, {"name": "X-B"}]}}):
            with self.subTest(change=change), self.assertRaises(SystemExit):
                written([entry(**change)])
        with self.assertRaisesRegex(SystemExit, "listed twice"):
            written([entry(), entry()])

    def test_a_bearer_service_keeps_its_token_page_and_custom_headers(self):
        single = entry(id="single", auth="bearer", token={"url": "https://single.example/keys", "headers": [{"name": "Authorization", "scheme": "Bearer"}]})
        multi = entry(id="multi", auth="bearer", token={"url": "https://multi.example/keys", "headers": [{"name": "X-Api-Key", "label": "API key"}, {"name": "X-App-Key", "label": "App key"}]})
        connections = {item["id"]: item for item in written([single, multi])["connections"]}
        self.assertEqual(connections["single"]["token"], {"url": "https://single.example/keys"})
        self.assertEqual(connections["multi"]["token"], multi["token"])


if __name__ == "__main__":
    unittest.main()
