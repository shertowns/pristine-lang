"""Generate Pristine's Roblox catalogs from a Studio API dump, offline or from LIVE."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import ssl
import sys
import tempfile
import urllib.request

BUILD = "version-f5b76192db064e09"
URL = f"https://setup.rbxcdn.com/{BUILD}-Full-API-Dump.json"
LIVE_VERSION_URL = "https://clientsettingscdn.roblox.com/v2/client-version/WindowsStudio64/channel/LIVE"
FULL_DIGEST = "5f6076a8db5f6bf5c4469fef1ed9a03c2d4ee05d82dcaddd092b28630672b0de"
# The audited Engine excerpt was originally pinned to the standard dump.
REVIEW_DIGEST = "a54aff836124321fd6d4d5d8083a2113848e66b15c678eca0b0aa7a0a8b121b3"
PINS = (FULL_DIGEST, REVIEW_DIGEST)
HERE = Path(__file__).resolve().parent
MAX_DUMP_BYTES = 64 * 1024 * 1024

# The existing Engine handles permit a narrower set of operations than the
# explicit native API. These restrictions never filter the full catalog.
ALLOWED_PROPERTY_CAPS = {
    "Basic", "UI", "Audio", "LegacySound", "AvatarAppearance", "AvatarBehavior",
    "Physics", "Animation", "Input", "Environment", "CSG",
}
SUPPORTED_DATATYPES = {"Color3", "Vector2", "Vector3", "CFrame", "UDim", "UDim2", "Font"}


def identifier(name):
    return isinstance(name, str) and name.isascii() and name.isidentifier()


def unique(rows, label, *, allow_spaces=False):
    if not isinstance(rows, list):
        raise ValueError(f"expected a list of {label}")
    seen = set()
    for row in rows:
        name = row["Name"]
        if not (isinstance(name, str) and name and (allow_spaces or identifier(name))):
            raise ValueError(f"invalid {label} name: {name!r}")
        if name in seen:
            raise ValueError(f"duplicate {label}: {name!r}")
        seen.add(name)
    return seen


def type_ref(value, declarations):
    name, category = value["Name"], value["Category"]
    if not isinstance(name, str) or not identifier(name.removesuffix("?")) or category not in (
        "Class", "Primitive", "Enum", "Group", "DataType"
    ):
        raise ValueError(f"invalid Roblox type: {value!r}")
    if category in declarations and name.removesuffix("?") not in declarations[category]:
        raise ValueError(f"unknown Roblox {category} reference: {name!r}")
    return {"category": category, "name": name}


def tags(record):
    values = record.get("Tags", [])
    if not isinstance(values, list) or not all(isinstance(t, (str, dict)) for t in values):
        raise ValueError(f"invalid tags for {record['Name']}")
    return [t for t in values if isinstance(t, str)]


def add_tags(row, record):
    flags = tags(record)
    if flags:
        row["tags"] = flags
    # Full API tags also carry metadata such as PreferredDescriptorName.
    metadata = [t for t in record.get("Tags", []) if isinstance(t, dict)]
    if metadata:
        row["tag_metadata"] = metadata


def member_record(member, declarations):
    kind = member["MemberType"]
    row = {"name": member["Name"], "kind": kind, "security": member["Security"],
           "thread_safety": member.get("ThreadSafety", "Unknown")}
    if not isinstance(row["thread_safety"], str):
        raise ValueError(f"invalid ThreadSafety for {row['name']}")
    add_tags(row, member)
    for field, key in [("Capabilities", "capabilities"), ("Category", "category"),
                       ("Serialization", "serialization"), ("SimulationAccess", "simulation_access"),
                       ("ReleaseState", "release_state"), ("Default", "default")]:
        if field in member:
            row[key] = member[field]
    security = row["security"]
    if "Capabilities" in member:
        caps = member["Capabilities"]
        if kind == "Property":
            if not isinstance(caps, dict) or set(caps) - {"Read", "Write"}:
                raise ValueError(f"invalid property capabilities for {row['name']}")
            groups = caps.values()
        else:
            groups = [caps]
        if not all(isinstance(group, list) and all(identifier(c) for c in group)
                   for group in groups):
            raise ValueError(f"invalid capabilities for {row['name']}")
    if kind == "Property":
        if not isinstance(security, dict) or not all(isinstance(security.get(k), str) for k in ("Read", "Write")):
            raise ValueError(f"invalid property security for {row['name']}")
        row["value_type"] = type_ref(member["ValueType"], declarations)
    elif kind in ("Event", "Callback", "Function"):
        if not isinstance(security, str):
            raise ValueError(f"invalid {kind} security for {row['name']}")
        if not isinstance(member["Parameters"], list):
            raise ValueError(f"invalid parameters for {row['name']}")
        params = []
        for p in member["Parameters"]:
            if not isinstance(p["Name"], str):
                raise ValueError(f"invalid parameter name for {row['name']}")
            param = {"name": p["Name"], "type": type_ref(p["Type"], declarations)}
            if "Default" in p:
                if not isinstance(p["Default"], (str, bool, int, float)):
                    raise ValueError(f"invalid parameter default for {row['name']}")
                param["default"] = p["Default"]
            params.append(param)
        row["parameters"] = params
        if kind != "Event":
            ret = member["ReturnType"]
            row["returns"] = [type_ref(t, declarations) for t in (ret if isinstance(ret, list) else [ret])]
    else:
        raise ValueError(f"unknown Roblox member kind: {kind!r}")
    return row


def compact(data):
    return json.dumps(data, separators=(",", ":"), sort_keys=True, allow_nan=False)


def full_catalog(dump, build, digest):
    if type(dump.get("Version")) is not int or dump["Version"] != 1:
        raise ValueError(f"unsupported Roblox API dump version: {dump.get('Version')!r}")
    classes, enums = dump["Classes"], dump["Enums"]
    class_names = unique(classes, "class")
    enum_names = unique(enums, "enum")
    if not class_names or not enum_names:
        raise ValueError("empty Roblox API dump")
    # A local standard dump may refer to a class it omits (e.g. AuroraScript).
    # Keep that type opaque. LIVE uses the Full dump and must be self-contained.
    declarations = {"Enum": enum_names}
    if build != "local" and digest != REVIEW_DIGEST:
        declarations["Class"] = class_names
    parents = {cls["Name"]: cls["Superclass"] for cls in classes}
    checked = set()
    for cls in parents:
        path = set()
        while cls != "<<<ROOT>>>" and cls not in checked:
            if cls not in parents:
                raise ValueError(f"unknown superclass {cls}")
            if cls in path:
                raise ValueError(f"inheritance cycle at {cls}")
            path.add(cls)
            cls = parents[cls]
        checked.update(path)
    # One row per declaration, regardless of how many subclasses inherit it.
    header = {"build": build, "api_sha256": digest, "version": dump["Version"]}
    if digest in PINS:
        header["reviewed_api_sha256"] = REVIEW_DIGEST
    lines = [compact(header)[:-1] + ',"classes":[']
    for cls in sorted(classes, key=lambda x: x["Name"]):
        members = cls["Members"]
        unique(members, f"member of {cls['Name']}", allow_spaces=True)
        row = dict(name=cls["Name"], superclass=cls["Superclass"], tags=[],
                   memory_category=cls.get("MemoryCategory", ""))
        add_tags(row, cls)
        if not isinstance(row["memory_category"], str):
            raise ValueError(f"invalid memory category for {cls['Name']}")
        lines.append(compact(row)[:-1] + ',"members":[')
        for m in sorted(members, key=lambda x: x["Name"]):
            lines.append(compact(member_record(m, declarations)) + ",")
        lines[-1] = lines[-1].removesuffix(",") + "]},"
    lines[-1] = lines[-1][:-1] + '],"enums":['
    for family in sorted(enums, key=lambda x: x["Name"]):
        unique(family["Items"], f"item of {family['Name']}")
        items = []
        for item in family["Items"]:
            aliases = item.get("LegacyNames", [])
            if not isinstance(aliases, list) or not all(isinstance(a, str) for a in aliases):
                raise ValueError(f"invalid legacy names for {item['Name']}")
            value = item["Value"]
            if type(value) is not int or not -(2**31) <= value < 2**31:
                raise ValueError(f"invalid enum code for {item['Name']}")
            entry = dict(name=item["Name"], value=value)
            if aliases:
                entry["legacy_names"] = aliases
            add_tags(entry, item)
            items.append(entry)
        row = dict(name=family["Name"], tags=[], items=items)
        add_tags(row, family)
        lines.append(compact(row) + ",")
    lines[-1] = lines[-1][:-1] + "]}"
    return "\n".join(lines) + "\n"


def enum_catalog(dump):
    # The lightweight compiler index also represents empty enum families.
    rows = []
    for family in sorted(dump["Enums"], key=lambda f: f["Name"]):
        rows.append("enum " + family["Name"])
        for item in family["Items"]:
            aliases = [a for a in item.get("LegacyNames", []) if identifier(a)]
            rows.append(" ".join([str(item["Value"]), item["Name"], *aliases]))
    return "".join(row + "\n" for row in rows)


def _caps_allowed(caps, direction):
    if caps is None:
        return True
    if isinstance(caps, dict):
        caps = caps.get(direction, [])
    return isinstance(caps, list) and all(c in ALLOWED_PROPERTY_CAPS for c in caps)


def _map_property_type(value_type, enums):
    cat, name = value_type["Category"], value_type["Name"]
    if cat == "Primitive":
        return {"bool": "bool", "string": "string", "int": "int", "int64": "int",
                "float": "number", "double": "number"}.get(name)
    if cat == "DataType" and name in SUPPORTED_DATATYPES:
        return name
    if cat == "Enum" and name in enums:
        return f"Enum.{name}"
    return None


def handle_property(member, enums):
    if member["MemberType"] != "Property":
        return None
    flags = set(tags(member))
    if flags & {"Deprecated", "NotScriptable", "Hidden", "WriteOnly"}:
        return None
    sec, caps = member["Security"], member.get("Capabilities")
    if sec["Read"] != "None" or not _caps_allowed(caps, "Read"):
        return None
    ty = _map_property_type(member["ValueType"], enums)
    if ty is None:
        return None
    writable = sec["Write"] == "None" and "ReadOnly" not in flags and _caps_allowed(caps, "Write")
    return f"{ty} {'rw' if writable else 'ro'}"


def property_catalog(dump):
    enums = {family["Name"] for family in dump["Enums"]}
    lines = []
    parents = {cls["Name"]: cls["Superclass"] for cls in dump["Classes"]}
    allowed = set()
    skipped = []
    for cls in sorted(dump["Classes"], key=lambda c: c["Name"]):
        cname = cls["Name"]
        lines.append(f"class {cname} {cls['Superclass']}\n")
        for member in sorted(cls["Members"], key=lambda m: m["Name"]):
            name = member["Name"]
            if not identifier(name):
                continue
            spec = handle_property(member, enums)
            if spec is None:
                skipped.append((cname, name))
            else:
                allowed.add((cname, name))
                lines.append(f"prop {cname} {name} {spec}\n")
    # A restricted declaration must hide a usable property on an ancestor.
    for cname, name in skipped:
        ancestor = parents[cname]
        while ancestor in parents:
            if (ancestor, name) in allowed:
                lines.append(f"hide {cname} {name}\n")
                break
            ancestor = parents[ancestor]
    return "".join(lines)


def extract(raw):
    """Reproduce the *separate* audited Engine adapters at their pinned revision."""
    if hashlib.sha256(raw).hexdigest() not in PINS:
        raise ValueError(f"expected pinned Studio dump from {URL} ({FULL_DIGEST})")
    review = json.loads((HERE / "review.json").read_bytes())
    selected = {name: set() for name in review["classes"]}
    for kind in ("callbacks", "events", "methods", "properties"):
        for key in review[kind]:
            cls, member = key.split(".", 1)
            selected[cls].add(member)
    dump = json.loads(raw)
    classes = []
    for cls in dump["Classes"]:
        name = cls["Name"]
        if name in selected:
            wanted = selected.pop(name)
            # The standard dump omits the Full API's property defaults.
            members = [{k: v for k, v in m.items() if k != "Default"}
                       for m in cls["Members"] if m["Name"] in wanted]
            if {m["Name"] for m in members} != wanted:
                raise ValueError(f"missing reviewed member in {name}")
            classes.append(dict(Name=name, Superclass=cls["Superclass"], Members=members))
    if selected:
        raise ValueError(f"missing reviewed classes: {sorted(selected)}")
    rows = ",\n".join(map(compact, classes))
    excerpt = f'{{"Classes":[\n{rows}\n],"Version":{dump["Version"]}}}\n'
    if hashlib.sha256(excerpt.encode()).hexdigest() != review["excerpt_sha256"]:
        raise ValueError("the Studio dump does not reproduce the reviewed Engine excerpt")
    return excerpt


def tls_context():
    # Some Python distributions leave OpenSSL's default CA paths empty.
    # Respect explicitly configured trust roots. Never disable verification.
    cafile, capath = os.environ.get("SSL_CERT_FILE"), os.environ.get("SSL_CERT_DIR")
    if cafile or capath:
        return ssl.create_default_context(cafile=cafile or None, capath=capath or None)
    ctx = ssl.create_default_context()
    if not ctx.cert_store_stats()["x509_ca"]:
        for path in ("/etc/ssl/cert.pem", "/etc/ssl/certs/ca-certificates.crt",
                     "/etc/pki/tls/certs/ca-bundle.crt"):
            if Path(path).is_file():
                ctx.load_verify_locations(cafile=path)
                break
    return ctx


def download(url, context, timeout, limit):
    if not url.startswith("https://"):
        raise ValueError("expected an HTTPS URL for Roblox")
    req = urllib.request.Request(url, headers={"User-Agent": "pristine-build"})
    with urllib.request.urlopen(req, timeout=timeout, context=context) as resp:
        if not resp.geturl().startswith("https://"):
            raise ValueError("expected an HTTPS response from Roblox")
        data = resp.read(limit + 1)
        if len(data) > limit:
            raise ValueError("Roblox response too large")
        return data


def write_atomic(path, data):
    tmp = None
    try:
        with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as f:
            tmp = Path(f.name)
            f.write(data)
        tmp.chmod(path.stat().st_mode & 0o777 if path.is_file() else 0o644)
        tmp.replace(path)
    finally:
        if tmp is not None:
            tmp.unlink(missing_ok=True)


def catalogs(raw, build):
    digest = hashlib.sha256(raw).hexdigest()
    if build == BUILD and digest != FULL_DIGEST:
        raise ValueError(f"unexpected SHA-256 for pinned deployment {BUILD}")
    if digest in PINS:
        build = BUILD
    dump = json.loads(raw)
    return {"catalog.json": full_catalog(dump, build, digest),
            "enum_items.txt": enum_catalog(dump), "properties.txt": property_catalog(dump)}


def fetch_latest(cache_dir=None, timeout=5):
    context = tls_context()
    meta = json.loads(download(LIVE_VERSION_URL, context, timeout, 65536))
    build = meta.get("clientVersionUpload", "")
    if not re.fullmatch(r"version-[0-9a-f]{1,64}", build):
        raise ValueError(f"unexpected Studio version string: {build!r}")
    cache = cache_dir / f"{build}-Full-API-Dump.json" if cache_dir else None
    if cache and cache.is_file() and cache.stat().st_size <= MAX_DUMP_BYTES:
        try:
            raw = cache.read_bytes()
            return raw, catalogs(raw, build)
        except (ValueError, KeyError, TypeError, AttributeError):
            pass  # Replace a corrupt cache entry only after validating the download.
    raw = download(f"https://setup.rbxcdn.com/{build}-Full-API-Dump.json", context,
                   max(timeout, 15), MAX_DUMP_BYTES)
    files = catalogs(raw, build)
    if cache:
        cache_dir.mkdir(parents=True, exist_ok=True)
        write_atomic(cache, raw)
    return raw, files


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("dump", nargs="?", type=Path)
    source.add_argument("--fetch", action="store_true")
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--cache-dir", type=Path)
    parser.add_argument("--emit-dir", type=Path)
    parser.add_argument("--allow-unpinned", action="store_true")
    parser.add_argument("--timeout", type=int, default=5)
    args = parser.parse_args()
    if args.fetch:
        raw, files = fetch_latest(args.cache_dir, args.timeout)
    else:
        with args.dump.open("rb") as f:
            raw = f.read(MAX_DUMP_BYTES + 1)
        if len(raw) > MAX_DUMP_BYTES:
            parser.error("Roblox dump too large")
        files = catalogs(raw, "local")
        if not args.allow_unpinned and hashlib.sha256(raw).hexdigest() not in PINS:
            parser.error("unrecognized dump, use --allow-unpinned to generate a custom catalog")
    out = args.emit_dir or HERE
    digest = hashlib.sha256(raw).hexdigest()
    if args.emit_dir is None and digest in PINS:
        if digest == REVIEW_DIGEST:
            # Do not replace the complete snapshot with the smaller excerpt's source.
            files = {}
        files["api.json"] = extract(raw)
    if args.check:
        for name, data in files.items():
            if (out / name).read_bytes() != data.encode():
                parser.exit(1, f"{name} differs from the generated Roblox catalog\n")
    else:
        out.mkdir(parents=True, exist_ok=True)
        for name, data in files.items():
            write_atomic(out / name, data.encode())


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, TypeError, KeyError, AttributeError) as error:
        sys.exit(f"Roblox API extraction failed: {error}")
