"""Minimal JDT transport. Track every decompilation outside the Git fixture."""
import json
from pathlib import Path
import sys

sources = {}
log = Path(__file__).with_name("fetches")


def location(uri, line=0, character=0):
    start = dict(line=line, character=character)
    return dict(uri=uri, range=dict(start=start, end=start))


def dependency(name, path=None):
    # JDT can report the same source file for different binary classes.
    path = path or name + ".class"
    uri = f"jdt://contents/lib.jar/lib/{path}?=app/%5C/lib.jar%3Clib%28{name}.class"
    sources[uri] = name
    return location(uri)


while line := sys.stdin.buffer.readline():
    size = int(line.split(b":")[1])
    sys.stdin.buffer.readline()
    request = json.loads(sys.stdin.buffer.read(size))
    if "id" not in request:
        continue
    method, params = request["method"], request["params"]
    if method == "initialize":
        result = {"capabilities": {}}
    elif method == "textDocument/implementation":
        row = params["position"]["line"]
        if row == 2:
            left = dependency("Buckets$Left", "Buckets.java")
            right = dependency("Buckets$Right", "Buckets.java")
            local = Path("Local.java").resolve().as_uri()
            flat = dependency("Flat")
            link = dict(targetUri=flat["uri"], targetSelectionRange=flat["range"],
                        targetRange=flat["range"])
            result = [left, location(local, 1, 6), left, right, link,
                      location("jdt://other/lib/Invalid.class"),
                      location("jdt://contents/lib/Invalid.txt")]
        elif row == 3:
            result = [dependency(f"Impl{i}") for i in range(32)]
        else:
            assert row == 4
            result = [dependency("Only")]
    else:
        assert method == "java/classFileContents"
        name = sources[params["uri"]]
        with log.open("a") as output:
            print(name, file=output)
        result = "// Source code is decompiled\npackage lib;\n"
        if name.startswith("Buckets$"):
            result += "class Buckets {\n static class Left {}\n static class Right {}\n}"
        else:
            result += f"/** {name} */\npublic class {name} {{}}"
    data = json.dumps(dict(id=request["id"], jsonrpc="2.0", result=result)).encode()
    sys.stdout.buffer.write(b"Content-Length: %d\r\n\r\n" % len(data) + data)
    sys.stdout.buffer.flush()
