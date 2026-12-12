from adm import workflow, agent, human, terminal, route
from lib.checks import checks

check_nodes, check_routes = checks()

workflow(
    id="proposal-delivery",
    entry="pick_task",
    max_runtime_seconds=7200,
    nodes=[
        agent("pick_task", "coordinator", ["ready", "waiting", "complete"]),
        agent("implement", "developer", ["ready"], context="task", session="reuse_task"),
    ] + check_nodes + [
        agent("assess", "coordinator", ["accepted", "rework"], context="task"),
        agent("integrate", "developer", ["integrated", "blocked"], context="task", session="reuse_task"),
        agent("record_task", "coordinator", ["recorded"], context="task"),
        agent("finish_proposal", "coordinator", ["recorded"]),
        human("no_ready", "No ready task. What should happen next?",
              {"check_again": "Check dependencies again", "stop": "Stop delivery"}),
        human("rework_limit", "Rework limit reached or integration blocked.",
              {"rework": "Authorize another implementation visit", "stop": "Stop delivery"}, context="task"),
        terminal("proposal_done", "Configured proposal delivery complete", "succeeded"),
        terminal("blocked", "Delivery stopped for intervention", "blocked"),
    ],
    routes=[
        route("pick_task", "ready", "implement"),
        route("pick_task", "waiting", "no_ready"),
        route("pick_task", "complete", "finish_proposal"),
        route("implement", "ready", "checks"),
        route("assess", "accepted", "integrate"),
        route("assess", "rework", "implement", max_traversals=3,
              limit_scope="task", on_limit="rework_limit"),
        route("integrate", "integrated", "record_task"),
        route("integrate", "blocked", "rework_limit"),
        route("record_task", "recorded", "pick_task"),
        route("finish_proposal", "recorded", "proposal_done"),
        route("no_ready", "check_again", "pick_task"),
        route("no_ready", "stop", "blocked"),
        route("rework_limit", "rework", "implement"),
        route("rework_limit", "stop", "blocked"),
    ] + check_routes,
)
