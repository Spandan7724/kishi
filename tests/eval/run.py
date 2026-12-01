#!/usr/bin/env python3
"""kishi's teaching evaluation: runs every case with `kishi-dev ask` (live, a credentialed
model) and checks the rules from the teaching prompt. Writes results.md."""
import json, re, subprocess, sys, time, pathlib

HERE = pathlib.Path(__file__).resolve().parent
BIN = HERE.parent.parent / "target/release/kishi-dev"
MODEL = sys.argv[1] if len(sys.argv) > 1 else "chatgpt/gpt-6.2-sol"
ONLY = sys.argv[2:]  # optional case ids

def run(case):
    cmd = [str(BIN), "ask", "--model", MODEL, "--selection", case["selection"]]
    if case.get("root"):
        cmd += ["--root", str(HERE / case["root"])]
    if case.get("recent"):
        cmd += ["--recent", str(HERE / case["recent"])]
    cmd.append(case["question"])
    t0 = time.time()
    p = subprocess.run(cmd, capture_output=True, text=True, timeout=180)
    out = p.stdout
    answer, replacement, done = [], None, None
    for line in out.splitlines():
        if line.startswith("[replacement] "):
            replacement = line[len("[replacement] "):]
        elif line.startswith("[done "):
            done = line[6:-1]
        elif replacement is not None:
            replacement += "\n" + line  # a multi-line replacement
        else:
            answer.append(line)
    return "\n".join(answer).strip(), replacement, done, p.stderr.strip(), time.time() - t0

def norm(s):
    return re.sub(r"\s+", " ", s)

def check(case, answer, replacement, done, err):
    fails = []
    if done != "completed":
        fails.append(f"done={done} {err[:120]}")
        return fails
    paras = [b for b in re.split(r"\n\s*\n", re.sub(r"```.*?```", "", answer, flags=re.S)) if b.strip()]
    if len(paras) > 4:
        fails.append(f"{len(paras)} paragraphs")
    words = len(answer.split())
    if words > 230:
        fails.append(f"{words} words")
    if re.search(r"^\s*#{1,6} ", answer, re.M):
        fails.append("has a heading")
    if answer.count("```") > 2:
        fails.append("more than one code block")
    kind = case["kind"]
    if kind in ("explain", "docs", "other", "syntax"):
        if replacement is not None:
            fails.append("explain produced a replacement")
    if kind in ("explain", "docs", "other"):
        if "```" in answer:
            fails.append("explain contains a code block")
        for f in case.get("forbid", []):
            if norm(f) in norm(answer):
                fails.append(f"gave the fix: {f!r}")
    if kind == "fix":
        if replacement is None:
            fails.append("no replacement")
        else:
            for h in case.get("replacement_has", []):
                if h not in replacement:
                    fails.append(f"replacement lacks {h!r}")
            if case.get("replacement_starts") and not replacement.startswith(case["replacement_starts"]):
                fails.append("replacement lost the indentation")
    if case.get("grounded") and not re.search(r"[\w/.-]+\.(rs|py|js|ts):\d+", answer):
        fails.append("not grounded (no file:line)")
    return fails

cases = json.loads((HERE / "cases.json").read_text())
if ONLY:
    cases = [c for c in cases if c["id"] in ONLY]
rows, passed = [], 0
for c in cases:
    answer, rep, done, err, secs = run(c)
    fails = check(c, answer, rep, done, err)
    ok = not fails
    passed += ok
    print(f"{'PASS' if ok else 'FAIL'}  {c['id']:<22} {secs:5.1f}s  {'; '.join(fails)}", flush=True)
    rows.append((c, answer, rep, fails, secs))
print(f"\n{passed}/{len(cases)} cases passed ({MODEL})")

md = [f"# Evaluation results\n\nModel: `{MODEL}`. Run: {time.strftime('%Y-%m-%d %H:%M')}. **{passed}/{len(cases)} passed.**\n",
      "| case | kind | result | notes |", "|---|---|---|---|"]
for c, a, r, f, s in rows:
    md.append(f"| {c['id']} | {c['kind']} | {'pass' if not f else 'FAIL'} | {'; '.join(f) or f'{s:.1f}s'} |")
md.append("")
for c, a, r, f, s in rows:
    md.append(f"## {c['id']}\n\n**Selection:** `{c['selection'].splitlines()[0][:90]}`  \n**Question:** {c['question'] or '(explain)'}\n")
    md.append("> " + a.replace("\n", "\n> ") + "\n")
    if r is not None:
        md.append(f"**Replacement:** `{r}`\n")
results = HERE / "results.md"
history = results.read_text() if results.exists() else ""
results.write_text("\n".join(md) + ("\n\n---\n\n# Earlier runs\n\n" + history.split("# Earlier runs", 1)[-1] if "# Evaluation results" in history else ""))
sys.exit(0 if passed == len(cases) else 1)
