#!/usr/bin/env python3
"""Operator-assisted Document digest canary on an authorized, disposable staging tenant."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from email import policy
from email.parser import BytesParser
from http.client import HTTPSConnection
import json
import math
import os
from pathlib import Path
import re
import sys
import time
from uuid import UUID, uuid4


class Stop(Exception):
    """Only constant, safe diagnostics may reach the console."""


def require(condition, message):
    if not condition:
        raise Stop(message)


def configure(env, count, budget, spacing=0):
    origin = env["ORIGIN"]
    require(re.fullmatch(r"https://[a-zA-Z0-9.-]+(?::[0-9]{1,5})?", origin),
            "Use a bare HTTPS staging origin.")
    tenant = str(UUID(env["TENANT"]))
    recipient = env["SINK_ADDRESS"]
    require(re.fullmatch(r"[\w.+-]+@[\w.-]+\.test", recipient, re.ASCII),
            "Use a verified synthetic address on a non-relaying .test sink.")
    require(1 <= count <= 20, "Choose one to twenty runs.")
    require(0 <= spacing <= 1800 and (count - 1) * spacing <= 1800,
            "Limit the submission window to 30 minutes to leave time for approval.")
    cap = int(env["ATOM_AGENT_MAX_COST_MICROS"])
    require(1 <= cap <= 1_000_000_000 and 3 * count * cap <= budget,
            "The authorized budget must cover all three attempts per run.")
    require(env["SESSION"] and env["SESSION"].isascii() and not re.search(r"\s", env["SESSION"]),
            "A staging owner session is required.")
    return origin, tenant, recipient, cap


def client(origin, session, connection=HTTPSConnection):
    # No redirects, ambient proxy, retries, or credentials on a command line.
    def http(path, data=None, method=None, expect=(200, 201, 202, 204), request_id=None):
        conn = connection(origin.split("://", 1)[1], timeout=15)
        headers = {"Content-Type": "application/json"}
        if path != "/health/ready":
            headers["Authorization"] = "Bearer " + session
        if request_id:
            headers["X-Request-ID"] = request_id
        if isinstance(data, bytes):
            headers["Content-Type"] = "text/plain"
        elif data is not None:
            data = json.dumps(data).encode()
        try:
            conn.request(method or ("POST" if data is not None else "GET"), path, data, headers)
            response = conn.getresponse()
            require(response.status in expect, f"Unexpected HTTP {response.status}.")
            if response.status >= 400:
                return None
            if request_id:
                require(response.getheader("X-Request-ID") == request_id, "Request ID changed.")
            raw = response.read(1_048_577)
            require(len(raw) <= 1_048_576, "Oversized response.")
            if raw and path != "/health/ready" and method != "DELETE":
                return json.loads(raw)
        finally:
            conn.close()
    return http


def verify_mail(folder, preview):
    files = list(folder.glob("*.eml"))
    require(len(files) == 1, "Export every message from the isolated sink. Expected exactly one.")
    with files[0].open("rb") as file:
        raw = file.read(65_537)
    require(len(raw) <= 65_536, "Unexpected sink message size.")
    msg = BytesParser(policy=policy.default).parsebytes(raw)
    require(msg["Message-ID"] == f'<{preview["action_id"]}@atom.invalid>'
            and msg.get_all("To") == [preview["recipient"]]
            and not msg["Cc"] and not msg["Bcc"]
            and msg["Subject"] == preview["subject"]
            and msg.get_content_type() == "text/plain"
            and msg.get_content().replace("\r\n", "\n").removesuffix("\n")
            == preview["body"].replace("\r\n", "\n").removesuffix("\n"),
            "Message-ID, recipient, subject or body differs from the approved action.")


def check_report(job, source, recipient, cap):
    preview = job["preview"]
    require(job["status"] == "awaiting_approval" and preview
            and preview["recipient"] == recipient and preview["body"] == job["answer"]
            and re.search(r"\b15 January\b", job["answer"])
            and "grant form" in job["answer"].lower(), "Unexpected answer or preview.")
    citations = job["citations"]
    require(len(citations) == 1 and citations[0]["source_id"] == source
            and citations[0]["revision"] >= 0 and citations[0]["start"] == 0
            and citations[0]["end"] == len(NOTE), "Incorrect source evidence.")
    require(0 < job["input_tokens"] <= 8192 and 0 < job["output_tokens"] <= 512
            and 0 < job["cost_micros"] <= cap and 1 <= job["attempts"] <= 3,
            "Invalid model usage or cost.")


NOTE = b"The grant form is due 15 January."


def exercise(http, tenant, recipient, count, cap, folder, checkpoint, interval=2, timeout=None, spacing=0):
    tenant_query = "?tenant_id=" + tenant
    definitions = "/v1/agents/definitions"
    http("/health/ready", expect=(200,))
    http(definitions + tenant_query)
    source = str(UUID(http(f"/files?name=digest-{uuid4().hex}.txt&tenant_id={tenant}", NOTE)["id"]))
    print(f"Synthetic source {source}", flush=True)
    definition = http(definitions + tenant_query, {
        "purpose": "Name the grant form and its deadline. Use the exact date wording in the file.",
        "source_ids": [source], "preference": "Date first", "timezone": "UTC", "daily_at": None,
    })
    require(definition["model"] == "gpt-4o-mini" and definition["source_ids"] == [source],
            "Staging requires the configured real model and only the synthetic source.")
    agent = str(UUID(definition["id"]))
    print(f"Synthetic definition {agent}", flush=True)
    runs = f"{definitions}/{agent}/runs{tenant_query}"

    def submit(_):
        request_id = str(uuid4())
        started = time.monotonic()
        rid = str(UUID(http(runs, {}, request_id=request_id)["id"]))
        print(f"Run {rid} request {request_id}", flush=True)
        return rid, started

    def history():
        result = {row["id"]: row for row in http(runs)}
        require(result.keys() == starts.keys(), "History did not match the submitted batch.")
        return result

    initial = 1 if spacing else count
    with ThreadPoolExecutor(max_workers=min(initial, 4)) as pool:
        starts = dict(pool.map(submit, range(initial)))
    require(len(starts) == initial, "Duplicate run IDs.")
    checkpoint("queued", None)
    begin = min(starts.values())
    latencies = {}
    deadline = begin + (timeout or 120 + max(90, spacing) * count)
    peak_pending = 0
    while True:
        if len(starts) < count and time.monotonic() - max(starts.values()) >= spacing:
            rid, started = submit(None)
            require(rid not in starts, "Duplicate run ID.")
            starts[rid] = started
            checkpoint("queued", None)
        reports = history()
        peak_pending = max(peak_pending, sum(row["status"] == "queued" for row in reports.values()))
        observed = time.monotonic()
        require(observed <= deadline, "Queue drain deadline exceeded.")
        for rid, job in reports.items():
            if job["status"] not in ("queued", "running"):
                check_report(job, source, recipient, cap)
                latencies.setdefault(rid, observed - starts[rid])
        if len(latencies) == count:
            break
        delay = interval
        if len(starts) < count:
            delay = min(delay, max(0, max(starts.values()) + spacing - observed))
        time.sleep(delay)
    times = sorted(latencies.values())
    metrics = {
        "runs": count, "source_bytes": len(NOTE), "drain_s": round(observed - begin, 3),
        "spacing_s": spacing, "peak_queued_observed": peak_pending,
        "last_start_to_drain_s": round(observed - max(starts.values()), 3),
        "reports_per_s": round(count / (observed - begin), 4),
        "p50_s": round(times[math.ceil(count * .5) - 1], 3),
        "p95_s": round(times[math.ceil(count * .95) - 1], 3),
        "retries": sum(job["attempts"] - 1 for job in reports.values()),
        "successful_draft_micros": sum(job["cost_micros"] for job in reports.values()),
    }
    print(json.dumps(metrics), flush=True)
    selected = next(iter(starts))
    for rid, job in reports.items():
        if rid != selected:
            http(f"/v1/agents/runs/{rid}/reject{tenant_query}", {"digest": job["preview"]["digest"]})
    checkpoint("restart", None)
    http("/health/ready", expect=(200,))
    live = history()
    require(live[selected] == reports[selected] and all(
        row["status"] == "rejected" for rid, row in live.items() if rid != selected),
        "Report or decision changed across restart.")
    preview = live[selected]["preview"]
    print(f"Inspect run {selected} and action {UUID(preview['action_id'])} privately.", flush=True)
    checkpoint("approve", live[selected])
    end = time.monotonic() + 60
    while True:
        current = history()[selected]
        require(current["preview"] == preview, "The selected preview changed during approval.")
        status = current["status"]
        if status == "accepted":
            break
        require(status in ("approved", "dispatching") and time.monotonic() < end,
                "Missing acceptance. Stop and reconcile the action without retrying.")
        time.sleep(interval)
    # Only replay an already accepted decision. The first approval must come from the owner.
    http(f"/v1/agents/runs/{selected}/approve{tenant_query}", {"digest": preview["digest"]},
         expect=(409,))
    http("/files/" + source, method="DELETE")
    require(all(job["answer"] is None and job["preview"] is None and not job["citations"]
                for job in history().values()), "Source removal left derived content visible.")
    http(runs, {}, expect=(403,))
    checkpoint("rollback", None)
    http("/health/ready", expect=(200,))
    http(runs, expect=(404,))
    checkpoint("export", None)
    verify_mail(folder, preview)
    return metrics


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=1)
    parser.add_argument("--spacing-seconds", type=int, default=0,
                        help="Minimum gap between starts. Zero submits a burst with four clients.")
    parser.add_argument("--budget-micros", type=int, required=True)
    parser.add_argument("--sink-export", type=Path, required=True)
    args = parser.parse_args()
    origin, tenant, recipient, cap = configure(os.environ, args.runs, args.budget_micros, args.spacing_seconds)
    require(args.sink_export.is_dir() and not any(args.sink_export.iterdir()),
            "Start with an empty, private sink export directory.")
    require(sys.stdin.isatty(), "Interactive operator approval is required.")
    print(f"Target {origin}, tenant {tenant}, maximum configured estimate {args.runs * cap * 3} micro-USD.")
    require(input("Confirm isolated staging, matching caps, cron only and non-relaying sink [stage] ") == "stage",
            "No staging confirmation.")
    prompts = {
        "restart": "Match Worker request IDs, then stop cron. Restart Rust, wait for readiness [restart] ",
        "approve": "Review the sole pending preview in the UI and approve only that sink message [approve] ",
        "rollback": "Keep cron off. Disable dispatch and agents, restart Rust, wait for readiness [rollback] ",
        "export": "Export all sink messages as .eml into the empty private directory [export] ",
    }

    def checkpoint(step, _):
        if step in prompts:
            require(input(prompts[step]) == step, "Operator stopped the check.")

    exercise(client(origin, os.environ["SESSION"]), tenant, recipient, args.runs,
             cap, args.sink_export, checkpoint, spacing=args.spacing_seconds)
    print("PASS operator-assisted staging checks. Reconcile Worker logs, billing and capacity separately.")


if __name__ == "__main__":
    try:
        main()
    except Stop as error:
        sys.exit(f"STOP {error}")
    except (Exception, KeyboardInterrupt) as error:
        sys.exit(f"STOP {type(error).__name__}. Check staging configuration and reconcile any created IDs.")
