"""Offline declaration example. No issue is selected, claimed, or closed implicitly."""
from adm import workflow, issue, human, terminal, route

nodes = [
    issue(
        "inspect_candidates",
        tracker="primary",
        operation="list",
        arguments={"labels": ["needs-review"], "page": {"size": 20}},
        result_file="handoffs/{run}/{token}/{visit}.json",
    ),
    human(
        "choose",
        "Inspect the recorded query page. Record a finding on the explicitly bound proposal issue?",
        {"record": "Record finding", "stop": "Stop without changing the issue"},
    ),
    issue(
        "record_finding",
        tracker="primary",
        operation="comment_add",
        target={"context": "proposal"},
        arguments={"body": "The workflow's review finding has been recorded."},
        result_file="handoffs/{run}/{token}/{visit}.json",
    ),
    terminal("recorded", "Finding recorded; issue status unchanged", "succeeded"),
    terminal("blocked", "Operator attention required", "blocked"),
]
routes = [
    route("inspect_candidates", "succeeded", "choose"),
    route("inspect_candidates", "empty", "choose"),
    route("choose", "record", "record_finding"),
    route("choose", "stop", "blocked"),
    route("record_finding", "succeeded", "recorded"),
]
for step in ["inspect_candidates", "record_finding"]:
    for outcome in ["not_found", "unsupported", "conflict", "failed"]:
        routes.append(route(step, outcome, "blocked"))

workflow("explicit-issue-review", "inspect_candidates", nodes, routes)
