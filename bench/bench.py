import argparse
import concurrent.futures
import csv
import json
import os
import shutil
import statistics
import subprocess
import sys
import uuid
from pathlib import Path

import session
from tasks import FIRST, SAFE, TASKS, THEN

ROOT = Path(os.environ.get("BENCH_DIR", "~/.cache/agent-tools-bench")).expanduser()
PACKAGES = ["pytest==8.4.2", "freezegun==1.5.5"]
FIELDS = ["run", "new_tokens", "output_tokens", "turns", "seconds", "dollars", "wrong"]
TASKS = {**TASKS, "session": (session.make, session.PROMPT, session.check)}
WITH_NODE = ["node", "session"]
ARMS = {arm: ["bug", "rename", "rust", *WITH_NODE] for arm in ("plain", "guide")}
CUTS = {"cut": ["long"], "handover": ["long"]}
HOOK = [{"hooks": [{"type": "command", "command": "ash handover --hook"}]}]
HOOKS = {"hooks": {"SessionStart": HOOK}}


def prepared():
    bin = ROOT / "venv/bin"
    if not bin.exists():
        subprocess.run([sys.executable, "-m", "venv", bin.parent], check=True)
        subprocess.run([bin / "pip", "install", "-q", *PACKAGES], check=True)
    os.environ["PATH"] = f"{bin}{os.pathsep}{os.environ['PATH']}"


def parts(run):
    task, arm, _ = run.split("-")
    return task, arm


def guide():
    text = subprocess.check_output(["ard", "skills", "guide"], text=True)
    return text.split("---\n", 2)[2].strip()


def prompt(run, node):
    task, arm = parts(run)
    target = ROOT / "runs" / run
    names = {"dir": target, "run": run, "node": node}
    texts = [TASKS[task][1].format(**names)]
    texts += [FIRST] if task == "long" else []
    texts.append(SAFE.format(**names))
    if arm != "plain":
        known = f"\n\n`arc` knows {node} as a node." if task in WITH_NODE else ""
        texts.append(guide() + known)
    return "\n\n".join(texts)


def make(run, node=None):
    target = ROOT / "runs" / run
    if target.exists():
        shutil.rmtree(target)
    target.mkdir(parents=True)
    task = parts(run)[0]
    TASKS[task][0](target, ROOT, *([node] if task == "session" else []))
    return target


def check(run, node):
    return TASKS[parts(run)[0]][2](ROOT / "runs" / run, node)


def claude(run, text, *options):
    target = ROOT / "runs" / run
    own = target / "tmp"
    own.mkdir(exist_ok=True)
    command = ["claude", "-p", "--output-format", "json", "--strict-mcp-config"]
    command += ["--setting-sources", "project", "--allowedTools", "Bash,Read,Edit,Write,Grep,Glob"]
    done = subprocess.run(
        [*command, *options],
        input=text,
        cwd=target,
        env={**os.environ, "TMPDIR": str(own)},
        capture_output=True,
        text=True,
        timeout=1800,
    )
    try:
        data = json.loads(done.stdout)
    except json.JSONDecodeError:
        data = {"is_error": True, "result": done.stdout + done.stderr}
    if data.get("is_error"):
        raise RuntimeError(f"{run}: {str(data.get('result'))[-500:]}")
    usage = data["usage"]
    return {
        "run": run,
        "new_tokens": sum(usage[k] for k in ("input_tokens", "cache_creation_input_tokens", "output_tokens")),
        "output_tokens": usage["output_tokens"],
        "turns": data["num_turns"],
        "seconds": round(data["duration_ms"] / 1000),
        "dollars": round(data["total_cost_usd"], 4),
    }


def measure(run, node, options):
    make(run, node)
    task = parts(run)[0]
    if task == "session":
        name = str(uuid.uuid4())
        first = claude(run, prompt(run, node), "--session-id", name, *options)
        claude(run, "/compact", "--resume", name, *options)
        session.go_on(ROOT / "runs" / run)
        row = claude(run, session.GO_ON, "--resume", name, *options)
        row = {**row, **{key: first[key] + row[key] for key in FIELDS[1:-1]}}
    elif task != "long":
        row = claude(run, prompt(run, node), "--no-session-persistence", *options)
    else:
        name = str(uuid.uuid4())
        hooks = ["--settings", json.dumps(HOOKS)] if parts(run)[1] == "handover" else []
        claude(run, prompt(run, node), "--session-id", name, *hooks, *options)
        claude(run, "/compact", "--resume", name, *hooks, *options)
        row = claude(run, THEN, "--resume", name, *hooks, *options)
    return {**row, "wrong": "; ".join(check(run, node))}


def saved(rows):
    path = ROOT / "results.csv"
    is_new = not path.exists()
    with path.open("a", newline="") as file:
        writer = csv.DictWriter(file, FIELDS)
        if is_new:
            writer.writeheader()
        writer.writerows(rows)
    return path


def table(path):
    cells = {}
    for row in csv.DictReader(path.open()):
        cells.setdefault(parts(row["run"]), []).append(row)
    print("| task | arm | runs | right | new tokens | turns | seconds |")
    print("| --- | --- | --- | --- | --- | --- | --- |")
    for (task, arm), rows in sorted(cells.items()):
        known = [[float(r[f]) for r in rows if r[f]] for f in ("new_tokens", "turns", "seconds")]
        middle = [round(statistics.median(values)) if values else "" for values in known]
        right = sum(not row["wrong"] for row in rows)
        print("|", " | ".join(str(one) for one in (task, arm, len(rows), right, *middle)), "|")


def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("make", "check", "run", "table"):
        one = commands.add_parser(name)
        one.add_argument("--node", help="a machine for the tasks `node` and `session`: the same name for ssh and arc")
        if name in ("make", "check"):
            one.add_argument("runs", nargs="+", metavar="TASK-ARM-N")
        if name == "run":
            one.add_argument("--times", type=int, default=3)
            one.add_argument("--arms", default="plain,guide,cut,handover")
            one.add_argument("--at-once", type=int, default=2)
            one.add_argument("--model")
        if name == "table":
            one.add_argument("file", type=Path, nargs="?", default=ROOT / "results.csv")
    args = parser.parse_args()
    if args.command in ("check", "run"):
        prepared()
    if args.command == "make":
        for run in args.runs:
            make(run, args.node)
            print(prompt(run, args.node))
    elif args.command == "check":
        wrong = {run: check(run, args.node) for run in args.runs}
        for run, reasons in wrong.items():
            print(run, "; ".join(reasons) or "right")
        sys.exit(any(wrong.values()))
    elif args.command == "table":
        table(args.file)
    else:
        known = {**ARMS, **CUTS}
        runs = [
            f"{task}-{arm}-{number}"
            for number in range(1, args.times + 1)
            for arm in args.arms.split(",")
            for task in known[arm]
            if task not in WITH_NODE or args.node
        ]
        options = ["--model", args.model] if args.model else []
        ROOT.mkdir(parents=True, exist_ok=True)
        make("bug-plain-0")
        claude("bug-plain-0", "Say yes.", "--no-session-persistence", *options)
        with concurrent.futures.ThreadPoolExecutor(args.at_once) as pool:
            jobs = [pool.submit(measure, run, args.node, options) for run in runs]
            for job in concurrent.futures.as_completed(jobs):
                try:
                    row = job.result()
                except RuntimeError as error:
                    print(error, file=sys.stderr)
                    continue
                path = saved([row])
                print(row["run"], row["new_tokens"], row["wrong"] or "right", flush=True)
        table(path)


if __name__ == "__main__":
    main()
