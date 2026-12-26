#!/usr/bin/env python3
"""Prints the licenses of all libraries in the program. usage: licenses.py [target]"""
import json, pathlib, subprocess, sys

target = sys.argv[1] if len(sys.argv) > 1 else "x86_64-unknown-linux-gnu"
meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target]))
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
todo = [i for i, p in packages.items() if p["name"] == "halcyon" and not p["source"]]
seen = set()
while todo:
    i = todo.pop()
    if i not in seen:
        seen.add(i)
        todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
texts, without = {}, []
for p in sorted((packages[i] for i in seen if packages[i]["source"]), key=lambda p: p["name"]):
    name = f"{p['name']} {p['version']} ({p['license']})"
    folder = pathlib.Path(p["manifest_path"]).parent
    files = [f for f in sorted(folder.iterdir()) if f.is_file()
             and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE"))]
    if not files:
        without.append(f"{name} {p['repository'] or ''}")
    for f in files:
        texts.setdefault(f.read_text(errors="replace").strip(), []).append(name)
print("Halcyon contains these libraries.\n")
for text, names in texts.items():
    print("=" * 80 + "\n" + "\n".join(dict.fromkeys(names)) + "\n" + "-" * 80 + f"\n{text}\n")
print("=" * 80 + "\nThese libraries name a license but include no text:\n" + "\n".join(without))
