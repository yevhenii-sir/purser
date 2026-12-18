"""releases.py orders the GitHub releases, plans the path between two of them and checks downloads."""
import hashlib
import json
import os
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.join(os.path.dirname(__file__), ".."))

import releases  # noqa: E402

TAGS = ["v0.14.0", "v0.15.0", "v0.16.0", "v0.16.1", "v0.17.0", "v0.18.0", "v0.19.0"]


class Order(unittest.TestCase):
    def test_versions_sort_numerically(self):
        self.assertEqual(sorted(["v0.10.0", "v0.9.0", "0.9.1"], key=releases.parse), ["v0.9.0", "0.9.1", "v0.10.0"])

    def test_a_tag_that_is_not_a_version_is_refused(self):
        with self.assertRaises(ValueError):
            releases.parse("dev")

    def test_path_walks_every_release_after_the_current_one(self):
        self.assertEqual(releases.path("v0.15.0", "v0.18.0", TAGS), ["v0.16.0", "v0.16.1", "v0.17.0", "v0.18.0"])

    def test_path_is_empty_at_or_past_the_target(self):
        self.assertEqual(releases.path("v0.18.0", "v0.18.0", TAGS), [])
        self.assertEqual(releases.path("v0.19.0", "v0.18.0", TAGS), [])


class GitHub(unittest.TestCase):
    def test_drafts_and_prereleases_are_ignored(self):
        answer = [
            {"tag_name": "v0.2.0", "draft": True, "prerelease": False},
            {"tag_name": "v0.1.0", "draft": False, "prerelease": False},
            {"tag_name": "v0.3.0-rc1", "draft": False, "prerelease": True},
        ]
        with mock.patch.object(releases, "fetch_page", return_value=(json.dumps(answer).encode(), "")):
            self.assertEqual(releases.published(), ["v0.1.0"])

    def test_a_github_token_goes_to_the_api_only(self):
        sent = []

        class Answer:
            def __enter__(self):
                return self

            def __exit__(self, *a):
                return False

            def read(self):
                return b"[]"

        class Opener:
            def open(self, req, timeout):
                sent.append((req.full_url, req.get_header("Authorization")))
                return Answer()
        with mock.patch.dict(os.environ, {"GH_TOKEN": "gh-secret"}), mock.patch.object(releases, "OPENER", Opener()):
            releases.fetch("https://api.github.com/repos/x/y/releases")
            releases.fetch("https://github.com/x/y/releases/download/v1.0.0/purser.wasm")
            releases.fetch("https://stdb.example.com/v1/database/db/route/healthz")
        self.assertEqual([a for _, a in sent], ["Bearer gh-secret", None, None])

    def test_every_page_of_releases_is_read(self):
        pages = {
            "https://api.github.com/repos/x/y/releases?per_page=100": ([{"tag_name": "v0.2.0", "draft": False, "prerelease": False}],
                                                                       '<https://api.github.com/repositories/1/releases?per_page=100&page=2>; rel="next", <https://api.github.com/repositories/1/releases?per_page=100&page=2>; rel="last"'),
            "https://api.github.com/repositories/1/releases?per_page=100&page=2": ([{"tag_name": "v0.1.0", "draft": False, "prerelease": False}], ""),
        }

        def page(url):
            body, link = pages[url]
            return json.dumps(body).encode(), link
        with mock.patch.object(releases, "fetch_page", page):
            self.assertEqual(releases.published("x/y"), ["v0.1.0", "v0.2.0"])

    def test_the_github_token_is_not_sent_on_to_another_host(self):
        req = releases.urllib.request.Request("https://api.github.com/repos/x/y/releases", headers={"Authorization": "Bearer t"})
        handler = releases.SameHostAuthRedirect()
        same = handler.redirect_request(req, None, 302, "Found", {}, "https://api.github.com/repositories/1/releases")
        other = handler.redirect_request(req, None, 302, "Found", {}, "https://evil.example.com/releases")
        self.assertEqual(same.get_header("Authorization"), "Bearer t")
        self.assertIsNone(other.get_header("Authorization"))

    def test_download_refuses_a_wrong_sha256(self):
        files = {"purser.wasm": b"x", "purser.wasm.sha256": ("0" * 64 + "  purser.wasm\n").encode()}
        with tempfile.TemporaryDirectory() as d, \
                mock.patch.object(releases, "fetch", side_effect=lambda url, **_: files[url.rsplit("/", 1)[1]]):
            with self.assertRaises(ValueError) as e:
                releases.download("v0.16.0", d)
            self.assertIn("sha256", str(e.exception))
            self.assertFalse(os.path.exists(os.path.join(d, "purser.wasm")), "a bad file is not left behind")

    def test_download_keeps_a_matching_file(self):
        digest = hashlib.sha256(b"wasm").hexdigest()
        files = {"purser.wasm": b"wasm", "purser.wasm.sha256": f"{digest}  purser.wasm\n".encode()}
        with tempfile.TemporaryDirectory() as d, \
                mock.patch.object(releases, "fetch", side_effect=lambda url, **_: files[url.rsplit("/", 1)[1]]):
            path = releases.download("v0.16.0", d)
            with open(path, "rb") as f:
                self.assertEqual(f.read(), b"wasm")

    def test_a_release_before_build_existed_is_named_by_its_version(self):
        with mock.patch.object(releases, "fetch", return_value=b'{"status":"healthy","version":"0.15.0"}'):
            self.assertEqual(releases.database_build("https://stdb.example.com", "db"), {"version": "0.15.0", "build": "v0.15.0"})

    def test_a_missing_database_says_so(self):
        import io
        import urllib.error
        err = urllib.error.HTTPError("https://stdb.example.com/x", 404, "Not Found", {}, io.BytesIO(b"no such database"))
        with mock.patch.object(releases, "fetch", side_effect=err):
            with self.assertRaises(LookupError) as e:
                releases.database_build("https://stdb.example.com", "db")
            self.assertIn("db", str(e.exception))

    def test_a_dev_build_says_so(self):
        with mock.patch.object(releases, "fetch", return_value=b'{"version":"0.16.0","build":"dev"}'):
            self.assertEqual(releases.database_build("https://stdb.example.com", "db")["build"], "dev")


if __name__ == "__main__":
    unittest.main()
