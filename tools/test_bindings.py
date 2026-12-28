"""Offline regression tests for the Studio Full API extractor and its TLS policy."""
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import ssl
import tempfile
import unittest
from unittest.mock import Mock, patch

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location(
    "roblox_extract", ROOT / "crates/pristine/bindings/extract.py")
extract = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(extract)


def dump():
    string = {"Category": "Primitive", "Name": "string"}
    prop = {"Name": "Name", "MemberType": "Property", "ValueType": string,
            "Security": {"Read": "None", "Write": "None"}, "Default": "A"}
    return {
        "Version": 1,
        "Classes": [
            {"Name": "NewClass", "Superclass": "Object", "Members": [
                {**prop, "Security": {"Read": "RobloxSecurity", "Write": "RobloxSecurity"}},
                {**prop, "Name": "NewKey", "ValueType": {"Category": "Enum", "Name": "NewEnum"},
                 "Capabilities": {"Write": ["PluginOrOpenCloud"]}},
                {"Name": "Get Pair", "MemberType": "Function", "Security": "None",
                 "Parameters": [{"Name": "tag", "Type": string, "Default": "hello"}],
                 "ReturnType": [string, {"Category": "Group", "Name": "Variant"}],
                 "Tags": ["Yields", {"PreferredDescriptorName": "GetPair", "ThreadSafety": "Safe"}]},
                {"Name": "Fired", "MemberType": "Event", "Security": "None", "Parameters": []},
                {"Name": "OnRequest", "MemberType": "Callback", "Security": "None",
                 "Parameters": [], "ReturnType": string},
            ]},
            {"Name": "Object", "Superclass": "<<<ROOT>>>", "Members": [prop]},
        ],
        "Enums": [
            {"Name": "NewEnum", "Items": [{"Name": "NewItem", "Value": -2,
                                          "LegacyNames": ["Old", "Old Name"]}]},
            {"Name": "Empty", "Items": []},
        ],
    }


class CatalogTests(unittest.TestCase):
    def test_complete_deterministic_snapshot_and_independent_handle_policy(self):
        data = dump()
        raw = json.dumps(data).encode()
        files = extract.catalogs(raw, "local")
        self.assertEqual(files, extract.catalogs(raw, "local"))
        catalog = json.loads(files["catalog.json"])
        self.assertEqual(catalog["api_sha256"], hashlib.sha256(raw).hexdigest())
        self.assertNotIn("reviewed_api_sha256", catalog)
        cls = catalog["classes"][0]
        self.assertEqual(cls["superclass"], "Object")
        members = {m["name"]: m for m in cls["members"]}
        self.assertEqual({m["kind"] for m in cls["members"]},
                         {"Callback", "Event", "Function", "Property"})
        method = members["Get Pair"]
        self.assertEqual(method["parameters"][0]["default"], "hello")
        self.assertEqual([t["name"] for t in method["returns"]], ["string", "Variant"])
        self.assertEqual(method["tags"], ["Yields"])
        self.assertEqual(method["tag_metadata"][0]["PreferredDescriptorName"], "GetPair")
        self.assertEqual(members["Name"]["security"]["Read"], "RobloxSecurity")
        self.assertEqual(members["NewKey"]["default"], "A")
        self.assertIn("hide NewClass Name\n", files["properties.txt"])
        self.assertIn("prop NewClass NewKey Enum.NewEnum ro\n", files["properties.txt"])
        self.assertEqual(files["enum_items.txt"], "enum Empty\nenum NewEnum\n-2 NewItem Old\n")
        self.assertEqual(catalog["enums"][1]["items"][0]["legacy_names"], ["Old", "Old Name"])
        with self.assertRaisesRegex(ValueError, "pinned"):
            extract.extract(raw)
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            extract.catalogs(raw, extract.BUILD)

    def test_malformed_data_never_produces_a_partial_catalog(self):
        for name, change in {
            "cycle": lambda d: d["Classes"][1].update(Superclass="NewClass"),
            "unknown parent": lambda d: d["Classes"][1].update(Superclass="Missing"),
            "unknown enum reference": lambda d: d["Classes"][0]["Members"][1]["ValueType"].update(
                Name="Missing"),
            "duplicate class": lambda d: d["Classes"].append(d["Classes"][0]),
            "duplicate item": lambda d: d["Enums"][0]["Items"].extend(d["Enums"][0]["Items"]),
            "version": lambda d: d.update(Version=2),
            "enum code": lambda d: d["Enums"][0]["Items"][0].update(Value=True),
            "security": lambda d: d["Classes"][0]["Members"][0].update(Security={"Read": "None"}),
            "capabilities": lambda d: d["Classes"][0]["Members"][1].update(Capabilities={"Write": "Basic"}),
            "kind": lambda d: d["Classes"][0]["Members"][1].update(MemberType="Unknown"),
            "bad name": lambda d: d["Classes"][0].update(Name="Bad\nName"),
        }.items():
            with self.subTest(name=name):
                data = dump()
                change(data)
                with self.assertRaises(ValueError):
                    extract.catalogs(json.dumps(data).encode(), "local")

    def test_only_local_standard_dumps_can_reference_an_omitted_class(self):
        data = dump()
        data["Classes"][0]["Members"][2]["ReturnType"][0].update(
            Category="Class", Name="AuroraScript")
        raw = json.dumps(data).encode()
        with self.assertRaisesRegex(ValueError, "unknown Roblox Class reference"):
            extract.catalogs(raw, "version-abc")
        files = extract.catalogs(raw, "local")
        catalog = json.loads(files["catalog.json"])
        method = next(m for m in catalog["classes"][0]["members"] if m["name"] == "Get Pair")
        self.assertEqual(method["returns"][0], {"category": "Class", "name": "AuroraScript"})
        self.assertNotIn("AuroraScript", {c["name"] for c in catalog["classes"]})

    def test_version_cache_recovers_from_corruption_and_revalidates_current_channel(self):
        meta = b'{"clientVersionUpload":"version-1ab"}'
        raw = json.dumps(dump()).encode()
        with tempfile.TemporaryDirectory() as root:
            directory = Path(root)
            path = directory / "version-1ab-Full-API-Dump.json"
            path.write_bytes(b'{"partial":')
            with patch.object(extract, "download", side_effect=[meta, raw, meta]) as fetch:
                first = extract.fetch_latest(directory)
                self.assertEqual(first, extract.fetch_latest(directory))
                urls = [call.args[0] for call in fetch.call_args_list]
                self.assertEqual(urls, [extract.LIVE_VERSION_URL,
                    "https://setup.rbxcdn.com/version-1ab-Full-API-Dump.json", extract.LIVE_VERSION_URL])
                self.assertEqual(path.read_bytes(), raw)
                self.assertEqual(list(directory.iterdir()), [path])
            with patch.object(extract, "download", side_effect=[
                    b'{"clientVersionUpload":"version-1ac"}', b'{}']):
                with self.assertRaises(ValueError):
                    extract.fetch_latest(directory)
                self.assertEqual(list(directory.iterdir()), [path])
                self.assertEqual(path.read_bytes(), raw)

    def test_untrusted_deployment_id_is_rejected_before_fetching_a_file(self):
        with patch.object(extract, "download", return_value=b'{"clientVersionUpload":"../evil"}') as fetch:
            with self.assertRaisesRegex(ValueError, "version string"):
                extract.fetch_latest()
        self.assertEqual(fetch.call_count, 1)


class TransportTests(unittest.TestCase):
    def test_empty_openssl_store_uses_a_system_bundle_with_verification(self):
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        self.assertEqual(ctx.cert_store_stats()["x509_ca"], 0)
        with patch.dict(os.environ, {"SSL_CERT_FILE": "", "SSL_CERT_DIR": ""}), \
                patch.object(ssl, "create_default_context", return_value=ctx), \
                patch.object(Path, "is_file", return_value=True), \
                patch.object(ctx, "load_verify_locations") as load:
            self.assertIs(extract.tls_context(), ctx)
            load.assert_called_once_with(cafile="/etc/ssl/cert.pem")
            self.assertTrue(ctx.check_hostname)
            self.assertEqual(ctx.verify_mode, ssl.CERT_REQUIRED)

    def test_explicit_roots_are_respected_even_if_the_path_is_invalid(self):
        with patch.dict(os.environ, {"SSL_CERT_FILE": "company.pem", "SSL_CERT_DIR": "roots"}), \
                patch.object(ssl, "create_default_context") as default:
            extract.tls_context()
            default.assert_called_once_with(cafile="company.pem", capath="roots")
        with tempfile.TemporaryDirectory() as directory:
            with patch.dict(os.environ, {"SSL_CERT_FILE": str(Path(directory) / "missing.pem"),
                                         "SSL_CERT_DIR": ""}):
                with self.assertRaises(OSError):
                    extract.tls_context()

    def test_cert_failure_never_retries_with_weaker_verification(self):
        with patch.object(extract.urllib.request, "urlopen",
                          side_effect=ssl.SSLCertVerificationError("untrusted CA")) as request:
            with self.assertRaises(ssl.SSLCertVerificationError):
                extract.fetch_latest()
        self.assertEqual(request.call_count, 1)
        ctx = request.call_args.kwargs["context"]
        self.assertTrue(ctx.check_hostname)
        self.assertEqual(ctx.verify_mode, ssl.CERT_REQUIRED)

    def test_rejects_plaintext_redirects_and_oversize_responses(self):
        ctx = extract.tls_context()
        with self.assertRaisesRegex(ValueError, "HTTPS"):
            extract.download("http://example.org", ctx, 1, 1)
        for final, error in [("http://example.org", "HTTPS"), (extract.URL, "too large")]:
            with self.subTest(final=final):
                response = io.BytesIO(b"123")
                response.geturl = Mock(return_value=final)
                with patch.object(extract.urllib.request, "urlopen", return_value=response):
                    with self.assertRaisesRegex(ValueError, error):
                        extract.download(extract.URL, ctx, 1, 2)


if __name__ == "__main__":
    unittest.main()
